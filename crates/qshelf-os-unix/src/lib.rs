//! Filesystem primitives the standard library does not give us: a rename that
//! cannot replace, and an identity that survives a path being swapped.
//!
//! Both exist because a path is not a file. Between the moment qshelf decides
//! something about `/x/y` and the moment it acts on `/x/y`, another actor may
//! have replaced `/x/y` with something else entirely — and `rename(2)` will
//! happily carry out the decision on the impostor, or silently destroy whatever
//! now sits at the destination.

#![cfg(unix)]
//! Unix implementation of qshelf's platform surface (see `qshelf-os-api`).
//! Linux gets the kernel-atomic `renameat2(RENAME_NOREPLACE)`; every other
//! Unix uses the claim-and-verify fallback. Both are reported honestly
//! through `NoReplaceMethod`.

use std::ffi::{CString, OsStr};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::path::Path;

use qshelf_os_api::{
    EntryExtras, EntryStamp, FileId, NoReplaceMethod, PortableMode, RenameOutcome,
};

/// A held directory. On Unix the descriptor itself.
pub type DirHandle = std::fs::File;
/// A held file or directory, opened no-follow. On Unix the descriptor itself.
pub type Handle = std::fs::File;

/// Rename `src` to `dst`, refusing rather than replacing anything already
/// there.
///
/// The first attempt is `renameat2(RENAME_NOREPLACE)`, where the kernel makes
/// the check and the rename one indivisible act — there is no window at all.
///
/// Not every filesystem implements it (it arrived in Linux 3.15, and some
/// network and FUSE filesystems still return `EINVAL`). The fallback creates
/// the destination with `O_EXCL`, **keeps that descriptor open**, re-verifies
/// immediately before the rename that the path still names the very inode it
/// created, and only then renames over its own placeholder. That is strictly
/// stronger than checking `exists()` and hoping: an actor who replaces the
/// placeholder is detected, because the inode it created is no longer the one
/// at the path. It is not atomic, and this function says which method it used
/// so a caller can report the difference honestly rather than claim a
/// guarantee it did not get.
pub fn rename_noreplace(src: &Path, dst: &Path) -> io::Result<(RenameOutcome, NoReplaceMethod)> {
    // Q4: both parents are held as descriptors for the whole operation, and
    // every syscall below is relative to one of them. A swapped parent
    // component therefore cannot redirect the rename after the parents have
    // been opened — the residual window ARCHITECTURE used to defer. The
    // final names are still looked up inside the held directories (POSIX has
    // no rename-by-inode), which is the irreducible remainder.
    let (src_parent, src_name) = open_parent(src)?;
    let (dst_parent, dst_name) = open_parent(dst)?;
    rename_noreplace_at(&src_parent, &src_name, &dst_parent, &dst_name)
}

/// [`rename_noreplace`] with the parents already held. Callers that act
/// repeatedly inside one directory (the vault's state dirs) hold one
/// descriptor and reuse it.
pub fn rename_noreplace_at(
    src_parent: &std::fs::File,
    src_name: &OsStr,
    dst_parent: &std::fs::File,
    dst_name: &OsStr,
) -> io::Result<(RenameOutcome, NoReplaceMethod)> {
    #[cfg(target_os = "linux")]
    {
        match renameat2_at(src_parent, src_name, dst_parent, dst_name) {
            Ok(outcome) => return Ok((outcome, NoReplaceMethod::Kernel)),
            Err(e) if is_unsupported(&e) => {}
            Err(e) => return Err(e),
        }
    }
    // U6: macOS has its own atomic no-replace rename, `renameatx_np` with
    // `RENAME_EXCL` (10.12+). Filesystems that do not implement it answer
    // ENOTSUP/EINVAL, and those take the claim-and-verify fallback below.
    #[cfg(target_os = "macos")]
    {
        match renameatx_excl_at(src_parent, src_name, dst_parent, dst_name) {
            Ok(outcome) => return Ok((outcome, NoReplaceMethod::Kernel)),
            Err(e) if is_unsupported(&e) => {}
            Err(e) => return Err(e),
        }
    }
    // R10: `renameat2` is Linux-only. Everywhere else — and on any Linux
    // filesystem that returns EINVAL for it — the claim-and-verify fallback
    // below is the whole implementation, and `NoReplaceMethod` says so out
    // loud rather than letting a caller assume atomicity it did not get.
    claim_and_rename_at(src_parent, src_name, dst_parent, dst_name)
        .map(|o| (o, NoReplaceMethod::ClaimAndVerify))
}

/// Open `path`'s parent as a directory descriptor (no-follow: a symlinked
/// parent is refused by the open itself, `ELOOP`) and return it with the
/// final path component. The descriptor pins the directory's inode, so
/// redirects of the parent path after this call cannot affect fd-relative
/// operations on it.
pub fn open_parent(path: &Path) -> io::Result<(std::fs::File, std::ffi::OsString)> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_os_string();
    // U9: `Path::new("x").parent()` is `Some("")`, which `open` rejects;
    // a bare name lives in the current directory.
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(parent)?;
    Ok((file, name))
}

fn c_string(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))
}

#[cfg(target_os = "linux")]
fn renameat2_at(
    src_parent: &std::fs::File,
    src_name: &OsStr,
    dst_parent: &std::fs::File,
    dst_name: &OsStr,
) -> io::Result<RenameOutcome> {
    let src_c = c_string(src_name)?;
    let dst_c = c_string(dst_name)?;

    // SAFETY: both pointers are valid, NUL-terminated C strings that outlive
    // the call, and the descriptors are owned Files held by the caller for
    // the call's duration. `renameat2` mutates nothing this process owns
    // beyond performing the rename it is asked for.
    let rc = unsafe {
        libc::renameat2(
            src_parent.as_raw_fd(),
            src_c.as_ptr(),
            dst_parent.as_raw_fd(),
            dst_c.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        return Ok(RenameOutcome::Renamed);
    }
    let err = io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::EEXIST) | Some(libc::ENOTEMPTY) => Ok(RenameOutcome::Occupied),
        Some(libc::EXDEV) => Ok(RenameOutcome::CrossDevice),
        _ => Err(err),
    }
}

#[cfg(target_os = "macos")]
fn renameatx_excl_at(
    src_parent: &std::fs::File,
    src_name: &OsStr,
    dst_parent: &std::fs::File,
    dst_name: &OsStr,
) -> io::Result<RenameOutcome> {
    let src_c = c_string(src_name)?;
    let dst_c = c_string(dst_name)?;
    // SAFETY: as for `renameat2_at`: valid NUL-terminated names that outlive
    // the call, and caller-held descriptors.
    let rc = unsafe {
        libc::renameatx_np(
            src_parent.as_raw_fd(),
            src_c.as_ptr(),
            dst_parent.as_raw_fd(),
            dst_c.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    if rc == 0 {
        return Ok(RenameOutcome::Renamed);
    }
    let err = io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::EEXIST) | Some(libc::ENOTEMPTY) => Ok(RenameOutcome::Occupied),
        Some(libc::EXDEV) => Ok(RenameOutcome::CrossDevice),
        _ => Err(err),
    }
}

/// Errors that mean "this kernel or filesystem does not do an atomic
/// no-replace rename" rather than "the operation failed".
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn is_unsupported(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::ENOSYS) | Some(libc::EINVAL) | Some(libc::EOPNOTSUPP) | Some(libc::ENOTTY)
    ) || e.raw_os_error() == Some(libc::ENOTSUP)
}

fn stat_at(dirfd: libc::c_int, name: &OsStr) -> io::Result<libc::stat> {
    let name_c = c_string(name)?;
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `st` is a valid out-pointer for the call's duration; the name
    // C string outlives it; `dirfd` is a caller-held descriptor.
    let rc = unsafe { libc::fstatat(dirfd, name_c.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(st)
}

// The casts are load-bearing on macOS, where st_dev is i32; clippy on
// Linux (u64 there) calls them redundant, so the allow is scoped here.
#[allow(clippy::unnecessary_cast)]
fn identity_of(st: &libc::stat) -> FileId {
    FileId::from_words([st.st_dev as u64, st.st_ino as u64, 0])
}

/// Identity of whatever `path` names right now, without following a final
/// symlink.
pub fn identity_of_path(path: &Path) -> io::Result<FileId> {
    let meta = std::fs::symlink_metadata(path)?;
    Ok(FileId::from_words([meta.dev(), meta.ino(), 0]))
}

/// Identity as seen through an open handle — the strongest form, because
/// the kernel cannot recycle an inode a descriptor still holds.
pub fn identity_of_handle(file: &Handle) -> io::Result<FileId> {
    let meta = file.metadata()?;
    Ok(FileId::from_words([meta.dev(), meta.ino(), 0]))
}

fn is_dir_stat(st: &libc::stat) -> bool {
    (st.st_mode & libc::S_IFMT) == libc::S_IFDIR
}

/// Identity of `name` inside `parent`, symlink not followed.
pub fn identity_at(parent: &DirHandle, name: &OsStr) -> io::Result<FileId> {
    Ok(identity_of(&stat_at(parent.as_raw_fd(), name)?))
}

fn claim_and_rename_at(
    src_parent: &std::fs::File,
    src_name: &OsStr,
    dst_parent: &std::fs::File,
    dst_name: &OsStr,
) -> io::Result<RenameOutcome> {
    let src_is_dir = is_dir_stat(&stat_at(src_parent.as_raw_fd(), src_name)?);
    let dst_c = c_string(dst_name)?;
    let src_c = c_string(src_name)?;
    let dst_fd = dst_parent.as_raw_fd();
    let src_fd = src_parent.as_raw_fd();

    if src_is_dir {
        // `mkdirat` is itself atomic and fails if anything is there.
        // `renameat` onto an EMPTY directory is permitted, so the placeholder
        // is exactly what we need — and a directory cannot be swapped for a
        // file without the rename failing.
        // SAFETY: name C strings outlive the calls; descriptors are held.
        let rc = unsafe { libc::mkdirat(dst_fd, dst_c.as_ptr(), 0o777) };
        if rc != 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EEXIST) {
                return Ok(RenameOutcome::Occupied);
            }
            return Err(e);
        }
        let claimed = identity_of(&stat_at(dst_fd, dst_name)?);
        let still_ours = |name: &OsStr| -> bool {
            stat_at(dst_fd, name).is_ok_and(|st| identity_of(&st) == claimed)
        };
        let rc = unsafe { libc::renameat(src_fd, src_c.as_ptr(), dst_fd, dst_c.as_ptr()) };
        if rc == 0 {
            return Ok(RenameOutcome::Renamed);
        }
        let e = io::Error::last_os_error();
        if still_ours(dst_name) {
            // SAFETY: the name C string outlives the call; the descriptor
            // is held. Only our own placeholder (identity re-checked) goes.
            unsafe {
                libc::unlinkat(dst_fd, dst_c.as_ptr(), libc::AT_REMOVEDIR);
            };
        }
        match e.raw_os_error() {
            Some(libc::EXDEV) => return Ok(RenameOutcome::CrossDevice),
            // U8: someone filled our placeholder directory before the
            // rename landed; the destination is occupied, not an I/O fault.
            Some(libc::ENOTEMPTY) | Some(libc::EEXIST) => return Ok(RenameOutcome::Occupied),
            _ => return Err(e),
        }
    }

    // O_EXCL via openat: the creation and the existence check are one act.
    // SAFETY: as above; the returned descriptor is adopted into a File, which
    // owns and closes it.
    let handle_fd = unsafe {
        libc::openat(
            dst_fd,
            dst_c.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            // u32 literal: variadic promotion wants c_uint (u32 on both
            // platforms), while mode_t is u16 on macOS and rejects the call.
            0o600u32,
        )
    };
    if handle_fd < 0 {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::AlreadyExists || e.raw_os_error() == Some(libc::EEXIST) {
            return Ok(RenameOutcome::Occupied);
        }
        return Err(e);
    }
    let handle = unsafe { std::fs::File::from_raw_fd(handle_fd) };
    // U8: every early return from here must take our placeholder with it,
    // or a failed move leaves an empty file at the destination.
    let drop_placeholder = |claimed: Option<FileId>| {
        let ours = match claimed {
            Some(id) => stat_at(dst_fd, dst_name).is_ok_and(|st| identity_of(&st) == id),
            None => false,
        };
        if ours {
            // SAFETY: the name C string outlives the call; descriptor held.
            unsafe {
                libc::unlinkat(dst_fd, dst_c.as_ptr(), 0);
            };
        }
    };
    let claimed = match identity_of_handle(&handle) {
        Ok(id) => id,
        Err(e) => {
            // Without our own identity we cannot prove the path is still
            // ours, so it is left alone: removing a guess is worse.
            return Err(e);
        }
    };

    // Re-verify immediately before the rename: if another actor replaced our
    // placeholder, the path now names a different inode and we must not
    // rename over it.
    let at_path = match identity_at(dst_parent, dst_name) {
        Ok(id) => id,
        Err(e) => {
            drop_placeholder(Some(claimed));
            return Err(e);
        }
    };
    if at_path != claimed {
        // Do NOT remove it — it is not ours any more.
        return Ok(RenameOutcome::Occupied);
    }
    drop(handle);

    // SAFETY: as above.
    let rc = unsafe { libc::renameat(src_fd, src_c.as_ptr(), dst_fd, dst_c.as_ptr()) };
    if rc == 0 {
        return Ok(RenameOutcome::Renamed);
    }
    let e = io::Error::last_os_error();
    drop_placeholder(Some(claimed));
    if e.raw_os_error() == Some(libc::EXDEV) {
        return Ok(RenameOutcome::CrossDevice);
    }
    Err(e)
}

/// Plain fd-relative rename, for state changes where the destination must
/// simply be free (the caller checked). No no-replace promise beyond that.
pub fn rename_at(
    src_parent: &std::fs::File,
    src_name: &OsStr,
    dst_parent: &std::fs::File,
    dst_name: &OsStr,
) -> io::Result<()> {
    let src_c = c_string(src_name)?;
    let dst_c = c_string(dst_name)?;
    // SAFETY: C strings outlive the call; descriptors are caller-held.
    let rc = unsafe {
        libc::renameat(
            src_parent.as_raw_fd(),
            src_c.as_ptr(),
            dst_parent.as_raw_fd(),
            dst_c.as_ptr(),
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Remove `name` inside `parent` — a file, a symlink, or a whole directory
/// tree — entirely relative to the held descriptor. Symlinks are unlinked,
/// never followed: classification is by `fstatat` (no-follow) before any
/// open, because opening a symlink with `O_NOFOLLOW` (and without `O_PATH`)
/// fails with `ELOOP` rather than describing the link — stat first, then
/// open only what is proven to be a directory.
///
/// Descent replays the component chain from `parent` for each visit rather
/// than holding one descriptor per level, so depth costs time, not
/// descriptors — a 400-deep tree deletes under a 256-descriptor process
/// limit where fd-per-level would exhaust it. Iterative, post-order: a
/// directory is `rmdir`'d only after its children are gone.
pub fn remove_at(parent: &std::fs::File, name: &OsStr) -> io::Result<()> {
    enum Task {
        Visit(Vec<std::ffi::OsString>),
        FinishDir(Vec<std::ffi::OsString>),
    }
    let mut stack = vec![Task::Visit(vec![name.to_os_string()])];
    while let Some(task) = stack.pop() {
        match task {
            Task::Visit(comps) => {
                let (prefix, last) = comps.split_at(comps.len() - 1);
                let (_owned, parent_fd) = descend_parent(parent, prefix)?;
                let st = stat_at(parent_fd, &last[0])?;
                if !is_dir_stat(&st) {
                    let last_c = c_string(&last[0])?;
                    // SAFETY: parent_fd is the caller's descriptor or
                    // `owned`, alive until end of this arm; the C string
                    // outlives the call.
                    let rc = unsafe { libc::unlinkat(parent_fd, last_c.as_ptr(), 0) };
                    if rc != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    continue;
                }
                let children = {
                    let last_c = c_string(&last[0])?;
                    // SAFETY: proven a directory by stat_at above; fresh
                    // descriptor adopted into a File and dropped after the
                    // read, which dups before fdopendir.
                    let fd = unsafe {
                        libc::openat(
                            parent_fd,
                            last_c.as_ptr(),
                            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                        )
                    };
                    if fd < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    let dir_file = unsafe { std::fs::File::from_raw_fd(fd) };
                    read_entry_names(&dir_file)?
                };
                stack.push(Task::FinishDir(comps.clone()));
                for child in children.into_iter().rev() {
                    let mut sub = comps.clone();
                    sub.push(child);
                    stack.push(Task::Visit(sub));
                }
            }
            Task::FinishDir(comps) => {
                let (prefix, last) = comps.split_at(comps.len() - 1);
                let (_owned, parent_fd) = descend_parent(parent, prefix)?;
                let last_c = c_string(&last[0])?;
                // SAFETY: as above.
                let rc = unsafe { libc::unlinkat(parent_fd, last_c.as_ptr(), libc::AT_REMOVEDIR) };
                if rc != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
    }
    Ok(())
}

/// Descend `prefix` (possibly empty) from `parent` by successive
/// `openat(O_DIRECTORY|O_NOFOLLOW)`, returning the deepest descriptor: the
/// caller's own when the prefix is empty, else the owned intermediate the
/// caller must keep alive while using it.
fn descend_parent(
    parent: &std::fs::File,
    prefix: &[std::ffi::OsString],
) -> io::Result<(Option<std::fs::File>, libc::c_int)> {
    let mut current_fd = parent.as_raw_fd();
    let mut owned: Option<std::fs::File> = None;
    for comp in prefix {
        let comp_c = c_string(comp)?;
        // SAFETY: comp_c outlives the call; current_fd is a held descriptor
        // (caller's, or the previous iteration's owned File).
        let fd = unsafe {
            libc::openat(
                current_fd,
                comp_c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: openat returned a fresh descriptor owned by this call.
        // Replacing `owned` drops (closes) the previous intermediate, which
        // is safe: only the deepest descriptor is used afterwards.
        owned = Some(unsafe { std::fs::File::from_raw_fd(fd) });
        current_fd = fd;
    }
    Ok((owned, current_fd))
}

/// Entry names of an open directory, `.`/`..` excluded, via a dup'd
/// descriptor: `fdopendir` owns the descriptor it is given, and the
/// caller's `File` must stay open for the stat the caller already took.
fn read_entry_names(dir: &std::fs::File) -> io::Result<Vec<std::ffi::OsString>> {
    // SAFETY: dup gives a fresh descriptor fdopendir may own and closedir
    // will close. Null from fdopendir means no ownership was taken, and the
    // dup is closed by hand on that path.
    let dup_fd = unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if dup_fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let dirp = unsafe { libc::fdopendir(dup_fd) };
    if dirp.is_null() {
        let e = io::Error::last_os_error();
        unsafe {
            libc::close(dup_fd);
        };
        return Err(e);
    }
    let mut names = Vec::new();
    loop {
        // SAFETY: `dirp` is a live DIR stream owned here; errno is cleared
        // before each call so end-of-stream (null, errno 0) is told apart
        // from failure (null, errno set), per readdir(3). The errno symbol
        // differs by libc (glibc vs BSD), hence the cfg.
        clear_errno();
        let ent = unsafe { libc::readdir(dirp) };
        if ent.is_null() {
            let errno = io::Error::last_os_error();
            if errno.raw_os_error() == Some(0) {
                break;
            }
            unsafe {
                libc::closedir(dirp);
            };
            return Err(errno);
        }
        // SAFETY: readdir returned a live dirent in stream-owned storage,
        // valid until the next readdir call; d_name is NUL-terminated.
        let name = unsafe {
            let cstr = std::ffi::CStr::from_ptr((*ent).d_name.as_ptr());
            std::ffi::OsString::from_vec(cstr.to_bytes().to_vec())
        };
        if name != "." && name != ".." {
            names.push(name);
        }
    }
    // SAFETY: `dirp` is still owned here; closedir releases it and the dup.
    unsafe {
        libc::closedir(dirp);
    };
    Ok(names)
}

/// Zero `errno`, so `readdir`'s end-of-stream can be told from failure.
/// U7: the symbol differs per libc, and v0.5.0 named only glibc's and
/// Apple's, so the BSDs did not compile.
fn clear_errno() {
    // SAFETY: each symbol returns this thread's errno slot, which is
    // always valid to write.
    #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "redox",
        target_os = "hurd",
        target_os = "emscripten"
    ))]
    unsafe {
        *libc::__errno_location() = 0;
    }
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
    unsafe {
        *libc::__error() = 0;
    }
    #[cfg(any(target_os = "netbsd", target_os = "openbsd", target_os = "android"))]
    unsafe {
        *libc::__errno() = 0;
    }
    #[cfg(any(target_os = "solaris", target_os = "illumos"))]
    unsafe {
        *libc::___errno() = 0;
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "redox",
        target_os = "hurd",
        target_os = "emscripten",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "android",
        target_os = "solaris",
        target_os = "illumos"
    )))]
    compile_error!("qshelf-os-unix: name this libc's errno location in clear_errno");
}

/// Open `path` as a directory descriptor, refusing a symlinked final
/// component (`ELOOP`).
pub fn open_dir_no_follow(path: &Path) -> io::Result<DirHandle> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path)
}

/// Open `path` no-follow and pin it. Works for files and directories.
///
/// U10: the pin exists for its identity, never its bytes. `O_NONBLOCK`
/// keeps a FIFO from blocking the open forever, and on Linux `O_PATH` pins
/// the inode without needing read permission (`fstat` works through it).
pub fn open_handle_no_follow(path: &Path) -> io::Result<Handle> {
    #[cfg(target_os = "linux")]
    let flags = libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_PATH;
    #[cfg(not(target_os = "linux"))]
    let flags = libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
}

/// Create a directory with `bits` (subject to umask, as mode creation
/// always is), optionally creating parents.
pub fn create_dir_mode(path: &Path, bits: u32, recursive: bool) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(recursive)
        .mode(bits)
        .create(path)
}

/// Create a new owner-only file at `path`, refusing to write through
/// anything already there (including a dangling symlink).
pub fn create_file_excl_owner_only(path: &Path) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(path)
}

/// Set owner-only permissions: 0700 for a directory, 0600 otherwise.
pub fn set_owner_only(path: &Path, is_dir: bool) -> io::Result<()> {
    std::fs::set_permissions(
        path,
        std::fs::Permissions::from_mode(if is_dir { 0o700 } else { 0o600 }),
    )
}

/// Whether nothing but the owner may touch `path` (by mode bits).
/// `(inode, ctime_ns)` of the file at `path`, or `(0, 0)` when it cannot
/// be stated. Part of the ledger's manifest fingerprint: ctime changes on
/// any content or metadata write and cannot be wound back with
/// `touch -r`, and inode changes when a writer replaces the file
/// atomically (`set_outcome` renames) — together they catch the
/// same-size, preserved-mtime edit that `(mtime, size)` alone would
/// stale-keep forever.
pub fn stat_identity(path: &Path) -> (u64, i64) {
    match std::fs::metadata(path) {
        Ok(meta) => {
            let ctime_ns = meta.ctime().saturating_mul(1_000_000_000) + meta.ctime_nsec();
            (meta.ino(), ctime_ns)
        }
        Err(_) => (0, 0),
    }
}

pub fn owner_only_ok(path: &Path) -> io::Result<bool> {
    let meta = std::fs::symlink_metadata(path)?;
    Ok(meta.permissions().mode() & 0o077 == 0)
}

/// The portable shape of a file's mode: its Unix bits, and whether it is
/// read-only (no write bit for anyone).
pub fn portable_mode_of(meta: &std::fs::Metadata) -> PortableMode {
    let bits = meta.mode() & 0o7777;
    PortableMode {
        bits,
        readonly: bits & 0o222 == 0,
    }
}

/// Restore a mode recorded by [`portable_mode_of`] on a path.
pub fn restore_mode_path(path: &Path, mode: &PortableMode) -> io::Result<()> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode.bits))
}

/// Restore a mode recorded by [`portable_mode_of`] through an open file.
pub fn restore_mode_file(file: &std::fs::File, mode: &PortableMode) -> io::Result<()> {
    file.set_permissions(std::fs::Permissions::from_mode(mode.bits))
}

/// Create a symlink (the only kind Unix has).
pub fn create_symlink(original: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(original, link)
}

/// Best-effort atime/mtime restoration. A filesystem that refuses
/// timestamps is not a reason to fail a quarantine.
pub fn set_times(path: &Path, meta: &std::fs::Metadata) {
    let (Ok(accessed), Ok(modified)) = (meta.accessed(), meta.modified()) else {
        return;
    };
    let times = std::fs::FileTimes::new()
        .set_accessed(accessed)
        .set_modified(modified);
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_times(times);
        return;
    }
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.set_times(times);
    }
}

/// Flush a directory's entries to stable storage.
pub fn sync_dir(path: &Path) -> io::Result<()> {
    std::fs::File::open(path)?.sync_all()
}

/// Canonicalise a path (resolves symlinks and `.`/`..`).
pub fn canonicalize(path: &Path) -> io::Result<std::path::PathBuf> {
    std::fs::canonicalize(path)
}

/// The user's home directory, from `$HOME`.
pub fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(std::path::PathBuf::from)
}

/// Roots that count as "the temp dir" for the not-in-tmp law.
pub fn temp_roots() -> Vec<std::path::PathBuf> {
    // `/tmp` by name, plus the OS temp directory canonicalised — on
    // macOS `$TMPDIR` is `/var/folders/.../T` (canonical
    // `/private/var/folders/...`), which is every bit as
    // cleanup-subject as `/tmp` and must fall under the temp law too.
    let mut roots = vec![std::path::PathBuf::from("/tmp")];
    let temp = std::env::temp_dir();
    let canonical = std::fs::canonicalize(&temp).unwrap_or(temp);
    if !roots.contains(&canonical) {
        roots.push(canonical);
    }
    roots
}

/// Number of hard links to the file at `path` (0 when it cannot be
/// stated). The deletion test hook consults this so its corruption
/// simulation can never rewrite a shared inode outside the vault.
pub fn link_count(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.nlink()).unwrap_or(0)
}

/// The separator `QSHELF_DENY_PREFIXES` splits on.
pub fn deny_separator() -> char {
    ':'
}

/// Whether `path` is absolute *and* anchored (on Windows: carries a drive,
/// so it cannot mean "the root of whatever drive is current").
pub fn is_fully_qualified(path: &Path) -> bool {
    path.is_absolute()
}

/// Why a single file name is not legal on this OS, if it is not. Every
/// Unix name without a NUL is legal.
pub fn illegal_name_reason(_name: &OsStr) -> Option<&'static str> {
    None
}

/// The filesystem type holding `path` (`ext4`, `vfat`, ...), when the OS
/// will say. Linux reads `/proc/self/mountinfo` and takes the longest
/// matching mountpoint, so a not-yet-created vault root still resolves to
/// the filesystem it would be created on. macOS and the BSDs answer from
/// `statfs(2)`'s `f_fstypename`. Anything else returns `None` (doctor
/// reports the check as skipped there rather than guessing).
pub fn filesystem_name(path: &Path) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        filesystem_name_linux(path)
    }
    #[cfg(target_os = "netbsd")]
    {
        // NetBSD has no statfs in libc; its statvfs carries the name.
        filesystem_name_statvfs(path)
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ))]
    {
        filesystem_name_statfs(path)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    )))]
    {
        let _ = path;
        None
    }
}

#[cfg(target_os = "linux")]
fn filesystem_name_linux(path: &Path) -> Option<String> {
    // Lossy on purpose: one unrelated non-UTF-8 mount name must not
    // disable detection for the whole machine.
    let bytes = std::fs::read("/proc/self/mountinfo").ok()?;
    let mounts = String::from_utf8_lossy(&bytes);
    fstype_for_mountinfo(&mounts, &path.to_string_lossy())
}

/// The fstype of the longest mountpoint covering `target` in mountinfo
/// text. Later entries win ties: a stacked overmount at the same
/// mountpoint appears later and is the effective filesystem. Malformed
/// lines are skipped, never fatal to the whole lookup.
#[cfg(target_os = "linux")]
fn fstype_for_mountinfo(mounts: &str, target: &str) -> Option<String> {
    mount_type_with_udev(mounts, target, |major, minor| {
        std::fs::read_to_string(format!("/run/udev/data/b{major}:{minor}")).ok()
    })
}

// The mount source may be a user-controlled name. Never open it or read
// the device. Use only the kernel's block device numbers, and use udev
// only to identify a hazard. Missing or stale metadata must never turn an
// opaque mount into a trusted local disk.
#[cfg(target_os = "linux")]
fn mount_type_with_udev(
    mounts: &str,
    target: &str,
    read_device: impl FnOnce(u32, u32) -> Option<String>,
) -> Option<String> {
    let mut best: Option<(usize, String, &str)> = None;
    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        // mountinfo: id parent major:minor root mountpoint options... - fstype ...
        let _id = fields.next();
        let _parent = fields.next();
        let dev = fields.next().unwrap_or_default();
        let _root = fields.next();
        let Some(mountpoint_field) = fields.next() else {
            continue;
        };
        let mountpoint = unescape_mountinfo(mountpoint_field);
        // After the `-` separator: fstype, mount source, super options.
        let mut after_sep = false;
        let mut tail: Vec<&str> = Vec::with_capacity(3);
        for tok in fields {
            if after_sep {
                tail.push(tok);
                if tail.len() == 3 {
                    break;
                }
            } else if tok == "-" {
                after_sep = true;
            }
        }
        let Some(raw_type) = tail.first() else {
            continue;
        };
        // WSL2 normally identifies host drives by aname=drvfs. A
        // drive-letter source is also unambiguous when options are hidden.
        let drive_source = tail.get(1).is_some_and(|source| {
            let source = unescape_mountinfo(source);
            matches!(source.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic())
        });
        let fstype = if *raw_type == "9p"
            && (drive_source
                || tail
                    .get(2)
                    .is_some_and(|opts| opts.split([',', ';']).any(|o| o == "aname=drvfs")))
        {
            "drvfs".to_string()
        } else {
            raw_type.to_string()
        };
        let covers = mountpoint == "/"
            || target == mountpoint
            || target
                .strip_prefix(&mountpoint)
                .is_some_and(|rest| rest.starts_with('/'));
        if covers
            && best
                .as_ref()
                .is_none_or(|(len, _, _)| mountpoint.len() >= *len)
        {
            best = Some((mountpoint.len(), fstype, dev));
        }
    }
    let (_, fs, dev) = best?;
    if qshelf_os_api::is_fuse_block(&fs)
        && let Some((major, minor)) = dev.split_once(':')
        && let (Ok(major), Ok(minor)) = (major.parse::<u32>(), minor.parse::<u32>())
        && major != 0
        && let Some(record) = read_device(major, minor)
        && let Some(kind) = record
            .lines()
            .filter_map(|line| line.strip_prefix("E:ID_FS_TYPE="))
            .find(|name| qshelf_os_api::is_fat_family(name))
    {
        return Some(kind.trim().to_ascii_lowercase());
    }
    Some(fs)
}

/// The deepest existing ancestor of `path` (itself when it exists).
/// statfs-family calls fail on a not-yet-created vault leaf; asking
/// about the ancestor that exists names the volume the leaf would be
/// created on — which is the question the vault law actually asks.
#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
fn deepest_existing<'a>(path: &'a Path) -> &'a Path {
    let mut current = path;
    loop {
        if std::fs::symlink_metadata(current).is_ok() {
            return current;
        }
        match current.parent() {
            Some(parent) => current = parent,
            None => return current,
        }
    }
}

#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
fn filesystem_name_statfs(path: &Path) -> Option<String> {
    let existing = deepest_existing(path);
    let c_path = CString::new(existing.as_os_str().as_bytes()).ok()?;
    let mut stf: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c_path.as_ptr(), &mut stf) } != 0 {
        return None;
    }
    let raw = stf.f_fstypename;
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let bytes: Vec<u8> = raw[..end].iter().map(|&b| b as u8).collect();
    let name = String::from_utf8_lossy(&bytes).into_owned();
    if name.is_empty() { None } else { Some(name) }
}

#[cfg(target_os = "netbsd")]
fn filesystem_name_statvfs(path: &Path) -> Option<String> {
    let existing = deepest_existing(path);
    let c_path = CString::new(existing.as_os_str().as_bytes()).ok()?;
    let mut stf: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stf) } != 0 {
        return None;
    }
    let raw = stf.f_fstypename;
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let bytes: Vec<u8> = raw[..end].iter().map(|&b| b as u8).collect();
    let name = String::from_utf8_lossy(&bytes).into_owned();
    if name.is_empty() { None } else { Some(name) }
}

/// mountinfo escapes space/tab/newline/backslash as `\040` etc.
#[cfg(target_os = "linux")]
fn unescape_mountinfo(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && let Ok(code) =
                u32::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 4]).unwrap_or(""), 8)
            && code < 128
        {
            out.push(code as u8);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---- Bounded removal (F1/U1/U2) -----------------------------------------

fn stamp_of(st: &libc::stat, rel: Vec<std::ffi::OsString>) -> EntryStamp {
    // The casts are load-bearing on targets whose stat fields are narrower
    // or signed; clippy calls them redundant on Linux.
    // NetBSD spells the nanosecond fields without the underscore.
    #[cfg(target_os = "netbsd")]
    let (m_ns, c_ns) = (st.st_mtimensec, st.st_ctimensec);
    #[cfg(not(target_os = "netbsd"))]
    let (m_ns, c_ns) = (st.st_mtime_nsec, st.st_ctime_nsec);
    #[allow(clippy::unnecessary_cast)]
    let (mtime_ns, ctime_ns) = (
        st.st_mtime as i128 * 1_000_000_000 + m_ns as i128,
        st.st_ctime as i128 * 1_000_000_000 + c_ns as i128,
    );
    #[allow(clippy::unnecessary_cast)]
    let size = st.st_size as u64;
    EntryStamp {
        rel,
        is_dir: is_dir_stat(st),
        id: identity_of(st),
        size,
        mtime_ns,
        ctime_ns,
    }
}

/// Stamp `name` inside `parent` and, if it is a directory, everything
/// beneath it — pre-order, children sorted, every lookup relative to the
/// held descriptor and none following a symlink. The evidence
/// [`remove_verified_at`] later compares against.
pub fn stamp_tree_at(parent: &DirHandle, name: &OsStr) -> io::Result<Vec<EntryStamp>> {
    let mut out = Vec::new();
    // Work items are component chains below `name`.
    let mut stack: Vec<Vec<std::ffi::OsString>> = vec![Vec::new()];
    while let Some(rel) = stack.pop() {
        let mut comps = vec![name.to_os_string()];
        comps.extend(rel.iter().cloned());
        let (prefix, last) = comps.split_at(comps.len() - 1);
        let (_owned, parent_fd) = descend_parent(parent, prefix)?;
        let st = stat_at(parent_fd, &last[0])?;
        let is_dir = is_dir_stat(&st);
        out.push(stamp_of(&st, rel.clone()));
        if is_dir {
            let dir = open_dir_at(parent_fd, &last[0])?;
            let mut children = read_entry_names(&dir)?;
            children.sort();
            for child in children.into_iter().rev() {
                let mut sub = rel.clone();
                sub.push(child);
                stack.push(sub);
            }
        }
    }
    Ok(out)
}

fn open_dir_at(parent_fd: libc::c_int, name: &OsStr) -> io::Result<std::fs::File> {
    let name_c = c_string(name)?;
    // SAFETY: the C string outlives the call; `parent_fd` is held by the
    // caller; the fresh descriptor is adopted into a File that owns it.
    let fd = unsafe {
        libc::openat(
            parent_fd,
            name_c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

fn changed(stamp: &EntryStamp, why: &str) -> io::Error {
    io::Error::other(format!(
        "{} {why} after it was verified, so it was not removed",
        stamp.display_rel()
    ))
}

/// Remove exactly the entries `stamps` describe (as produced by
/// [`stamp_tree_at`] on the same `name`), and nothing else.
///
/// Two passes. The first re-stamps every entry and refuses before
/// touching anything if one changed. The second removes in post-order,
/// re-stamping each entry immediately before its `unlinkat`, and removes
/// directories with plain `rmdir` semantics — so a file created inside the
/// tree after the stamps were taken makes the removal stop with that file
/// (and every directory above it) still in place. Anything this function
/// declines to remove is named in the error; nothing it removes was
/// unverified.
///
/// A directory without owner write permission is given it just before its
/// children are removed (it is being removed itself, so its mode is moot).
///
/// The irreducible remainder is the microseconds between one entry's
/// re-stamp and its `unlinkat`, plus a write landing inside the same
/// timestamp tick on a filesystem with coarse timestamps without changing
/// the size: POSIX has no "unlink this inode if unchanged".
pub fn remove_verified_at(
    parent: &DirHandle,
    name: &OsStr,
    stamps: &[EntryStamp],
) -> io::Result<()> {
    let restamp = |stamp: &EntryStamp| -> io::Result<EntryStamp> {
        let mut comps = vec![name.to_os_string()];
        comps.extend(stamp.rel.iter().cloned());
        let (prefix, last) = comps.split_at(comps.len() - 1);
        let (_owned, parent_fd) = descend_parent(parent, prefix)?;
        Ok(stamp_of(&stat_at(parent_fd, &last[0])?, stamp.rel.clone()))
    };
    // Pass 1: refuse while nothing has been removed.
    let now = stamp_tree_at(parent, name)?;
    if now.len() != stamps.len() {
        return Err(io::Error::other(format!(
            "the tree holds {} entries now and {} were verified, so nothing was removed",
            now.len(),
            stamps.len()
        )));
    }
    for (want, got) in stamps.iter().zip(now.iter()) {
        if want.rel != got.rel || !want.still_matches(got) {
            return Err(changed(want, "changed"));
        }
    }
    // A read-only directory refuses the unlink of its children; it is
    // about to be removed itself, so its mode is moot (U12). Directory
    // times are not part of the comparison, so this cannot trip it.
    make_dirs_writable_at(parent, name, stamps)?;
    // Pass 2: post-order is the pre-order reversed.
    for stamp in stamps.iter().rev() {
        let got = restamp(stamp)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", stamp.display_rel())))?;
        if !stamp.still_matches(&got) {
            return Err(changed(stamp, "changed"));
        }
        let mut comps = vec![name.to_os_string()];
        comps.extend(stamp.rel.iter().cloned());
        let (prefix, last) = comps.split_at(comps.len() - 1);
        let (_owned, parent_fd) = descend_parent(parent, prefix)?;
        let last_c = c_string(&last[0])?;
        let flags = if stamp.is_dir { libc::AT_REMOVEDIR } else { 0 };
        // SAFETY: the C string outlives the call; `parent_fd` is the
        // caller's descriptor or `_owned`, alive for this iteration.
        let rc = unsafe { libc::unlinkat(parent_fd, last_c.as_ptr(), flags) };
        if rc != 0 {
            let e = io::Error::last_os_error();
            if stamp.is_dir
                && matches!(e.raw_os_error(), Some(libc::ENOTEMPTY) | Some(libc::EEXIST))
            {
                return Err(changed(stamp, "gained entries"));
            }
            return Err(io::Error::new(
                e.kind(),
                format!("removing {}: {e}", stamp.display_rel()),
            ));
        }
    }
    Ok(())
}

/// Give every directory in `stamps` owner write and search permission, so
/// a post-order removal can unlink its children. Fd-relative, no-follow.
/// Only for trees about to be removed; errors are returned, not ignored.
fn make_dirs_writable_at(
    parent: &DirHandle,
    name: &OsStr,
    stamps: &[EntryStamp],
) -> io::Result<()> {
    for stamp in stamps.iter().filter(|s| s.is_dir) {
        let mut comps = vec![name.to_os_string()];
        comps.extend(stamp.rel.iter().cloned());
        let (prefix, last) = comps.split_at(comps.len() - 1);
        let (_owned, parent_fd) = descend_parent(parent, prefix)?;
        let st = stat_at(parent_fd, &last[0])?;
        if !is_dir_stat(&st) || identity_of(&st) != stamp.id {
            return Err(changed(stamp, "was replaced"));
        }
        #[allow(clippy::unnecessary_cast)]
        let mode = st.st_mode as u32 & 0o7777;
        if mode & 0o300 == 0o300 {
            continue;
        }
        let last_c = c_string(&last[0])?;
        // SAFETY: the C string outlives the call; descriptor held.
        let rc = unsafe {
            libc::fchmodat(
                parent_fd,
                last_c.as_ptr(),
                (mode | 0o300) as libc::mode_t,
                0,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Flush a directory where qshelf's guarantee depends on it (U4): the
/// copy path removes the source only once the copy's directory entries are
/// on stable storage. A filesystem that cannot flush a directory at all
/// (`EINVAL`/`ENOTSUP` from `fsync` on a directory) has no stronger
/// guarantee to offer, and that answer is accepted; any other failure is
/// returned.
pub fn sync_dir_required(path: &Path) -> io::Result<()> {
    match sync_dir(path) {
        Ok(()) => Ok(()),
        Err(e)
            if matches!(
                e.raw_os_error(),
                Some(libc::EINVAL) | Some(libc::EOPNOTSUPP)
            ) || e.raw_os_error() == Some(libc::ENOTSUP) =>
        {
            Ok(())
        }
        Err(e) => Err(e),
    }
}

// ---- Platform hooks (see qshelf-os-api and src/platform.rs) -------------

/// Hook 1: called on every payload entry right after it lands in the
/// vault (rename and copy paths alike). Unix: nothing to do — the vault's
/// 0700 ancestors already keep everyone else out of every entry, whatever
/// its own mode.
pub fn secure_payload(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Hook 2a: an opaque per-entry security record for the manifest, so a
/// restore can put it back. Unix records none: the mode column carries the
/// permissions, and ACLs travel as extended attributes (see
/// [`extras_of`]).
pub fn capture_security(_path: &Path) -> io::Result<Option<String>> {
    Ok(None)
}

/// Hook 2b: re-apply a record [`capture_security`] produced. Unix never
/// produces one, so a manifest carrying one came from another OS — vaults
/// are single-OS (ADR 0009) — and it is refused rather than guessed at.
pub fn restore_security(_path: &Path, _record: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "this manifest carries a security record from another operating system",
    ))
}

/// Hook 3: copy one regular file for the cross-filesystem path. The
/// destination is created new (never truncating, never through a
/// symlink) and owner-only (U3), the bytes are copied and flushed; the
/// caller applies the recorded mode afterwards.
pub fn copy_file(src: &Path, dst: &Path) -> io::Result<()> {
    let mut reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(src)?;
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .mode(0o600)
        .open(dst)?;
    std::io::copy(&mut reader, &mut writer)?;
    writer.sync_all()
}

// ---- Extended attributes, ACLs, hard links (U11) ------------------------

#[cfg(target_os = "linux")]
fn list_xattr_raw(path_c: &CString, buf: &mut [u8]) -> isize {
    // SAFETY: path is NUL-terminated; buf is valid for its length (a zero
    // length asks for the size only).
    unsafe { libc::llistxattr(path_c.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) }
}

#[cfg(target_os = "macos")]
fn list_xattr_raw(path_c: &CString, buf: &mut [u8]) -> isize {
    // SAFETY: as above; XATTR_NOFOLLOW lists the link itself.
    unsafe {
        libc::listxattr(
            path_c.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            libc::XATTR_NOFOLLOW,
        )
    }
}

/// Extended attribute names on `path`, not following a final symlink.
/// Empty where the OS has no xattr interface qshelf uses.
pub fn xattr_names(path: &Path) -> io::Result<Vec<String>> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let path_c = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))?;
        loop {
            let size = list_xattr_raw(&path_c, &mut []);
            if size < 0 {
                let e = io::Error::last_os_error();
                // ENOTSUP and EOPNOTSUPP are one value on Linux and two on
                // macOS, so they are compared separately rather than as
                // match patterns (which would be unreachable on Linux).
                let code = e.raw_os_error();
                if code == Some(libc::ENOTSUP) || code == Some(libc::EOPNOTSUPP) {
                    return Ok(Vec::new());
                }
                return Err(e);
            }
            if size == 0 {
                return Ok(Vec::new());
            }
            let mut buf = vec![0u8; size as usize];
            let got = list_xattr_raw(&path_c, &mut buf);
            if got < 0 {
                let e = io::Error::last_os_error();
                // The list grew between the two calls; ask again.
                if e.raw_os_error() == Some(libc::ERANGE) {
                    continue;
                }
                return Err(e);
            }
            buf.truncate(got as usize);
            let mut names: Vec<String> = buf
                .split(|b| *b == 0)
                .filter(|n| !n.is_empty())
                .map(|n| String::from_utf8_lossy(n).into_owned())
                .collect();
            names.sort();
            return Ok(names);
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = path;
        Ok(Vec::new())
    }
}

/// Darwin keeps ACLs outside the extended attribute namespace. Use the
/// link variant of the system ACL API even for regular files, so a swapped
/// leaf cannot redirect this check to its target.
#[cfg(target_os = "macos")]
pub fn has_extended_acl(path: &Path) -> io::Result<bool> {
    use libc::{c_char, c_int, c_void};
    // Darwin <sys/acl.h>. The acl_t and acl_entry_t values are opaque.
    const ACL_TYPE_EXTENDED: c_int = 0x100;
    const ACL_FIRST_ENTRY: c_int = 0;
    unsafe extern "C" {
        fn acl_get_link_np(path: *const c_char, kind: c_int) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, index: c_int, entry: *mut *mut c_void) -> c_int;
        fn acl_free(acl: *mut c_void) -> c_int;
    }

    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))?;
    // SAFETY: c_path remains a live C string for the call. Darwin returns
    // either a null pointer or an ACL that the caller releases once.
    let acl = unsafe { acl_get_link_np(c_path.as_ptr(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let err = io::Error::last_os_error();
        // A missing FILESEC_ACL property is ENOENT. Filesystems without
        // support for extended security have no ACL to report either.
        return match err.raw_os_error() {
            // A missing leaf also returns ENOENT. Distinguish it with a
            // no-follow stat, including when the leaf is a dangling link.
            Some(libc::ENOENT) => std::fs::symlink_metadata(path).map(|_| false),
            Some(libc::ENOTSUP | libc::EOPNOTSUPP) => Ok(false),
            _ => Err(err),
        };
    }
    let mut first = std::ptr::null_mut();
    // SAFETY: acl is live, and first is a writable output slot. The
    // entry belongs to the ACL and is never accessed after acl_free.
    let found = unsafe { acl_get_entry(acl, ACL_FIRST_ENTRY, &mut first) };
    let err = io::Error::last_os_error();
    // SAFETY: this is the sole release of the owned non-null ACL.
    if unsafe { acl_free(acl) } != 0 {
        return Err(io::Error::last_os_error());
    }
    match found {
        0 => Ok(true),
        // On Darwin an out-of-range entry index means an empty ACL here.
        _ if err.raw_os_error() == Some(libc::EINVAL) => Ok(false),
        _ => Err(err),
    }
}

/// What a byte copy would not carry for `path`: xattrs, an ACL, extra
/// hard links, sparseness. Never follows a final symlink.
pub fn extras_of(path: &Path) -> io::Result<EntryExtras> {
    let (extras, uncertainty) = extras_with_acl_status(path)?;
    match uncertainty {
        Some(error) => Err(error),
        None => Ok(extras),
    }
}

/// A separate ACL probe can fail after we have already read the xattrs
/// and file layout. In that case the second value is the probe error,
/// and the ACL bit in the partial record is unknown. Callers must report it.
pub fn extras_with_acl_status(path: &Path) -> io::Result<(EntryExtras, Option<io::Error>)> {
    let meta = std::fs::symlink_metadata(path)?;
    let xattrs = xattr_names(path)?;
    #[cfg(target_os = "macos")]
    let acl = has_extended_acl(path);
    // Linux stores POSIX ACLs as these two xattrs.
    #[cfg(not(target_os = "macos"))]
    let acl = Ok(xattrs
        .iter()
        .any(|n| n == "system.posix_acl_access" || n == "system.posix_acl_default"));
    Ok(combine_extras(&meta, xattrs, acl))
}

fn combine_extras(
    meta: &std::fs::Metadata,
    xattrs: Vec<String>,
    acl: io::Result<bool>,
) -> (EntryExtras, Option<io::Error>) {
    let (acl, uncertainty) = match acl {
        Ok(present) => (present, None),
        Err(error) => (false, Some(error)),
    };
    let (hard_links, sparse) = file_layout(meta);
    (
        EntryExtras {
            xattrs,
            acl,
            hard_links,
            sparse,
        },
        uncertainty,
    )
}

/// Information available from a no-follow stat alone. A cross-device copy
/// can report these losses even when neither xattrs nor ACLs are readable.
pub fn file_layout(meta: &std::fs::Metadata) -> (Option<u64>, bool) {
    let is_file = meta.file_type().is_file();
    let hard_links = (is_file && meta.nlink() > 1).then_some(meta.nlink());
    // st_blocks is in 512-byte units on every Unix qshelf supports.
    let sparse = is_file && meta.blocks().saturating_mul(512) < meta.size();
    (hard_links, sparse)
}

/// Copy every extended attribute of `src` onto `dst` (neither followed if
/// a symlink). On Linux this carries POSIX ACLs too, which are stored as
/// `system.posix_acl_*` attributes. Returns the names that could not be
/// copied (a `security.*` label the user may not set, a destination
/// filesystem without xattrs) so the caller can say so; an attribute that
/// cannot even be listed is an error.
pub fn copy_xattrs(src: &Path, dst: &Path) -> io::Result<Vec<String>> {
    let names = xattr_names(src)?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let src_c = CString::new(src.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))?;
        let dst_c = CString::new(dst.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))?;
        let mut failed = Vec::new();
        for name in names {
            let Ok(name_c) = CString::new(name.as_bytes()) else {
                failed.push(name);
                continue;
            };
            match get_xattr(&src_c, &name_c).and_then(|v| set_xattr(&dst_c, &name_c, &v)) {
                Ok(()) => {}
                Err(_) => failed.push(name),
            }
        }
        Ok(failed)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = dst;
        Ok(names)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn get_xattr(path: &CString, name: &CString) -> io::Result<Vec<u8>> {
    loop {
        // SAFETY: NUL-terminated strings; a null buffer of length 0 asks
        // for the size.
        #[cfg(target_os = "linux")]
        let size =
            unsafe { libc::lgetxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        #[cfg(target_os = "macos")]
        let size = unsafe {
            libc::getxattr(
                path.as_ptr(),
                name.as_ptr(),
                std::ptr::null_mut(),
                0,
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if size < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u8; size as usize];
        // SAFETY: buf is valid for its length.
        #[cfg(target_os = "linux")]
        let got = unsafe {
            libc::lgetxattr(
                path.as_ptr(),
                name.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        #[cfg(target_os = "macos")]
        let got = unsafe {
            libc::getxattr(
                path.as_ptr(),
                name.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if got < 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::ERANGE) {
                continue;
            }
            return Err(e);
        }
        buf.truncate(got as usize);
        return Ok(buf);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn set_xattr(path: &CString, name: &CString, value: &[u8]) -> io::Result<()> {
    // SAFETY: NUL-terminated strings; value valid for its length.
    #[cfg(target_os = "linux")]
    let rc = unsafe {
        libc::lsetxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    #[cfg(target_os = "macos")]
    let rc = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Windows-only registry policy; Unix has no 260-character path ceiling
/// to opt out of. Always `None` here (doctor skips the check).
pub fn long_paths_enabled() -> Option<bool> {
    None
}

/// The acting user, for attribution lines.
pub fn current_user() -> String {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "unknown-user".to_string())
}

/// This host's name, for attribution lines.
pub fn hostname() -> String {
    if let Some(h) = std::env::var_os("HOSTNAME")
        .map(|v| v.to_string_lossy().trim().to_string())
        .filter(|v| !v.is_empty())
    {
        return h;
    }
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_string())
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown-host".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A directory under the OS temp dir, reset at the start of each test
    /// (a fixed name, so repeated runs reuse it rather than accumulate).
    /// Never inside the crate: the old `target/fsident-tests` was relative
    /// to the crate's working directory, outside the workspace `target/`
    /// ignore rule, and eleven fixtures were committed from it.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("qshelf-os-unix-tests").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_free_destination_is_renamed_into() {
        let dir = scratch("free");
        let src = dir.join("a");
        std::fs::write(&src, b"x").unwrap();
        let (outcome, _) = rename_noreplace(&src, &dir.join("b")).unwrap();
        assert_eq!(outcome, RenameOutcome::Renamed);
        assert!(!src.exists());
        assert_eq!(std::fs::read(dir.join("b")).unwrap(), b"x");
    }

    #[test]
    fn an_occupied_destination_is_never_replaced() {
        let dir = scratch("occupied");
        let src = dir.join("a");
        let dst = dir.join("b");
        std::fs::write(&src, b"mine").unwrap();
        std::fs::write(&dst, b"someone else's").unwrap();

        let (outcome, _) = rename_noreplace(&src, &dst).unwrap();
        assert_eq!(outcome, RenameOutcome::Occupied);
        assert_eq!(std::fs::read(&dst).unwrap(), b"someone else's");
        assert!(src.exists(), "the source is untouched on refusal");
    }

    #[test]
    fn a_destination_occupied_by_a_dangling_symlink_is_also_refused() {
        // `exists()` is false for a dangling symlink, which is exactly how a
        // stat-based check gets fooled into clobbering one.
        let dir = scratch("dangling");
        let src = dir.join("a");
        let dst = dir.join("b");
        std::fs::write(&src, b"mine").unwrap();
        std::os::unix::fs::symlink(dir.join("nowhere"), &dst).unwrap();

        let (outcome, _) = rename_noreplace(&src, &dst).unwrap();
        assert_eq!(outcome, RenameOutcome::Occupied);
        assert!(
            std::fs::symlink_metadata(&dst)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(src.exists());
    }

    #[test]
    fn an_occupied_directory_destination_is_refused() {
        let dir = scratch("occupied-dir");
        let src = dir.join("a");
        let dst = dir.join("b");
        std::fs::create_dir_all(src.join("inner")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(dst.join("keep"), b"do not lose me").unwrap();

        let (outcome, _) = rename_noreplace(&src, &dst).unwrap();
        assert_eq!(outcome, RenameOutcome::Occupied);
        assert!(dst.join("keep").exists());
        assert!(src.join("inner").exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_kernel_primitive_is_available_on_this_machine() {
        // Not a requirement — the fallback exists — but if this ever starts
        // failing, the fallback is silently carrying production and we should
        // know rather than assume.
        let dir = scratch("primitive");
        let src = dir.join("a");
        std::fs::write(&src, b"x").unwrap();
        let (_, method) = rename_noreplace(&src, &dir.join("b")).unwrap();
        assert_eq!(
            method,
            NoReplaceMethod::Kernel,
            "renameat2(RENAME_NOREPLACE) is unavailable here; production is on the \
             claim-and-verify fallback, which is not atomic"
        );
    }

    #[test]
    fn an_unpinned_inode_can_be_recycled_which_is_why_the_handle_is_held() {
        // Worth pinning down as a test, because it is the reason the design
        // holds an open handle rather than merely remembering dev+inode: on
        // ext4 and tmpfs a delete-then-create in the same directory very often
        // reuses the freed inode, so a remembered pair alone would call an
        // impostor "the same file".
        let dir = scratch("recycle");
        let path = dir.join("a");
        std::fs::write(&path, b"first").unwrap();
        let remembered = identity_of_path(&path).unwrap();

        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"second, an impostor").unwrap();
        let now = identity_of_path(&path).unwrap();

        // We do NOT assert these differ — very often they do not. That is the
        // point. What must hold is the pinned comparison below.
        let _ = (remembered, now);
    }

    #[test]
    fn a_held_handle_detects_a_swap_at_the_same_path() {
        // The kernel cannot recycle an inode a descriptor still holds, so a
        // file created at the same path while we hold the original open is
        // necessarily a different inode — and therefore detectable.
        let dir = scratch("pinned");
        let path = dir.join("a");
        std::fs::write(&path, b"the validated file").unwrap();

        let pinned = std::fs::File::open(&path).unwrap();
        let pinned_identity = identity_of_handle(&pinned).unwrap();
        assert_eq!(pinned_identity, identity_of_path(&path).unwrap());

        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"an impostor").unwrap();

        assert_ne!(
            pinned_identity,
            identity_of_path(&path).unwrap(),
            "with the original pinned open, a swap at the path MUST be visible"
        );
        drop(pinned);
    }

    #[test]
    fn identity_through_a_handle_matches_the_path_it_came_from() {
        let dir = scratch("handle");
        let path = dir.join("a");
        std::fs::write(&path, b"x").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        assert_eq!(
            identity_of_handle(&file).unwrap(),
            identity_of_path(&path).unwrap()
        );
    }

    /// U9: a bare relative name has an empty parent, which `open` refused.
    #[test]
    fn open_parent_accepts_a_bare_name() {
        let (_parent, name) = open_parent(Path::new("Cargo.toml")).unwrap();
        assert_eq!(name, "Cargo.toml");
    }

    /// U10: pinning a FIFO must not block waiting for a writer, and on
    /// Linux must not need read permission.
    #[test]
    fn pinning_a_fifo_or_an_unreadable_file_does_not_block_or_fail() {
        let dir = scratch("pin-fifo");
        let fifo = dir.join("pipe");
        let c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let f2 = fifo.clone();
        std::thread::spawn(move || {
            let _ = tx.send(open_handle_no_follow(&f2).map(|h| identity_of_handle(&h)));
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("pinning a FIFO blocked");
        assert!(got.is_ok(), "{got:?}");

        #[cfg(target_os = "linux")]
        {
            let secret = dir.join("secret");
            std::fs::write(&secret, b"x").unwrap();
            std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
            let pinned = open_handle_no_follow(&secret).and_then(|h| identity_of_handle(&h));
            std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(pinned.unwrap(), identity_of_path(&secret).unwrap());
        }
    }

    fn tree_with_files(name: &str) -> (PathBuf, PathBuf) {
        let dir = scratch(name);
        let tree = dir.join("tree");
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        std::fs::write(tree.join("a.txt"), b"aaa").unwrap();
        std::fs::write(tree.join("sub/b.txt"), b"bbb").unwrap();
        (dir, tree)
    }

    #[test]
    fn a_verified_tree_is_removed_entirely() {
        let (_dir, tree) = tree_with_files("verified-remove");
        std::fs::set_permissions(tree.join("sub"), std::fs::Permissions::from_mode(0o555)).unwrap();
        let (parent, name) = open_parent(&tree).unwrap();
        let stamps = stamp_tree_at(&parent, &name).unwrap();
        assert_eq!(stamps.len(), 4);
        remove_verified_at(&parent, &name, &stamps).unwrap();
        assert!(
            !tree.exists(),
            "a read-only subdirectory is removed too (U12)"
        );
    }

    #[test]
    fn a_file_written_after_stamping_stops_the_removal_before_anything_goes() {
        let (_dir, tree) = tree_with_files("verified-changed");
        let (parent, name) = open_parent(&tree).unwrap();
        let stamps = stamp_tree_at(&parent, &name).unwrap();
        std::fs::write(tree.join("sub/b.txt"), b"bbbb more").unwrap();
        let err = remove_verified_at(&parent, &name, &stamps).unwrap_err();
        assert!(err.to_string().contains("sub/b.txt"), "{err}");
        assert_eq!(std::fs::read(tree.join("sub/b.txt")).unwrap(), b"bbbb more");
        assert!(
            tree.join("a.txt").exists(),
            "pass one refuses before any unlink"
        );
    }

    #[test]
    fn a_file_created_after_stamping_is_never_removed() {
        let (_dir, tree) = tree_with_files("verified-new");
        let (parent, name) = open_parent(&tree).unwrap();
        let stamps = stamp_tree_at(&parent, &name).unwrap();
        std::fs::write(tree.join("sub/late.txt"), b"arrived late").unwrap();
        assert!(remove_verified_at(&parent, &name, &stamps).is_err());
        assert_eq!(
            std::fs::read(tree.join("sub/late.txt")).unwrap(),
            b"arrived late"
        );
    }

    #[test]
    fn copy_file_creates_an_owner_only_new_file_and_never_truncates() {
        let dir = scratch("copy-file");
        let src = dir.join("src");
        std::fs::write(&src, b"secret bytes").unwrap();
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o644)).unwrap();
        let dst = dir.join("dst");
        copy_file(&src, &dst).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"secret bytes");
        assert_eq!(
            std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777,
            0o600,
            "the copy is owner-only until the caller applies the recorded mode"
        );
        assert!(
            copy_file(&src, &dst).is_err(),
            "an existing destination is refused"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn user_xattrs_are_listed_and_copied_where_the_filesystem_has_them() {
        let dir = scratch("xattr");
        let src = dir.join("src");
        let dst = dir.join("dst");
        std::fs::write(&src, b"x").unwrap();
        std::fs::write(&dst, b"x").unwrap();
        let src_c = CString::new(src.as_os_str().as_bytes()).unwrap();
        let name = CString::new("user.qshelf-test").unwrap();
        let rc =
            unsafe { libc::lsetxattr(src_c.as_ptr(), name.as_ptr(), b"v".as_ptr().cast(), 1, 0) };
        if rc != 0 {
            // tmpfs before 6.6 and some container filesystems have no
            // user xattrs; there is nothing to copy there.
            eprintln!("skipped: no user xattrs on {}", dir.display());
            return;
        }
        assert_eq!(
            xattr_names(&src).unwrap(),
            vec!["user.qshelf-test".to_string()]
        );
        assert!(
            extras_of(&src)
                .unwrap()
                .xattrs
                .contains(&"user.qshelf-test".to_string())
        );
        assert!(copy_xattrs(&src, &dst).unwrap().is_empty());
        assert_eq!(
            xattr_names(&dst).unwrap(),
            vec!["user.qshelf-test".to_string()]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_absent_path_is_not_an_empty_acl() {
        let dir = scratch("missing-acl");
        let path = dir.join("missing");
        assert_eq!(
            has_extended_acl(&path).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        std::fs::write(&path, b"x").unwrap();
        // A test parent may supply inherited rules. Strip them on this fixture only.
        assert!(
            std::process::Command::new("/bin/chmod")
                .arg("-N")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        assert!(!has_extended_acl(&path).unwrap());
    }

    #[test]
    fn acl_failure_preserves_independent_metadata_and_reports_uncertainty() {
        let dir = scratch("acl-failure");
        let src = dir.join("src");
        let file = std::fs::File::create_new(&src).unwrap();
        file.set_len(1 << 20).unwrap();
        std::fs::hard_link(&src, dir.join("linked")).unwrap();
        let meta = file.metadata().unwrap();
        let (extras, uncertainty) = combine_extras(
            &meta,
            vec!["user.comment".into()],
            Err(io::ErrorKind::PermissionDenied.into()),
        );
        assert_eq!(uncertainty.unwrap().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(extras.xattrs, ["user.comment"]);
        assert_eq!(extras.hard_links, Some(2));
        // Some filesystems allocate the entire file on set_len. The
        // independent observation must survive either way.
        assert_eq!(extras.sparse, extras_of(&src).unwrap().sparse);
    }

    #[test]
    fn hard_links_are_reported_as_extras() {
        let dir = scratch("links");
        let a = dir.join("a");
        std::fs::write(&a, b"x").unwrap();
        std::fs::hard_link(&a, dir.join("b")).unwrap();
        assert_eq!(extras_of(&a).unwrap().hard_links, Some(2));
    }

    /// U8: the claim-and-verify fallback (the whole implementation off
    /// Linux) exercised directly, so Linux CI covers it too: a free
    /// destination is renamed into, an occupied one is refused, and neither
    /// path leaves a placeholder behind.
    #[test]
    fn the_claim_fallback_renames_refuses_and_leaves_no_placeholder() {
        let dir = scratch("claim-fallback");
        let (parent, _) = open_parent(&dir.join("x")).unwrap();
        std::fs::write(dir.join("file"), b"f").unwrap();
        std::fs::create_dir_all(dir.join("tree/sub")).unwrap();
        let name = |s: &str| std::ffi::OsString::from(s);

        let got = claim_and_rename_at(&parent, &name("file"), &parent, &name("file2")).unwrap();
        assert_eq!(got, RenameOutcome::Renamed);
        assert_eq!(std::fs::read(dir.join("file2")).unwrap(), b"f");

        std::fs::write(dir.join("taken"), b"keep").unwrap();
        let got = claim_and_rename_at(&parent, &name("file2"), &parent, &name("taken")).unwrap();
        assert_eq!(got, RenameOutcome::Occupied);
        assert_eq!(std::fs::read(dir.join("taken")).unwrap(), b"keep");
        assert!(dir.join("file2").exists());

        let got = claim_and_rename_at(&parent, &name("tree"), &parent, &name("tree2")).unwrap();
        assert_eq!(got, RenameOutcome::Renamed);
        assert!(dir.join("tree2/sub").is_dir());

        // A missing source fails before any claim is made, so nothing is
        // created at the destination. (A failure AFTER the claim cannot be
        // injected from a test; that path is covered by reading.)
        let err = claim_and_rename_at(&parent, &name("gone"), &parent, &name("never"));
        assert!(err.is_err());
        assert!(
            std::fs::symlink_metadata(dir.join("never")).is_err(),
            "no placeholder is left behind"
        );
    }

    /// Q4: fd-relative tree removal never follows a symlink out of the tree.
    /// The victim outside must survive byte-for-byte, and a symlink AS the
    /// removal root is unlinked, not chased.
    #[test]
    fn remove_at_never_follows_symlinks_out_of_the_tree() {
        let dir = scratch("remove-tree");
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"do not delete").unwrap();
        let tree = dir.join("tree");
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        std::fs::write(tree.join("sub/data.txt"), b"payload").unwrap();
        std::os::unix::fs::symlink(&victim, tree.join("escape")).unwrap();
        std::os::unix::fs::symlink(dir.join("tree"), tree.join("self-loop")).unwrap();

        let (parent, name) = open_parent(&tree).unwrap();
        remove_at(&parent, &name).unwrap();
        assert!(!tree.exists(), "the tree is gone");
        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"do not delete",
            "the symlink target outside the tree must survive"
        );

        let link = dir.join("root-link");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        let (parent, name) = open_parent(&link).unwrap();
        remove_at(&parent, &name).unwrap();
        assert!(
            std::fs::symlink_metadata(&link).is_err(),
            "the link itself is removed"
        );
        assert_eq!(std::fs::read(&victim).unwrap(), b"do not delete");
    }

    /// Q4: descent replays from the held parent instead of holding a
    /// descriptor per level, so a deep tree removes on a small stack with
    /// few descriptors where fd-per-level recursion would exhaust both.
    #[test]
    fn remove_at_handles_a_deep_tree_on_a_small_stack() {
        let dir = scratch("remove-deep");
        let mut current = dir.join("tree");
        for _ in 0..400 {
            current = current.join("d");
        }
        std::fs::create_dir_all(&current).unwrap();
        std::fs::write(current.join("leaf"), b"x").unwrap();
        let tree = dir.join("tree");
        let tree_in_thread = tree.clone();
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let (parent, name) = open_parent(&tree_in_thread).unwrap();
                remove_at(&parent, &name)
            })
            .unwrap();
        handle.join().unwrap().unwrap();
        assert!(!tree.exists(), "the deep tree is gone");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod mountinfo_tests {
    use super::fstype_for_mountinfo;

    const MOUNTS: &str = "\
// shorter prefixes must not win over longer ones
25 1 8:1 / / rw,relatime - ext4 /dev/sda1 rw
26 25 8:2 / /home rw,relatime - xfs /dev/sda2 rw
27 25 8:3 / /mnt/usb rw - vfat /dev/sdb1 rw
28 25 8:4 / /mnt/my\\040drive rw - exfat /dev/sdc1 rw
garbage line with too few fields
29 25 8:5 / /mnt/usb rw - tmpfs tmpfs rw
135 85 0:70 / /mnt/c rw,noatime - 9p C:\\134 rw,aname=drvfs;path=C:\\;uid=1000;gid=1000
82 85 0:36 / /usr/lib/wsl/drivers ro - 9p drivers ro,aname=drivers;fmask=222
";

    #[test]
    fn longest_matching_mountpoint_wins() {
        assert_eq!(
            fstype_for_mountinfo(MOUNTS, "/home/michel/.quarantine").as_deref(),
            Some("xfs")
        );
        assert_eq!(
            fstype_for_mountinfo(MOUNTS, "/etc").as_deref(),
            Some("ext4")
        );
    }

    #[test]
    fn boundary_check_rejects_sibling_prefixes() {
        // /mnt/usb2 is not under the /mnt/usb mount; it falls back to tmpfs
        // only via the later /mnt/usb line not covering it — root ext4 wins
        // here because /mnt/usb does not cover /mnt/usb2.
        assert_eq!(
            fstype_for_mountinfo(MOUNTS, "/mnt/usb2/vault").as_deref(),
            Some("ext4")
        );
    }

    #[test]
    fn later_overmount_of_same_length_wins_and_malformed_lines_skip() {
        // tmpfs overmounts vfat at /mnt/usb; the garbage line before it
        // must not abort the lookup.
        assert_eq!(
            fstype_for_mountinfo(MOUNTS, "/mnt/usb/vault").as_deref(),
            Some("tmpfs")
        );
    }

    #[test]
    fn a_wsl_windows_drive_is_named_drvfs_not_9p() {
        assert_eq!(
            fstype_for_mountinfo(MOUNTS, "/mnt/c/Users/vault").as_deref(),
            Some("drvfs")
        );
        assert_eq!(
            fstype_for_mountinfo(MOUNTS, "/usr/lib/wsl/drivers/x").as_deref(),
            Some("9p"),
            "a 9p mount that is not a Windows drive stays 9p"
        );
    }

    #[test]
    fn wsl_drive_with_hidden_options_still_requires_windows_volume_checks() {
        let mounts = r"55 1 0:15 / /drv rw - 9p E:\134 rw";
        assert_eq!(
            fstype_for_mountinfo(mounts, "/drv/vault").as_deref(),
            Some("drvfs")
        );
    }

    #[test]
    fn fuseblk_uses_only_the_selected_device_and_only_to_identify_fat() {
        let mounts =
            "20 1 8:2 / / rw - fuseblk /dev/sda2 rw\n21 20 8:7 / /usb rw - fuseblk /dev/sda7 rw";
        for (record, expected) in [
            (Some("E:ID_FS_TYPE=exfat\n"), "exfat"),
            (Some("E:ID_FS_TYPE=vfat\n"), "vfat"),
            (Some("E:ID_FS_TYPE=ntfs\n"), "fuseblk"),
            (Some("E:ID_FS_LABEL=exfat\n"), "fuseblk"),
            (None, "fuseblk"),
        ] {
            let kind = super::mount_type_with_udev(mounts, "/usb/vault", |major, minor| {
                assert_eq!((major, minor), (8, 7));
                record.map(String::from)
            });
            assert_eq!(kind.as_deref(), Some(expected));
        }
    }

    #[test]
    fn fuse_block_subtypes_still_consult_the_selected_device() {
        let mounts = "21 20 8:7 / /usb rw - fuseblk.ntfs /dev/sda7 rw";
        let kind = super::mount_type_with_udev(mounts, "/usb/vault", |major, minor| {
            assert_eq!((major, minor), (8, 7));
            Some("E:ID_FS_TYPE=exfat\n".into())
        });
        assert_eq!(kind.as_deref(), Some("exfat"));
        let unknown = super::mount_type_with_udev(mounts, "/usb/vault", |_, _| None);
        assert_eq!(unknown.as_deref(), Some("fuseblk.ntfs"));
    }

    #[test]
    fn escaped_space_in_mountpoint_matches() {
        assert_eq!(
            fstype_for_mountinfo(MOUNTS, "/mnt/my drive/vault").as_deref(),
            Some("exfat")
        );
    }
}
