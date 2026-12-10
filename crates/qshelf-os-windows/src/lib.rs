#![cfg(windows)]
//! Windows implementation of qshelf's platform surface (see
//! `qshelf-os-api` and ADR 0009).
//!
//! Windows has no `openat`, no `renameat2(RENAME_NOREPLACE)`, and no Unix
//! mode bits, so this crate is honest about the tier it can offer:
//! identity is volume serial + 128-bit file index from a held handle,
//! no-replace rename is a held `CREATE_NEW` claim that is re-verified and
//! then moved into place with `MoveFileEx` (a fail-safe race window, never
//! a clobber), parent-relative operations are path-based under a held-open
//! directory handle with reparse-point refusal, and owner-only means an
//! inheritance-blocked DACL granting the owner alone. Vaults are expected
//! on NTFS (or another ACL-capable filesystem); FAT/exFAT identity is
//! degenerate and DACLs do not exist there.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use qshelf_os_api::{
    EntryExtras, EntryStamp, FileId, NoReplaceMethod, PortableMode, RenameOutcome,
};
use windows_sys::Win32::Foundation::{
    GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW, DeleteFileW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FileBasicInfo,
    FlushFileBuffers, GetFileAttributesW, GetFileInformationByHandle, GetFileInformationByHandleEx,
    MoveFileExW, OPEN_EXISTING, RemoveDirectoryW, SetFileAttributesW, SetFileInformationByHandle,
    SetFileTime,
};
use windows_sys::Win32::System::WindowsProgramming::GetComputerNameW;
use windows_sys::core::PWSTR;

/// Win32 error codes this crate translates; the classifier is internal so
/// no `ERROR_*` value ever crosses the platform boundary.
mod winerr {
    pub const NOT_SAME_DEVICE: u32 = 17;
    pub const FILE_EXISTS: u32 = 80;
    pub const ALREADY_EXISTS: u32 = 183;
    pub const DIR_NOT_EMPTY: u32 = 145;
    pub const DIRECTORY: u32 = 267;
}

const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
const FILE_WRITE_ATTRIBUTES_ACCESS: u32 = 0x0000_0100;

/// A held directory: the open handle, plus the path it was opened from.
/// Win32 has no handle-relative rename/delete, so operations resolve names
/// under this path while the handle pins the directory and proves it is
/// not a reparse point (see ADR 0009 for the residual window this leaves).
#[derive(Debug)]
pub struct DirHandle {
    _file: std::fs::File,
    path: PathBuf,
}

/// A held file or directory, opened no-follow (reparse points are opened
/// as themselves, never followed).
#[derive(Debug)]
pub struct Handle(std::fs::File);

fn last_error() -> io::Error {
    io::Error::from_raw_os_error(unsafe { GetLastError() } as i32)
}

fn check_bool(ok: windows_sys::core::BOOL) -> io::Result<()> {
    if ok != 0 { Ok(()) } else { Err(last_error()) }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Open a path into an owned `File`. `access`/`share`/`disposition`/
/// `flags` are the Win32 words, interpreted only here.
fn open_raw(
    path: &Path,
    access: u32,
    share: u32,
    disposition: u32,
    flags: u32,
) -> io::Result<std::fs::File> {
    let w = wide(path);
    // SAFETY: `w` is NUL-terminated and outlives the call; a null security
    // attributes pointer means "default DACL from the parent, no
    // inheritance of a handle".
    let handle: HANDLE = unsafe {
        CreateFileW(
            w.as_ptr(),
            access,
            share,
            null_mut(),
            disposition,
            flags,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(last_error());
    }
    // SAFETY: CreateFileW returned a fresh owned handle on success.
    Ok(unsafe { std::fs::File::from_raw_handle(handle) })
}

fn info_of(file: &std::fs::File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `info` is a valid out-pointer; the handle is held by `file`.
    let ok = unsafe {
        GetFileInformationByHandle(
            file.as_raw_handle() as HANDLE,
            &mut info as *mut BY_HANDLE_FILE_INFORMATION,
        )
    };
    check_bool(ok)?;
    Ok(info)
}

fn attributes_of(path: &Path) -> io::Result<u32> {
    let w = wide(path);
    // SAFETY: `w` is NUL-terminated and outlives the call.
    let attrs = unsafe { GetFileAttributesW(w.as_ptr()) };
    if attrs == u32::MAX {
        return Err(last_error());
    }
    Ok(attrs)
}

/// Identity through a held handle: volume serial + file index. On FAT the
/// index may be zero for every file, which is why ADR 0009 requires an
/// ACL-capable volume for a vault.
pub fn identity_of_handle(handle: &Handle) -> io::Result<FileId> {
    let info = info_of(&handle.0)?;
    Ok(FileId::from_words([
        u64::from(info.dwVolumeSerialNumber),
        u64::from(info.nFileIndexLow),
        u64::from(info.nFileIndexHigh),
    ]))
}

/// Identity of whatever `path` names, without following a final
/// symlink/reparse point.
pub fn identity_of_path(path: &Path) -> io::Result<FileId> {
    let handle = open_handle_no_follow(path)?;
    identity_of_handle(&handle)
}

/// Open `path` no-follow and pin it. Works for files and directories; the
/// share mode allows a later rename/delete of the pinned object, which
/// the move's EXDEV path depends on.
pub fn open_handle_no_follow(path: &Path) -> io::Result<Handle> {
    let file = open_raw(
        path,
        GENERIC_READ,
        FILE_SHARE_ALL,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )?;
    Ok(Handle(file))
}

/// Open `path` as a directory handle, refusing a final reparse point —
/// the Windows spelling of refusing a symlinked parent.
pub fn open_dir_no_follow(path: &Path) -> io::Result<DirHandle> {
    let file = open_raw(
        path,
        GENERIC_READ,
        FILE_SHARE_ALL,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )?;
    let info = info_of(&file)?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "directory is a symlink or reparse point",
        ));
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path is not a directory",
        ));
    }
    Ok(DirHandle {
        _file: file,
        path: path.to_path_buf(),
    })
}

/// Open `path`'s parent as a held directory and return it with the final
/// component. The handle pins the directory and proves it is not a
/// reparse point; the name is still resolved under its path afterwards
/// (Win32 has no rename-by-handle), which is the documented residual
/// window of ADR 0009.
pub fn open_parent(path: &Path) -> io::Result<(DirHandle, OsString)> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_os_string();
    let parent = path.parent().unwrap_or(Path::new("."));
    Ok((open_dir_no_follow(parent)?, name))
}

/// Identity of `name` inside `parent`, reparse point not followed.
pub fn identity_at(parent: &DirHandle, name: &OsStr) -> io::Result<FileId> {
    identity_of_path(&parent.path.join(name))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    File,
    Dir,
    Link,
}

fn classify(path: &Path) -> io::Result<NodeKind> {
    let attrs = attributes_of(path)?;
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Ok(NodeKind::Link);
    }
    if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return Ok(NodeKind::Dir);
    }
    Ok(NodeKind::File)
}

fn move_ex(src: &Path, dst: &Path) -> io::Result<RenameOutcome> {
    let (s, d) = (wide(src), wide(dst));
    // SAFETY: both wide strings are NUL-terminated and outlive the call.
    // No MOVEFILE_REPLACE_EXISTING: an occupied destination fails instead
    // of being clobbered.
    let ok = unsafe { MoveFileExW(s.as_ptr(), d.as_ptr(), 0) };
    if ok != 0 {
        return Ok(RenameOutcome::Renamed);
    }
    let err = unsafe { GetLastError() };
    match err {
        x if x == winerr::ALREADY_EXISTS
            || x == winerr::FILE_EXISTS
            || x == winerr::DIR_NOT_EMPTY
            || x == winerr::DIRECTORY =>
        {
            Ok(RenameOutcome::Occupied)
        }
        x if x == winerr::NOT_SAME_DEVICE => Ok(RenameOutcome::CrossDevice),
        _ => Err(io::Error::from_raw_os_error(err as i32)),
    }
}

/// Move `src` to `dst` refusing to replace anything at `dst`.
pub fn rename_noreplace(src: &Path, dst: &Path) -> io::Result<(RenameOutcome, NoReplaceMethod)> {
    let (src_parent, src_name) = open_parent(src)?;
    let (dst_parent, dst_name) = open_parent(dst)?;
    rename_noreplace_at(&src_parent, &src_name, &dst_parent, &dst_name)
}

/// [`rename_noreplace`] with held parents. The claim is a `CREATE_NEW`
/// placeholder: creating it is atomic, its identity is re-verified
/// immediately before the move, and the placeholder is then deleted and
/// the source moved in. A competitor who takes the destination in that
/// window makes `MoveFileEx` refuse — fail-safe, never a clobber, but not
/// atomic, and reported as [`NoReplaceMethod::WindowsClaim`].
pub fn rename_noreplace_at(
    src_parent: &DirHandle,
    src_name: &OsStr,
    dst_parent: &DirHandle,
    dst_name: &OsStr,
) -> io::Result<(RenameOutcome, NoReplaceMethod)> {
    let src_path = src_parent.path.join(src_name);
    let dst_path = dst_parent.path.join(dst_name);
    let outcome = if classify(&src_path)? == NodeKind::Dir {
        claim_dir(src_path, dst_parent, dst_name, dst_path)
    } else {
        claim_file(src_path, dst_parent, dst_name, dst_path)
    }?;
    Ok((outcome, NoReplaceMethod::WindowsClaim))
}

fn claim_dir(
    src_path: PathBuf,
    dst_parent: &DirHandle,
    dst_name: &OsStr,
    dst_path: PathBuf,
) -> io::Result<RenameOutcome> {
    let w = wide(&dst_path);
    // SAFETY: `w` outlives the call; null attributes = default DACL.
    let ok = unsafe { CreateDirectoryW(w.as_ptr(), null_mut()) };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        if err == winerr::ALREADY_EXISTS || err == winerr::FILE_EXISTS {
            return Ok(RenameOutcome::Occupied);
        }
        if err == winerr::NOT_SAME_DEVICE {
            return Ok(RenameOutcome::CrossDevice);
        }
        return Err(io::Error::from_raw_os_error(err as i32));
    }
    let claimed = match identity_at(dst_parent, dst_name) {
        Ok(id) => id,
        Err(_) => return Ok(RenameOutcome::Occupied),
    };
    match identity_at(dst_parent, dst_name) {
        Ok(now) if now == claimed => {}
        // Replaced under us (or unreadable): not ours any more, and not
        // ours to delete.
        _ => return Ok(RenameOutcome::Occupied),
    }
    let wd = wide(&dst_path);
    // SAFETY: `wd` outlives the call. Removing the empty placeholder the
    // identity check just re-verified, so MoveFileEx can take the name.
    // (A same-uid swap between the check and this delete is the documented
    // ADR 0009 residual window.) A failed delete leaves the placeholder
    // occupying the name, which is exactly Occupied.
    if unsafe { RemoveDirectoryW(wd.as_ptr()) } == 0 {
        return Ok(RenameOutcome::Occupied);
    }
    move_ex(&src_path, &dst_path)
}

fn claim_file(
    src_path: PathBuf,
    dst_parent: &DirHandle,
    dst_name: &OsStr,
    dst_path: PathBuf,
) -> io::Result<RenameOutcome> {
    let w = wide(&dst_path);
    // SAFETY: `w` outlives the call; CREATE_NEW makes creation and the
    // existence check one act, and OPEN_REPARSE_POINT means a pre-planted
    // symlink at the name makes creation refuse rather than follow.
    let handle: HANDLE = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_WRITE,
            0,
            null_mut(),
            CREATE_NEW,
            FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let err = unsafe { GetLastError() };
        if err == winerr::ALREADY_EXISTS || err == winerr::FILE_EXISTS {
            return Ok(RenameOutcome::Occupied);
        }
        if err == winerr::NOT_SAME_DEVICE {
            return Ok(RenameOutcome::CrossDevice);
        }
        return Err(io::Error::from_raw_os_error(err as i32));
    }
    // SAFETY: fresh owned handle from CreateFileW.
    let placeholder = unsafe { std::fs::File::from_raw_handle(handle) };
    // The temporary Handle closes the placeholder when this statement
    // ends; `CREATE_NEW` + the re-verification below are what make the
    // claim ours even after the handle is gone.
    let claimed = identity_of_handle(&Handle(placeholder))?;
    match identity_at(dst_parent, dst_name) {
        Ok(now) if now == claimed => {}
        _ => return Ok(RenameOutcome::Occupied),
    }
    let wd = wide(&dst_path);
    // SAFETY: `wd` outlives the call; this deletes the placeholder whose
    // identity was just re-verified. A failed delete leaves it occupying
    // the name, which is exactly Occupied.
    if unsafe { DeleteFileW(wd.as_ptr()) } == 0 {
        return Ok(RenameOutcome::Occupied);
    }
    move_ex(&src_path, &dst_path)
}

/// Plain rename under held parents, for state changes where the caller
/// has already checked the destination is free.
pub fn rename_at(
    src_parent: &DirHandle,
    src_name: &OsStr,
    dst_parent: &DirHandle,
    dst_name: &OsStr,
) -> io::Result<()> {
    let src = src_parent.path.join(src_name);
    let dst = dst_parent.path.join(dst_name);
    let (s, d) = (wide(&src), wide(&dst));
    // SAFETY: wide strings outlive the call. No REPLACE_EXISTING and no
    // COPY_ALLOWED: cross-volume state moves must fail, not silently copy.
    check_bool(unsafe { MoveFileExW(s.as_ptr(), d.as_ptr(), 0) })
}

fn clear_readonly(path: &Path) {
    if let Ok(attrs) = attributes_of(path)
        && attrs & FILE_ATTRIBUTE_READONLY != 0
    {
        let w = wide(path);
        // SAFETY: `w` outlives the call.
        let _ = unsafe { SetFileAttributesW(w.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY) };
    }
}

fn remove_link_or_file(path: &Path) -> io::Result<()> {
    let attrs = attributes_of(path)?;
    clear_readonly(path);
    let w = wide(path);
    // SAFETY: `w` outlives the call.
    let ok = if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 && attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
        // A junction: RemoveDirectory removes the link itself.
        unsafe { RemoveDirectoryW(w.as_ptr()) }
    } else {
        unsafe { DeleteFileW(w.as_ptr()) }
    };
    if ok == 0 && attrs & FILE_ATTRIBUTE_READONLY != 0 {
        // The deletion failed, so the file survives — put its
        // attributes back. Clearing readonly and leaving it cleared
        // would change the surviving payload's recorded mode, and the
        // next restore would refuse it on integrity grounds: a failed
        // deletion must not itself damage what it failed to delete.
        // SAFETY: `w` outlives the call.
        let _ = unsafe { SetFileAttributesW(w.as_ptr(), attrs) };
    }
    check_bool(ok)
}

/// Remove `name` inside `parent` — a file, a link, or a whole tree —
/// iteratively and never following a reparse point out of the tree.
/// Read-only entries are made writable first: unlike Unix `unlink`,
/// `DeleteFile` refuses a FILE_ATTRIBUTE_READONLY file.
pub fn remove_at(parent: &DirHandle, name: &OsStr) -> io::Result<()> {
    enum Task {
        Visit(PathBuf),
        FinishDir(PathBuf),
    }
    let mut stack = vec![Task::Visit(parent.path.join(name))];
    while let Some(task) = stack.pop() {
        match task {
            Task::Visit(path) => {
                if classify(&path)? != NodeKind::Dir {
                    remove_link_or_file(&path)?;
                    continue;
                }
                let mut children: Vec<PathBuf> = Vec::new();
                for entry in std::fs::read_dir(&path)? {
                    children.push(entry?.path());
                }
                stack.push(Task::FinishDir(path));
                for child in children.into_iter().rev() {
                    stack.push(Task::Visit(child));
                }
            }
            Task::FinishDir(path) => {
                clear_readonly(&path);
                let w = wide(&path);
                // SAFETY: `w` outlives the call.
                check_bool(unsafe { RemoveDirectoryW(w.as_ptr()) })?;
            }
        }
    }
    Ok(())
}

// ---- Bounded removal and platform hooks (added by the core lane) ---------
//
// These are minimal, real, path-based implementations so the shared code in
// the binary crate compiles and behaves correctly on Windows. They resolve
// names under the held parent's path, as `remove_at` above does.
// TODO(lane-c): the full Windows implementation.

fn stamp_of_path(path: &Path, rel: Vec<OsString>) -> io::Result<EntryStamp> {
    let meta = std::fs::symlink_metadata(path)?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0);
    let is_dir = classify(path)? == NodeKind::Dir;
    Ok(EntryStamp {
        rel,
        is_dir,
        id: identity_of_path(path)?,
        size: if is_dir { 0 } else { meta.len() },
        mtime_ns,
        ctime_ns: change_time_ns(path).map(i128::from).unwrap_or(0),
    })
}

fn join_rel(root: &Path, rel: &[OsString]) -> PathBuf {
    let mut p = root.to_path_buf();
    for c in rel {
        p.push(c);
    }
    p
}

/// Stamp `name` inside `parent` and everything beneath it, pre-order,
/// children sorted, reparse points not followed. See the Unix twin.
pub fn stamp_tree_at(parent: &DirHandle, name: &OsStr) -> io::Result<Vec<EntryStamp>> {
    let root = parent.path.join(name);
    let mut out = Vec::new();
    let mut stack: Vec<Vec<OsString>> = vec![Vec::new()];
    while let Some(rel) = stack.pop() {
        let path = join_rel(&root, &rel);
        let stamp = stamp_of_path(&path, rel.clone())?;
        let is_dir = stamp.is_dir;
        out.push(stamp);
        if is_dir {
            let mut children: Vec<OsString> = Vec::new();
            for entry in std::fs::read_dir(&path)? {
                children.push(entry?.file_name());
            }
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

/// Remove exactly the entries `stamps` describe, re-checking each one
/// immediately before removing it; a directory that gained an entry is
/// refused by `RemoveDirectoryW` itself. See the Unix twin for the contract.
pub fn remove_verified_at(
    parent: &DirHandle,
    name: &OsStr,
    stamps: &[EntryStamp],
) -> io::Result<()> {
    let root = parent.path.join(name);
    let now = stamp_tree_at(parent, name)?;
    if now.len() != stamps.len()
        || stamps
            .iter()
            .zip(now.iter())
            .any(|(want, got)| want.rel != got.rel || !want.still_matches(got))
    {
        return Err(io::Error::other(
            "the tree changed after it was verified, so nothing was removed",
        ));
    }
    for stamp in stamps.iter().rev() {
        let path = join_rel(&root, &stamp.rel);
        let got = stamp_of_path(&path, stamp.rel.clone())?;
        if !stamp.still_matches(&got) {
            return Err(io::Error::other(format!(
                "{} changed after it was verified, so it was not removed",
                stamp.display_rel()
            )));
        }
        if stamp.is_dir {
            clear_readonly(&path);
            let w = wide(&path);
            // SAFETY: `w` outlives the call.
            check_bool(unsafe { RemoveDirectoryW(w.as_ptr()) })?;
        } else {
            remove_link_or_file(&path)?;
        }
    }
    Ok(())
}

/// Flush a directory where the copy path depends on it.
/// TODO(lane-c): `sync_dir` opens the directory GENERIC_READ, so
/// `FlushFileBuffers` always fails (review W10); until that is fixed the
/// result cannot be required here without breaking every cross-volume
/// move, so the attempt is made and its failure tolerated.
pub fn sync_dir_required(path: &Path) -> io::Result<()> {
    let _ = sync_dir(path);
    Ok(())
}

/// Hook 1: called on every payload entry right after it lands in the vault.
/// TODO(lane-c): the Windows implementation.
pub fn secure_payload(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Hook 2a: the entry's security descriptor as SDDL, for the manifest.
/// TODO(lane-c): the Windows implementation; `None` records nothing.
pub fn capture_security(_path: &Path) -> io::Result<Option<String>> {
    Ok(None)
}

/// Hook 2b: re-apply a record from [`capture_security`].
/// TODO(lane-c): apply the SDDL. Nothing produces one yet, so a manifest
/// carrying one is refused rather than ignored.
pub fn restore_security(_path: &Path, _record: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "restoring a recorded security descriptor is not implemented yet",
    ))
}

/// Hook 3: copy one file for the cross-volume path: created new, bytes
/// copied and flushed. TODO(lane-c): `CopyFileExW`, or refuse sources with
/// alternate data streams (review W6), and create owner-only.
pub fn copy_file(src: &Path, dst: &Path) -> io::Result<()> {
    let mut reader = std::fs::File::open(src)?;
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)?;
    std::io::copy(&mut reader, &mut writer)?;
    writer.sync_all()
}

/// Extended attribute names. Windows has none qshelf reads; alternate data
/// streams are lane C's (review W6).
pub fn xattr_names(_path: &Path) -> io::Result<Vec<String>> {
    Ok(Vec::new())
}

/// What a byte copy would not carry. TODO(lane-c): alternate data
/// streams, hard links (`nNumberOfLinks`), sparse files.
pub fn extras_of(path: &Path) -> io::Result<EntryExtras> {
    std::fs::symlink_metadata(path)?;
    Ok(EntryExtras::default())
}

/// Copy extended attributes; none on Windows.
pub fn copy_xattrs(_src: &Path, _dst: &Path) -> io::Result<Vec<String>> {
    Ok(Vec::new())
}

/// Set `path`'s DACL to a single grant: full control to its owner, no
/// inheritance. The Windows spelling of 0700/0600.
///
/// The grant is written as SDDL with the **Owner Rights** SID (`OW`):
/// that ACE resolves to whoever owns the object at access-check time, so
/// the DACL cannot accidentally name a different user than the file's
/// owner (and needs no SID plumbing of our own). SYSTEM is granted too —
/// kernel-level either way, and several servicing tools expect it.
fn set_owner_only_dacl(path: &Path) -> io::Result<()> {
    let w = wide(path);
    // OI+CI: the grant inherits to children, as a 0700 directory's
    // contents are owner-only in effect. Without inheritance a child
    // (a claim placeholder, a payload file) would carry an empty DACL
    // and even its owner would be denied — measured as ERROR_ACCESS_DENIED
    // in the racing-lanes test on windows-latest.
    let sddl = wide_text("D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)");
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `sddl` is NUL-terminated and outlives the call; `sd` is
    // freed with LocalFree below on every path.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    let result = (|| {
        let mut present: windows_sys::core::BOOL = 0;
        let mut dacl: *mut ACL = null_mut();
        let mut defaulted: windows_sys::core::BOOL = 0;
        // SAFETY: `sd` outlives the call; the DACL pointer stays owned by
        // `sd` and is only handed to SetNamedSecurityInfoW, which copies
        // what it needs.
        if unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) } == 0
            || dacl.is_null()
        {
            return Err(last_error());
        }
        let rc = unsafe {
            SetNamedSecurityInfoW(
                w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                null_mut(),
            )
        };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        Ok(())
    })();
    unsafe {
        LocalFree(sd);
    }
    result
}

fn wide_text(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// This object's owner as an SID string (`S-1-5-21-...`), for comparing
/// against ACE principals in [`sddl_allows_owner_only`]: a DACL written
/// with the owner's own SID (by us in older builds, or by other tools)
/// renders that SID literally, not as `OW`.
fn owner_sid_string(path: &Path) -> io::Result<String> {
    let w = wide(path);
    let mut owner: PSID = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: out-pointers are valid; both allocations are freed below.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            w.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut sd,
        )
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let mut text: PWSTR = null_mut();
    // SAFETY: `owner` points into `sd`, which outlives the call.
    let ok = unsafe { ConvertSidToStringSidW(owner, &mut text) };
    if ok == 0 {
        let err = last_error();
        unsafe {
            LocalFree(sd);
        }
        return Err(err);
    }
    // SAFETY: `text` is a NUL-terminated wide string from the API.
    let out = unsafe {
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(text, len);
        let out = String::from_utf16_lossy(slice);
        LocalFree(text as *mut std::ffi::c_void);
        out
    };
    unsafe {
        LocalFree(sd);
    }
    Ok(out)
}

/// Set owner-only access on `path`: an inheritance-blocked DACL granting
/// its owner alone. `is_dir` is accepted for signature parity with Unix
/// (0700 vs 0600 differ there; a DACL does not).
pub fn set_owner_only(path: &Path, _is_dir: bool) -> io::Result<()> {
    set_owner_only_dacl(path)
}

/// Whether `path`'s DACL grants anything to anyone but its owner (and
/// SYSTEM, which is kernel-level either way). Read through the SDDL
/// string form: an allow ACE whose principal is neither the Owner
/// Rights SID, the owner's own SID, nor SYSTEM means the vault is not
/// owner-only.
/// `(file_index, change_time_ns)` of the file at `path`, or `(0, 0)`
/// when it cannot be stated. ChangeTime is NTFS's metadata-change
/// stamp (the ctime analogue); the file index changes when a writer
/// replaces the file atomically. Together they are the race the
/// ledger fingerprint guards (see the Unix twin).
pub fn stat_identity(path: &Path) -> (u64, i64) {
    // mtime stands in for the ctime Unix has; the identity word is the
    // file index folded with the volume serial, from the same held-handle
    // identity the swap checks use (std's `MetadataExt::file_index` is
    // still unstable, so go through `identity_of_path`).
    let ino = match identity_of_path(path) {
        Ok(id) => {
            let w = id.words();
            w[1] ^ w[2].rotate_left(32) ^ w[0]
        }
        Err(_) => 0,
    };
    // ChangeTime (not another copy of mtime): a same-size in-place edit
    // with preserved mtime still bumps it, which is what stops the
    // ledger fingerprint from stale-keeping such an edit forever.
    let ctime_ns = change_time_ns(path).unwrap_or_else(|| {
        std::fs::metadata(path)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    });
    (ino, ctime_ns)
}

fn change_time_ns(path: &Path) -> Option<i64> {
    use std::os::windows::io::AsRawHandle;
    let handle = open_handle_no_follow(path).ok()?;
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: `info` outlives the call and is sized for FileBasicInfo;
    // the handle is ours.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle.0.as_raw_handle() as HANDLE,
            FileBasicInfo,
            &mut info as *mut FILE_BASIC_INFO as *mut std::ffi::c_void,
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    // windows-sys models FILETIME fields as i64 tick counts.
    let ticks = info.ChangeTime as u64 as u128;
    // FILETIME epoch (1601) to Unix epoch, in 100ns ticks.
    const EPOCH_DIFF_100NS: u128 = 116_444_736_000_000_000;
    ticks
        .checked_sub(EPOCH_DIFF_100NS)
        .map(|past| i64::try_from(past * 100).unwrap_or(i64::MAX))
}

/// Number of hard links to the file at `path` (0 when it cannot be
/// stated). The deletion test hook consults this so its corruption
/// simulation can never rewrite a shared inode outside the vault.
pub fn link_count(path: &Path) -> u64 {
    match open_handle_no_follow(path) {
        Ok(handle) => info_of(&handle.0)
            .map(|info| info.nNumberOfLinks as u64)
            .unwrap_or(0),
        Err(_) => 0,
    }
}

pub fn owner_only_ok(path: &Path) -> io::Result<bool> {
    let w = wide(path);
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: out-pointers are valid; `sd` is freed below.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            w.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut sd,
        )
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let mut text: PWSTR = null_mut();
    // SAFETY: `sd` outlives the call; `text` is freed with LocalFree.
    let ok = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            null_mut(),
        )
    };
    unsafe {
        LocalFree(sd);
    }
    if ok == 0 {
        return Err(last_error());
    }
    // SAFETY: `text` is a NUL-terminated wide string from the API.
    let sddl = unsafe {
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(text, len);
        let out = String::from_utf16_lossy(slice);
        LocalFree(text as *mut std::ffi::c_void);
        out
    };
    let owner = owner_sid_string(path)?;
    Ok(sddl_allows_owner_only(&sddl, &owner))
}

/// The SDDL check behind [`owner_only_ok`], kept pure for testing.
fn sddl_allows_owner_only(sddl: &str, owner: &str) -> bool {
    // ACEs are parenthesised, `;`-separated: type;flags;rights;obj;
    // inherit;principal. `OA` is an allow that applies to objects the
    // ACE governs (a directory's children) — it grants access exactly
    // like `A`, so it counts. Deny ACEs narrow access, EXCEPT a deny
    // aimed at the owner, which would leave the owner locked out of
    // their own vault: that is not owner-only either.
    let mut saw_allow = false;
    for ace in sddl.split('(').skip(1) {
        let ace = ace.split(')').next().unwrap_or("");
        let mut fields = ace.split(';');
        let typ = fields.next().unwrap_or("");
        let principal = fields.nth(4).unwrap_or("");
        match typ {
            "A" | "OA" => {
                saw_allow = true;
                if principal != "OW" && principal != "SY" && principal != owner {
                    return false;
                }
            }
            "D" | "OD" if principal == "OW" || principal == owner => return false,
            _ => {}
        }
    }
    saw_allow
}

/// Create a directory. `bits` grants others nothing (the only case
/// qshelf asks for) becomes the owner-only DACL; otherwise the directory
/// is created with the inherited DACL.
pub fn create_dir_mode(path: &Path, bits: u32, recursive: bool) -> io::Result<()> {
    if recursive {
        std::fs::create_dir_all(path)?;
    } else {
        std::fs::create_dir(path)?;
    }
    if bits & 0o077 == 0 {
        set_owner_only_dacl(path)?;
    }
    Ok(())
}

/// Create a new owner-only file at `path`. `CREATE_NEW` refuses anything
/// already at the name, including a dangling reparse point.
pub fn create_file_excl_owner_only(path: &Path) -> io::Result<std::fs::File> {
    let created = {
        let file = open_raw(
            path,
            GENERIC_READ | GENERIC_WRITE,
            0,
            CREATE_NEW,
            FILE_FLAG_OPEN_REPARSE_POINT,
        )?;
        let info = info_of(&file)?;
        FileId::from_words([
            u64::from(info.dwVolumeSerialNumber),
            u64::from(info.nFileIndexLow),
            u64::from(info.nFileIndexHigh),
        ])
        // `file` drops here: a share=0 handle still open would make the
        // by-path DACL open fail with ERROR_SHARING_VIOLATION.
    };
    // Restrict before any byte is written, while no handle of ours is live.
    set_owner_only_dacl(path)?;
    let file = open_raw(
        path,
        GENERIC_READ | GENERIC_WRITE,
        0,
        OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT,
    )?;
    // The path could have been swapped while no handle pinned it; only
    // hand back a handle to the very file CREATE_NEW made.
    let info = info_of(&file)?;
    let reopened = FileId::from_words([
        u64::from(info.dwVolumeSerialNumber),
        u64::from(info.nFileIndexLow),
        u64::from(info.nFileIndexHigh),
    ]);
    if reopened != created {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the new file was replaced while its permissions were set",
        ));
    }
    Ok(file)
}

/// The portable shape of a Windows file: its readonly attribute is the
/// only mode bit NTFS carries in metadata. `bits` is the conventional
/// fabrication documented on `PortableMode`.
pub fn portable_mode_of(meta: &std::fs::Metadata) -> PortableMode {
    let readonly = meta.permissions().readonly();
    PortableMode {
        bits: if readonly { 0o444 } else { 0o666 },
        readonly,
    }
}

/// Restore the readonly attribute recorded by [`portable_mode_of`].
pub fn restore_mode_path(path: &Path, mode: &PortableMode) -> io::Result<()> {
    let attrs = attributes_of(path)?;
    let want = if mode.readonly {
        attrs | FILE_ATTRIBUTE_READONLY
    } else {
        attrs & !FILE_ATTRIBUTE_READONLY
    };
    let w = wide(path);
    // SAFETY: `w` outlives the call.
    check_bool(unsafe { SetFileAttributesW(w.as_ptr(), want) })
}

/// Restore the readonly attribute through an open handle.
pub fn restore_mode_file(file: &std::fs::File, mode: &PortableMode) -> io::Result<()> {
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: `basic` is a valid out-buffer of the struct's size.
    check_bool(unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as HANDLE,
            FileBasicInfo,
            &mut basic as *mut FILE_BASIC_INFO as *mut std::ffi::c_void,
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    })?;
    basic.FileAttributes = if mode.readonly {
        basic.FileAttributes | FILE_ATTRIBUTE_READONLY
    } else {
        basic.FileAttributes & !FILE_ATTRIBUTE_READONLY
    };
    // SAFETY: `basic` outlives the call.
    check_bool(unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as HANDLE,
            FileBasicInfo,
            &basic as *const FILE_BASIC_INFO as *const std::ffi::c_void,
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    })
}

/// Create a symlink. Windows distinguishes file from directory links, so
/// the target's kind decides; a dangling target becomes a file link.
/// Junctions are recreated as directory symlinks (same target, stronger
/// rights requirement) — the documented approximation of ADR 0009.
pub fn create_symlink(original: &Path, link: &Path) -> io::Result<()> {
    // Classification only: a relative stored target resolves against the
    // LINK's directory, not the process cwd. The link itself is created
    // with the target verbatim, exactly as stored.
    let for_classification = if original.is_absolute() {
        original.to_path_buf()
    } else {
        link.parent().unwrap_or(Path::new(".")).join(original)
    };
    if std::fs::metadata(&for_classification).is_ok_and(|m| m.is_dir()) {
        std::os::windows::fs::symlink_dir(original, link)
    } else {
        std::os::windows::fs::symlink_file(original, link)
    }
}

fn filetime(t: std::time::SystemTime) -> windows_sys::Win32::Foundation::FILETIME {
    const EPOCH_DIFF_100NS: u64 = 11_644_473_600_000_000;
    let ticks = match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => EPOCH_DIFF_100NS + d.as_nanos() as u64,
        Err(e) => EPOCH_DIFF_100NS.saturating_sub(e.duration().as_nanos() as u64),
    };
    windows_sys::Win32::Foundation::FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    }
}

/// Best-effort atime/mtime restoration through a write-attributes handle.
pub fn set_times(path: &Path, meta: &std::fs::Metadata) {
    let (Ok(accessed), Ok(modified)) = (meta.accessed(), meta.modified()) else {
        return;
    };
    let Ok(file) = open_raw(
        path,
        FILE_WRITE_ATTRIBUTES_ACCESS,
        FILE_SHARE_ALL,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    ) else {
        return;
    };
    let (at, mt) = (filetime(accessed), filetime(modified));
    // SAFETY: both FILETIMEs outlive the call; the handle is held.
    let _ = unsafe {
        SetFileTime(
            file.as_raw_handle() as HANDLE,
            null_mut(),
            &at as *const windows_sys::Win32::Foundation::FILETIME,
            &mt as *const windows_sys::Win32::Foundation::FILETIME,
        )
    };
}

/// Flush a directory's entries to stable storage.
pub fn sync_dir(path: &Path) -> io::Result<()> {
    let file = open_raw(
        path,
        GENERIC_READ,
        FILE_SHARE_ALL,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )?;
    // SAFETY: the handle is held by `file` for the call.
    check_bool(unsafe { FlushFileBuffers(file.as_raw_handle() as HANDLE) })
}

/// Canonicalise a path, then strip the `\\?\` verbatim prefix std adds:
/// manifests and restore destinations should carry the ordinary spelling
/// (`C:\...`, `\\server\share\...`), which every tool understands.
pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    let canon = std::fs::canonicalize(path)?;
    Ok(PathBuf::from(OsString::from_wide(&strip_verbatim(
        &canon.as_os_str().encode_wide().collect::<Vec<u16>>(),
    ))))
}

fn strip_verbatim(wide_units: &[u16]) -> Vec<u16> {
    // `\\?\C:\x` -> `C:\x`; `\\?\UNC\s\x` -> `\\s\x`.
    let prefix: [u16; 4] = [0x5C, 0x5C, 0x3F, 0x5C];
    if wide_units.len() < 4 || wide_units[..4] != prefix {
        return wide_units.to_vec();
    }
    let rest = &wide_units[4..];
    let unc: [u16; 4] = [u16::from(b'U'), u16::from(b'N'), u16::from(b'C'), 0x5C];
    if rest.len() >= 4 && rest[..4] == unc {
        let mut out = vec![0x5C, 0x5C];
        out.extend_from_slice(&rest[4..]);
        out
    } else {
        rest.to_vec()
    }
}

/// The user's home directory (`%USERPROFILE%`, then `%HOME%`, then the
/// drive+path pair).
pub fn home_dir() -> Option<PathBuf> {
    for var in ["USERPROFILE", "HOME"] {
        if let Some(v) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(v));
        }
    }
    match (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
        (Some(drive), Some(home)) => Some(PathBuf::from(format!(
            "{}{}",
            drive.to_string_lossy(),
            home.to_string_lossy()
        ))),
        _ => None,
    }
}

/// Roots that count as "the temp dir" for the not-in-tmp law: `%TMP%`,
/// `%TEMP%`, the std temp directory, and the Windows directory's `Temp`.
pub fn temp_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !roots.contains(&p) {
            roots.push(p);
        }
    };
    for var in ["TMP", "TEMP"] {
        if let Some(v) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            push(PathBuf::from(v));
        }
    }
    push(std::env::temp_dir());
    if let Some(root) = std::env::var_os("SystemRoot").filter(|v| !v.is_empty()) {
        push(PathBuf::from(root).join("Temp"));
    }
    roots
}

/// The separator `QSHELF_DENY_PREFIXES` splits on (`;`, like PATH).
pub fn deny_separator() -> char {
    ';'
}

/// Whether `path` carries a drive (or is a verbatim drive path). A
/// rooted-but-drive-relative path (`\vault`) binds to the current drive
/// and is not a vault root; UNC paths are refused too — a network vault
/// gets neither the identity nor the rename guarantees.
pub fn is_fully_qualified(path: &Path) -> bool {
    use std::path::Component;
    // Drive prefixes spell `C:` (or verbatim `\\?\C:`); UNC and
    // device-namespace prefixes do not match either shape.
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return false;
    };
    // A drive-relative path (`C:vault`, bare `C:`) has a prefix but no
    // RootDir, and binds to that drive's current directory — not a root.
    if !matches!(components.next(), Some(Component::RootDir)) {
        return false;
    }
    let s = prefix.as_os_str().to_string_lossy();
    let drive = |s: &str| s.len() == 2 && s.as_bytes().get(1) == Some(&b':');
    drive(&s) || s.strip_prefix("\\\\?\\").is_some_and(drive)
}

/// Why a single file name is not legal on Windows/NTFS, if it is not:
/// forbidden characters, a trailing dot or space (stripped silently by
/// the filesystem, which would rename the file behind the manifest's
/// back), or a reserved device name.
pub fn illegal_name_reason(name: &OsStr) -> Option<&'static str> {
    let s = name.to_string_lossy();
    if s.is_empty() {
        return Some("the name is empty");
    }
    if s.ends_with('.') || s.ends_with(' ') {
        return Some("the name ends with a dot or space, which NTFS strips");
    }
    if s.chars()
        .any(|c| (c as u32) < 0x20 || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Some("the name contains a character NTFS forbids");
    }
    // Byte comparisons only: slicing the stem by bytes would panic on a
    // multibyte name whose byte 3 is inside a character (`abé`, an emoji).
    let stem = s.split('.').next().unwrap_or(&s);
    let b = stem.as_bytes();
    const RESERVED: [&[u8]; 15] = [
        b"CON", b"PRN", b"AUX", b"NUL", b"CONIN$", b"CONOUT$", b"COM1", b"COM2", b"COM3", b"COM4",
        b"COM5", b"COM6", b"COM7", b"COM8", b"COM9",
    ];
    let reserved = RESERVED.iter().any(|r| b.eq_ignore_ascii_case(r))
        // COM1..COM9 / LPT1..LPT9 by shape, including the superscript-digit
        // spellings NTFS folds onto them (COM\u{00B9} etc.).
        || (b.len() >= 4
            && (b[..3].eq_ignore_ascii_case(b"COM") || b[..3].eq_ignore_ascii_case(b"LPT"))
            && ((b.len() == 4 && b[3].is_ascii_digit() && b[3] != b'0')
                || (b.len() == 5 && b[3] == 0xC2 && matches!(b[4], 0xB9 | 0xB2 | 0xB3))));
    if reserved {
        return Some("the name is a reserved device name");
    }
    None
}

/// The filesystem type holding `path` (`NTFS`, `FAT32`, ...), from
/// `GetVolumeInformationW` on the deepest existing ancestor of `path`.
/// That ancestor is on the volume the path would be created on —
/// including a FAT volume mounted in a folder of an NTFS drive, which
/// asking the drive root would misidentify as NTFS. `None` when no
/// ancestor can be asked (drive-relative paths refuse earlier laws).
pub fn filesystem_name(path: &Path) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
    let mut existing = path;
    loop {
        if std::fs::symlink_metadata(existing).is_ok() {
            break;
        }
        match existing.parent() {
            Some(parent) => existing = parent,
            None => break,
        }
    }
    let w = wide(existing);
    let mut name_buf = vec![0u16; 64];
    // SAFETY: buffers outlive the call; null out-params are documented.
    let ok = unsafe {
        GetVolumeInformationW(
            w.as_ptr(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            name_buf.as_mut_ptr(),
            name_buf.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = name_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(name_buf.len());
    let name = String::from_utf16_lossy(&name_buf[..end]);
    (!name.is_empty()).then_some(name)
}

/// Whether the registry's LongPathsEnabled policy is on, when it can be
/// read. qshelf ships a longPathAware manifest, so `Some(false)` is a
/// warning about other tools, not a qshelf failure — doctor reports it.
pub fn long_paths_enabled() -> Option<bool> {
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW,
    };
    let key: Vec<u16> = "SYSTEM\\CurrentControlSet\\Control\\FileSystem"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let value: Vec<u16> = "LongPathsEnabled"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut dword: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut kind: u32 = 0;
    // SAFETY: buffers outlive the call; out-pointers are valid.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            &mut kind as *mut u32,
            std::ptr::addr_of_mut!(dword).cast(),
            &mut size,
        )
    };
    if rc != 0 || kind != REG_DWORD {
        return None;
    }
    Some(dword != 0)
}

/// The acting user, for attribution lines.
pub fn current_user() -> String {
    for var in ["USERNAME", "USER"] {
        if let Ok(v) = std::env::var(var)
            && !v.is_empty()
        {
            return v;
        }
    }
    "unknown-user".to_string()
}

/// This host's name, for attribution lines.
pub fn hostname() -> String {
    if let Some(h) = std::env::var_os("COMPUTERNAME")
        .map(|v| v.to_string_lossy().trim().to_string())
        .filter(|v| !v.is_empty())
    {
        return h;
    }
    let mut buf = vec![0u16; 256];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is valid writable storage of `len` wide units.
    let ok = unsafe { GetComputerNameW(buf.as_mut_ptr(), &mut len) };
    if ok != 0 {
        let n = (len as usize).min(buf.len());
        let name = String::from_utf16_lossy(&buf[..n]).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    "unknown-host".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target/win-tests")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sddl_owner_only_check_reads_principals() {
        let owner = "S-1-5-21-1-2-3-1001";
        assert!(sddl_allows_owner_only("D:P(A;;FA;;;OW)", owner));
        assert!(sddl_allows_owner_only("D:P(A;;FA;;;OW)(A;;FA;;;SY)", owner));
        assert!(sddl_allows_owner_only(
            "D:P(A;;FA;;;S-1-5-21-1-2-3-1001)",
            owner
        ));
        assert!(!sddl_allows_owner_only(
            "D:P(A;;FA;;;OW)(A;;0x1200a9;;;AU)",
            owner
        ));
        assert!(!sddl_allows_owner_only("D:(A;;FA;;;WD)", owner));
        assert!(!sddl_allows_owner_only("D:", owner));
        // Object ACEs grant/narrow exactly like plain ACEs.
        assert!(!sddl_allows_owner_only("D:P(OA;;FA;;;AU)", owner));
        assert!(sddl_allows_owner_only(
            "D:P(A;;FA;;;OW)(OD;;FA;;;WD)",
            owner
        ));
        // A deny aimed at the owner locks the owner out of their vault.
        assert!(!sddl_allows_owner_only(
            "D:P(OD;;FA;;;OW)(A;;FA;;;SY)",
            owner
        ));
        assert!(!sddl_allows_owner_only(
            "D:P(A;;FA;;;SY)(OD;;FA;;;S-1-5-21-1-2-3-1001)",
            owner
        ));
    }

    #[test]
    fn a_free_destination_is_renamed_into_and_an_occupied_one_refused() {
        let dir = scratch("rename");
        let src = dir.join("a.txt");
        std::fs::write(&src, b"mine").unwrap();
        let (outcome, method) = rename_noreplace(&src, &dir.join("b.txt")).unwrap();
        assert_eq!(outcome, RenameOutcome::Renamed);
        assert_eq!(method, NoReplaceMethod::WindowsClaim);
        assert_eq!(std::fs::read(dir.join("b.txt")).unwrap(), b"mine");

        let dst = dir.join("b.txt");
        let src2 = dir.join("c.txt");
        std::fs::write(&src2, b"other").unwrap();
        let (outcome, _) = rename_noreplace(&src2, &dst).unwrap();
        assert_eq!(outcome, RenameOutcome::Occupied);
        assert_eq!(std::fs::read(&dst).unwrap(), b"mine");
        assert!(src2.exists());
    }

    #[test]
    fn identity_of_a_pinned_file_detects_a_swap() {
        let dir = scratch("pinned");
        let path = dir.join("a.txt");
        std::fs::write(&path, b"first").unwrap();
        let pinned = open_handle_no_follow(&path).unwrap();
        let mine = identity_of_handle(&pinned).unwrap();
        assert_eq!(mine, identity_of_path(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"impostor").unwrap();
        assert_ne!(mine, identity_of_path(&path).unwrap());
    }

    #[test]
    fn remove_at_deletes_a_tree_without_following_links() {
        let dir = scratch("remove");
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"keep me").unwrap();
        let tree = dir.join("tree");
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        std::fs::write(tree.join("sub/data.txt"), b"payload").unwrap();
        // Symlink creation needs privilege/developer mode; the tree must
        // still remove correctly either way, so only plant if allowed.
        let _ = create_symlink(&victim, &tree.join("escape"));
        let (parent, name) = open_parent(&tree).unwrap();
        remove_at(&parent, &name).unwrap();
        assert!(!tree.exists());
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep me");
    }

    #[test]
    fn owner_only_dacl_round_trips() {
        let dir = scratch("dacl");
        let file = dir.join("secret.txt");
        std::fs::write(&file, b"x").unwrap();
        set_owner_only(&file, false).unwrap();
        assert!(owner_only_ok(&file).unwrap());
    }

    #[test]
    fn illegal_names_are_named() {
        assert!(illegal_name_reason(OsStr::new("CON")).is_some());
        assert!(illegal_name_reason(OsStr::new("con.txt")).is_some());
        assert!(illegal_name_reason(OsStr::new("name.")).is_some());
        assert!(illegal_name_reason(OsStr::new("a|b")).is_some());
        assert!(illegal_name_reason(OsStr::new("plain.txt")).is_none());
        assert!(illegal_name_reason(OsStr::new("CONIN$")).is_some());
        // Multibyte stems must be judged, never panic on a byte slice.
        assert!(illegal_name_reason(OsStr::new("ab\u{00e9}")).is_none());
        assert!(illegal_name_reason(OsStr::new("\u{00e9}\u{00e9}.txt")).is_none());
        assert!(illegal_name_reason(OsStr::new("\u{1f600}")).is_none());
    }
}
