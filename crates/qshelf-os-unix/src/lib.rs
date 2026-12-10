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

use qshelf_os_api::{FileId, NoReplaceMethod, PortableMode, RenameOutcome};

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
    let parent = path.parent().unwrap_or(Path::new("."));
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

/// Errors that mean "this kernel or filesystem does not do `RENAME_NOREPLACE`"
/// rather than "the operation failed".
#[cfg(target_os = "linux")]
fn is_unsupported(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::ENOSYS) | Some(libc::EINVAL) | Some(libc::EOPNOTSUPP) | Some(libc::ENOTTY)
    )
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
            unsafe {
                libc::unlinkat(dst_fd, dst_c.as_ptr(), libc::AT_REMOVEDIR);
            };
        }
        if e.raw_os_error() == Some(libc::EXDEV) {
            return Ok(RenameOutcome::CrossDevice);
        }
        return Err(e);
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
    let claimed = identity_of_handle(&handle)?;

    // Re-verify immediately before the rename: if another actor replaced our
    // placeholder, the path now names a different inode and we must not
    // rename over it.
    let at_path = identity_at(dst_parent, dst_name)?;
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
    if stat_at(dst_fd, dst_name).is_ok_and(|st| identity_of(&st) == claimed) {
        unsafe {
            libc::unlinkat(dst_fd, dst_c.as_ptr(), 0);
        };
    }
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
        #[cfg(target_os = "macos")]
        unsafe {
            *libc::__error() = 0;
        }
        #[cfg(not(target_os = "macos"))]
        unsafe {
            *libc::__errno_location() = 0;
        }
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

/// Open `path` as a directory descriptor, refusing a symlinked final
/// component (`ELOOP`).
pub fn open_dir_no_follow(path: &Path) -> io::Result<DirHandle> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path)
}

/// Open `path` no-follow and pin it. Works for files and directories.
pub fn open_handle_no_follow(path: &Path) -> io::Result<Handle> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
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
    let mut best: Option<(usize, String)> = None;
    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        // mountinfo: id parent major:minor root mountpoint options... - fstype ...
        let _id = fields.next();
        let _parent = fields.next();
        let _dev = fields.next();
        let _root = fields.next();
        let Some(mountpoint_field) = fields.next() else {
            continue;
        };
        let mountpoint = unescape_mountinfo(mountpoint_field);
        let mut after_sep = false;
        let mut fstype = None;
        for tok in fields {
            if after_sep {
                fstype = Some(tok.to_string());
                break;
            }
            if tok == "-" {
                after_sep = true;
            }
        }
        let Some(fstype) = fstype else { continue };
        let covers = mountpoint == "/"
            || target == mountpoint
            || target
                .strip_prefix(&mountpoint)
                .is_some_and(|rest| rest.starts_with('/'));
        if covers
            && best
                .as_ref()
                .is_none_or(|(len, _)| mountpoint.len() >= *len)
        {
            best = Some((mountpoint.len(), fstype));
        }
    }
    best.map(|(_, fstype)| fstype)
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

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target/fsident-tests")
            .join(name);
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
    fn escaped_space_in_mountpoint_matches() {
        assert_eq!(
            fstype_for_mountinfo(MOUNTS, "/mnt/my drive/vault").as_deref(),
            Some("exfat")
        );
    }
}
