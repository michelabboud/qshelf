#![cfg(windows)]
//! Windows implementation of qshelf's platform surface (see
//! `qshelf-os-api` and ADR 0009).
//!
//! Windows has no `openat`, no `renameat2(RENAME_NOREPLACE)`, and no Unix
//! mode bits, so this crate is honest about the tier it can offer:
//! identity is volume serial + 128-bit file id (`FILE_ID_INFO`) from a
//! held handle; a no-replace move is `MoveFileEx` without
//! `MOVEFILE_REPLACE_EXISTING`, which the filesystem refuses atomically
//! when the name is taken; names are resolved under a held-open directory
//! handle with reparse-point refusal; deletion is by handle
//! (`FileDispositionInfoEx`) on entries each held and identity-verified
//! first (ADR 0013); and owner-only means an inheritance-blocked DACL
//! granting the owner alone, set at creation through
//! `SECURITY_ATTRIBUTES`. Every path handed to Win32 is made absolute and
//! `\\?\`-prefixed first, so paths beyond 260 characters work whatever
//! the `LongPathsEnabled` policy says. Vaults are expected on NTFS (or
//! another ACL-capable filesystem); FAT/exFAT identity is degenerate and
//! DACLs do not exist there.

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
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    SetKernelObjectSecurity, UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, COPY_FILE_COPY_SYMLINK, COPY_FILE_FAIL_IF_EXISTS, CREATE_NEW,
    CopyFileExW, CreateDirectoryW, CreateFileW, DELETE, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE,
    FILE_BASIC_INFO, FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO,
    FILE_WRITE_ATTRIBUTES, FileBasicInfo, FileDispositionInfo, FileDispositionInfoEx, FileIdInfo,
    FileStandardInfo, FlushFileBuffers, GetDriveTypeW, GetFileAttributesW,
    GetFileInformationByHandle, GetFileInformationByHandleEx, GetFullPathNameW, GetVolumePathNameW,
    OPEN_EXISTING, READ_CONTROL, SYNCHRONIZE, SetFileAttributesW, SetFileInformationByHandle,
    SetFileTime,
};
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_REMOTE, GetComputerNameW};
use windows_sys::core::PWSTR;

/// Win32 error codes this crate translates; the classifier is internal so
/// no `ERROR_*` value ever crosses the platform boundary.
mod winerr {
    pub const INVALID_FUNCTION: u32 = 1;
    pub const NOT_SAME_DEVICE: u32 = 17;
    pub const NOT_SUPPORTED: u32 = 50;
    pub const FILE_EXISTS: u32 = 80;
    pub const INVALID_PARAMETER: u32 = 87;
    pub const ALREADY_EXISTS: u32 = 183;
    pub const DIR_NOT_EMPTY: u32 = 145;
    pub const DIRECTORY: u32 = 267;
}

const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
/// `MAXIMUM_ALLOWED` (winnt.h). A handle opened with it makes
/// `SetSecurityInfo` set the object's own DACL without propagating
/// inheritable entries into existing children (documented on
/// `SetSecurityInfo`), which is what every DACL write here wants: each
/// payload entry gets its own record, and a propagation walk is a tree
/// walk nobody verified.
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;

/// The owner-only DACL for a directory: full control to the Owner Rights
/// SID and SYSTEM, inherited by everything created inside, protected so
/// nothing is inherited from above.
const OWNER_ONLY_DIR_SDDL: &str = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)";
/// The owner-only DACL for a file (inheritance flags mean nothing there).
const OWNER_ONLY_FILE_SDDL: &str = "D:P(A;;FA;;;OW)(A;;FA;;;SY)";

/// A held directory: the open handle, plus the path it was opened from.
/// Names are resolved under this path while the handle pins the directory
/// and proves it is not a reparse point. Every destructive step re-proves
/// the identity of what it acts on through its own handle (ADR 0013).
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

const BACKSLASH: u16 = 0x5C;
/// `\\?\`: the Win32 prefix that hands a path to the object manager
/// unparsed, lifting the 260-character limit.
const VERBATIM_PREFIX: [u16; 4] = [BACKSLASH, BACKSLASH, 0x3F, BACKSLASH];
/// `\\.\`: the device namespace (`\\.\CON`, `\\.\PhysicalDrive0`).
const DEVICE_PREFIX: [u16; 4] = [BACKSLASH, BACKSLASH, 0x2E, BACKSLASH];

/// A path as Win32 wants it: NUL-terminated wide string, absolute, and
/// `\\?\`-prefixed (`\\?\UNC\` for a share) — the spelling std uses too.
/// The prefix is what makes paths beyond 260 characters work: the
/// longPathAware manifest alone is not enough, the `LongPathsEnabled`
/// policy must also be on, and a verbatim path needs neither. A verbatim
/// path is not normalised by Win32, so the path is first made absolute
/// with `GetFullPathNameW` (which resolves `.`/`..` and `/` exactly as an
/// unprefixed call would). An embedded NUL is refused: it would silently
/// truncate the path the API sees.
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path is empty",
        ));
    }
    if units.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path contains a NUL character",
        ));
    }
    let mut out = if units.starts_with(&VERBATIM_PREFIX) || units.starts_with(&DEVICE_PREFIX) {
        units
    } else {
        verbatim_of(&full_path(&units)?)
    };
    out.push(0);
    Ok(out)
}

/// `GetFullPathNameW`, sized by asking. `units` carries no NUL.
fn full_path(units: &[u16]) -> io::Result<Vec<u16>> {
    let mut input = units.to_vec();
    input.push(0);
    let mut buf = vec![0u16; 512];
    loop {
        let cap = u32::try_from(buf.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the path is too long"))?;
        // SAFETY: `input` is NUL-terminated and `buf` is writable for
        // `cap` units; both outlive the call. A null file-part pointer is
        // documented as allowed.
        let n =
            unsafe { GetFullPathNameW(input.as_ptr(), cap, buf.as_mut_ptr(), null_mut()) } as usize;
        if n == 0 {
            return Err(last_error());
        }
        if n < buf.len() {
            // Success: `n` excludes the terminating NUL.
            buf.truncate(n);
            return Ok(buf);
        }
        // Too small: `n` is the size needed, NUL included.
        buf.resize(n, 0);
    }
}

/// Prefix an absolute path: `C:\x` → `\\?\C:\x`, `\\s\share\x` →
/// `\\?\UNC\s\share\x`. Anything else (already verbatim, a device path, a
/// shape `GetFullPathNameW` never returns) is left alone.
fn verbatim_of(full: &[u16]) -> Vec<u16> {
    if full.starts_with(&VERBATIM_PREFIX) || full.starts_with(&DEVICE_PREFIX) {
        return full.to_vec();
    }
    if full.len() >= 2 && full[0] == BACKSLASH && full[1] == BACKSLASH {
        let mut out: Vec<u16> = r"\\?\UNC".encode_utf16().collect();
        out.extend_from_slice(&full[1..]);
        return out;
    }
    let is_drive = full.len() >= 3
        && u8::try_from(full[0]).is_ok_and(|c| c.is_ascii_alphabetic())
        && full[1] == u16::from(b':')
        && full[2] == BACKSLASH;
    if is_drive {
        let mut out = VERBATIM_PREFIX.to_vec();
        out.extend_from_slice(full);
        return out;
    }
    full.to_vec()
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
    open_raw_with(path, access, share, disposition, flags, None)
}

/// [`open_raw`] with an optional security descriptor applied at creation
/// (meaningful only for a disposition that creates).
fn open_raw_with(
    path: &Path,
    access: u32,
    share: u32,
    disposition: u32,
    flags: u32,
    sd: Option<&LocalSd>,
) -> io::Result<std::fs::File> {
    let w = wide(path)?;
    let sa = sd.map(LocalSd::attributes);
    let sa_ptr = sa
        .as_ref()
        .map_or(null_mut(), |sa| sa as *const SECURITY_ATTRIBUTES as *mut _);
    // SAFETY: `w` is NUL-terminated and outlives the call; `sa` (and the
    // descriptor it points into, borrowed from `sd`) outlives the call; a
    // null attributes pointer means "default DACL from the parent".
    let handle: HANDLE = unsafe {
        CreateFileW(
            w.as_ptr(),
            access,
            share,
            sa_ptr,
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

/// A self-relative security descriptor built from SDDL, freed with
/// `LocalFree` when dropped — on every path, which is the point.
struct LocalSd(PSECURITY_DESCRIPTOR);

impl LocalSd {
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let text = wide_text(sddl);
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `text` is NUL-terminated and outlives the call; on
        // success `sd` is a LocalAlloc'd descriptor that `Drop` frees.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(LocalSd(sd))
    }

    /// The descriptor's DACL. A missing or NULL DACL is refused: handed to
    /// `SetSecurityInfo`, a NULL DACL grants everyone everything.
    fn dacl(&self) -> io::Result<*mut ACL> {
        let mut present: windows_sys::core::BOOL = 0;
        let mut dacl: *mut ACL = null_mut();
        let mut defaulted: windows_sys::core::BOOL = 0;
        // SAFETY: `self.0` is a valid descriptor for the borrow; the DACL
        // pointer points into it and is only used while `self` lives.
        let ok =
            unsafe { GetSecurityDescriptorDacl(self.0, &mut present, &mut dacl, &mut defaulted) };
        if ok == 0 {
            return Err(last_error());
        }
        if present == 0 || dacl.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the security descriptor has no DACL (a NULL DACL would grant everyone access)",
            ));
        }
        Ok(dacl)
    }

    /// `SECURITY_ATTRIBUTES` pointing at this descriptor; valid only while
    /// `self` lives.
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        }
    }
}

impl Drop for LocalSd {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorTo…W and
        // freed exactly once, here.
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// Read a NUL-terminated wide string the API allocated, and free it.
///
/// # Safety
/// `text` must be a non-null, NUL-terminated LocalAlloc'd wide string that
/// nothing else frees.
unsafe fn take_local_wide(text: PWSTR) -> String {
    // SAFETY: guaranteed by the caller.
    unsafe {
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text as *mut std::ffi::c_void);
        out
    }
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
    let w = wide(path)?;
    // SAFETY: `w` is NUL-terminated and outlives the call.
    let attrs = unsafe { GetFileAttributesW(w.as_ptr()) };
    if attrs == u32::MAX {
        return Err(last_error());
    }
    Ok(attrs)
}

/// `GetFileInformationByHandleEx` into a plain-old-data struct `T`.
fn info_ex<T: Default>(
    file: &std::fs::File,
    class: windows_sys::Win32::Storage::FileSystem::FILE_INFO_BY_HANDLE_CLASS,
) -> io::Result<T> {
    let mut out = T::default();
    // SAFETY: `out` is a valid, writable buffer of exactly
    // `size_of::<T>()` bytes for the call; the handle is held by `file`.
    // Callers pair each class with its documented struct.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as HANDLE,
            class,
            &mut out as *mut T as *mut std::ffi::c_void,
            std::mem::size_of::<T>() as u32,
        )
    };
    check_bool(ok)?;
    Ok(out)
}

/// Identity through a held file: the 64-bit volume serial and 128-bit
/// file id of `FILE_ID_INFO` (ReFS ids do not fit the 64-bit index), or,
/// where the filesystem does not answer that class, the volume serial and
/// 64-bit index of `BY_HANDLE_FILE_INFORMATION`. One volume always answers
/// the same way, so identities compared with each other share a spelling.
/// On FAT the index may be zero for every file, which is why ADR 0009
/// requires an ACL-capable volume for a vault.
fn file_id(file: &std::fs::File) -> io::Result<FileId> {
    if let Ok(info) = info_ex::<FILE_ID_INFO>(file, FileIdInfo) {
        let id = info.FileId.Identifier;
        let mut low = [0u8; 8];
        let mut high = [0u8; 8];
        low.copy_from_slice(&id[..8]);
        high.copy_from_slice(&id[8..]);
        return Ok(FileId::from_words([
            info.VolumeSerialNumber,
            u64::from_le_bytes(low),
            u64::from_le_bytes(high),
        ]));
    }
    let info = info_of(file)?;
    Ok(FileId::from_words([
        u64::from(info.dwVolumeSerialNumber),
        u64::from(info.nFileIndexLow),
        u64::from(info.nFileIndexHigh),
    ]))
}

/// Identity through a held handle (see [`file_id`]).
pub fn identity_of_handle(handle: &Handle) -> io::Result<FileId> {
    file_id(&handle.0)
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
/// reparse point; the name is resolved under its path afterwards, and
/// every destructive step re-proves the identity of what it acts on
/// through its own handle (ADR 0013).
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

/// Move `src` to `dst` refusing to replace anything at `dst`.
pub fn rename_noreplace(src: &Path, dst: &Path) -> io::Result<(RenameOutcome, NoReplaceMethod)> {
    let (src_parent, src_name) = open_parent(src)?;
    let (dst_parent, dst_name) = open_parent(dst)?;
    rename_noreplace_at(&src_parent, &src_name, &dst_parent, &dst_name)
}

/// [`rename_noreplace`] with held parents.
///
/// The source is opened with DELETE access and WITHOUT `FILE_SHARE_DELETE`,
/// so while this lane holds it no other lane can open it to rename it, and
/// a lane that already holds it makes this open fail. The rename then goes
/// through that handle (`FileRenameInfo`, `ReplaceIfExists = FALSE`): the
/// filesystem checks that the destination name is free and renames under
/// its own directory lock, so an occupied name is refused atomically
/// ([`NoReplaceMethod::FilesystemNoReplace`]).
///
/// Holding the source is not optional. `MoveFileEx` opens its source
/// sharing delete: two lanes can each open the same item, the first
/// renames it into place, and the second then "renames" the same object
/// onto the name it already has — which Windows reports as success, so
/// both lanes win (measured on windows-latest, the racing-lanes test).
pub fn rename_noreplace_at(
    src_parent: &DirHandle,
    src_name: &OsStr,
    dst_parent: &DirHandle,
    dst_name: &OsStr,
) -> io::Result<(RenameOutcome, NoReplaceMethod)> {
    let src = open_raw(
        &src_parent.path.join(src_name),
        DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )?;
    let outcome = rename_by_handle(&src, &dst_parent.path.join(dst_name))?;
    Ok((outcome, NoReplaceMethod::FilesystemNoReplace))
}

/// Rename the object `file` holds (opened with DELETE) to `dst`, never
/// replacing anything there.
fn rename_by_handle(file: &std::fs::File, dst: &Path) -> io::Result<RenameOutcome> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_RENAME_INFO, FileRenameInfo};
    let mut name = wide(dst)?;
    name.pop(); // FileNameLength counts the name without its NUL.
    let name_bytes = name.len() * std::mem::size_of::<u16>();
    let offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    // The struct is variable-length: header, then the name and a NUL.
    let size = offset + name_bytes + std::mem::size_of::<u16>();
    let size_u32 = u32::try_from(size)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the path is too long"))?;
    let name_len = u32::try_from(name_bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the path is too long"))?;
    // u64 storage gives the 8-byte alignment the HANDLE field needs.
    let mut buf = vec![0u64; size.div_ceil(std::mem::size_of::<u64>())];
    let info = buf.as_mut_ptr() as *mut FILE_RENAME_INFO;
    // SAFETY: `buf` is zeroed, suitably aligned and at least `size` bytes,
    // which covers the header and `name.len() + 1` UTF-16 units starting
    // at `FileName`; it outlives the call. RootDirectory stays null, so
    // FileName is a full (verbatim) path, as std's own rename passes it.
    let ok = unsafe {
        (*info).Anonymous.ReplaceIfExists = 0;
        (*info).FileNameLength = name_len;
        let dst_units = std::ptr::addr_of_mut!((*info).FileName) as *mut u16;
        std::ptr::copy_nonoverlapping(name.as_ptr(), dst_units, name.len());
        SetFileInformationByHandle(
            file.as_raw_handle() as HANDLE,
            FileRenameInfo,
            info as *const std::ffi::c_void,
            size_u32,
        )
    };
    if ok != 0 {
        return Ok(RenameOutcome::Renamed);
    }
    // SAFETY: read immediately after the failing call.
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

/// Plain rename under held parents, for state changes where the caller
/// has already checked the destination is free. It goes through the same
/// exclusively held source handle as [`rename_noreplace_at`] (a racing
/// lane cannot rename the same object onto itself and report success),
/// never replaces, and never copies across volumes.
pub fn rename_at(
    src_parent: &DirHandle,
    src_name: &OsStr,
    dst_parent: &DirHandle,
    dst_name: &OsStr,
) -> io::Result<()> {
    let dst = dst_parent.path.join(dst_name);
    match rename_noreplace_at(src_parent, src_name, dst_parent, dst_name)?.0 {
        RenameOutcome::Renamed => Ok(()),
        RenameOutcome::Occupied => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", dst.display()),
        )),
        RenameOutcome::CrossDevice => Err(io::Error::new(
            io::ErrorKind::CrossesDevices,
            format!("{} is on another volume", dst.display()),
        )),
    }
}

/// Remove `name` inside `parent` — a file, a link, or a whole tree —
/// never following a reparse point out of the tree. The tree is stamped
/// and then removed through [`remove_verified_at`], so every entry is held
/// and identity-checked before anything is deleted, and deleted by handle.
pub fn remove_at(parent: &DirHandle, name: &OsStr) -> io::Result<()> {
    let stamps = stamp_tree_at(parent, name)?;
    remove_verified_at(parent, name, &stamps)
}

// ---- Bounded removal, by handle (review W3, W7) ---------------------------
//
// The tree is stamped through no-follow handles. Removal then holds EVERY
// entry open with DELETE access before it deletes anything — directories
// without FILE_SHARE_DELETE, so none of them can be renamed or swapped
// while the names below them are resolved — and checks each held entry's
// identity and stamp through its own handle. Only then are the entries
// deleted, deepest first, each through the very handle that was checked
// (`FileDispositionInfoEx`). A name redirected through a junction opens a
// different object, fails its identity check, and nothing is removed; an
// entry another process holds without FILE_SHARE_DELETE fails its open,
// and nothing is removed (W7).

/// FILETIME ticks (100 ns since 1601-01-01) between 1601 and the Unix
/// epoch: 369 years, 89 of them leap years.
const EPOCH_DIFF_100NS: i128 = 116_444_736_000_000_000;
const NANOS_PER_TICK: i128 = 100;

/// A FILETIME tick count as nanoseconds since the Unix epoch.
fn ticks_to_unix_ns(ticks: i64) -> i128 {
    (i128::from(ticks) - EPOCH_DIFF_100NS) * NANOS_PER_TICK
}

fn stamp_of_file(file: &std::fs::File, rel: Vec<OsString>) -> io::Result<EntryStamp> {
    let basic: FILE_BASIC_INFO = info_ex(file, FileBasicInfo)?;
    let standard: FILE_STANDARD_INFO = info_ex(file, FileStandardInfo)?;
    // A reparse point is stamped as a leaf whatever it points at: it is
    // removed as itself and never descended into.
    let is_dir = basic.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0
        && basic.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0;
    Ok(EntryStamp {
        rel,
        is_dir,
        id: file_id(file)?,
        size: if is_dir {
            0
        } else {
            u64::try_from(standard.EndOfFile).unwrap_or(0)
        },
        mtime_ns: ticks_to_unix_ns(basic.LastWriteTime),
        ctime_ns: ticks_to_unix_ns(basic.ChangeTime),
    })
}

fn stamp_of_path(path: &Path, rel: Vec<OsString>) -> io::Result<EntryStamp> {
    let handle = open_handle_no_follow(path)?;
    stamp_of_file(&handle.0, rel)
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

/// Hold one stamped entry for deletion: DELETE access, no-follow, and a
/// share mode that excludes FILE_SHARE_DELETE (directories also admit
/// writers, so the directory can still gain an entry — which the delete
/// then refuses, as `rmdir` does on Unix).
fn open_for_delete(path: &Path, is_dir: bool) -> io::Result<std::fs::File> {
    let (access, share) = if is_dir {
        (
            DELETE | FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
        )
    } else {
        (DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE, FILE_SHARE_READ)
    };
    open_raw(
        path,
        access,
        share,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )
}

/// Mark a held entry for deletion through its handle. POSIX semantics
/// unlink the name when the handle closes, even if another handle (one
/// that shared delete) is still open; IGNORE_READONLY deletes a readonly
/// entry without first changing its attributes. Filesystems and Windows
/// builds without `FileDispositionInfoEx` get the classic
/// `FileDispositionInfo`, which refuses a readonly entry, so its readonly
/// bit is cleared through a second handle (identity-checked) and put back
/// if the deletion still fails — a failed deletion must not change what
/// it failed to delete.
fn delete_by_handle(file: &std::fs::File, path: &Path) -> io::Result<()> {
    let ex = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    // SAFETY: `ex` outlives the call and is sized for the class.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as HANDLE,
            FileDispositionInfoEx,
            &ex as *const FILE_DISPOSITION_INFO_EX as *const std::ffi::c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    // SAFETY: read immediately after the failing call.
    let err = unsafe { GetLastError() };
    if err != winerr::INVALID_PARAMETER
        && err != winerr::NOT_SUPPORTED
        && err != winerr::INVALID_FUNCTION
    {
        return Err(io::Error::from_raw_os_error(err as i32));
    }

    let basic: FILE_BASIC_INFO = info_ex(file, FileBasicInfo)?;
    let readonly = basic.FileAttributes & FILE_ATTRIBUTE_READONLY != 0;
    let attrs_handle = if readonly {
        let h = open_raw(
            path,
            FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES,
            FILE_SHARE_ALL,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
        )?;
        if file_id(&h)? != file_id(file)? {
            return Err(io::Error::other(
                "the entry was replaced while it was being deleted",
            ));
        }
        set_attributes_by_handle(&h, basic.FileAttributes & !FILE_ATTRIBUTE_READONLY)?;
        Some(h)
    } else {
        None
    };
    let classic = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // SAFETY: `classic` outlives the call and is sized for the class.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as HANDLE,
            FileDispositionInfo,
            &classic as *const FILE_DISPOSITION_INFO as *const std::ffi::c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    let err = last_error();
    if let Some(h) = attrs_handle
        && let Err(restore) = set_attributes_by_handle(&h, basic.FileAttributes)
    {
        return Err(io::Error::other(format!(
            "{err}; and its readonly attribute could not be put back: {restore}"
        )));
    }
    Err(err)
}

fn set_attributes_by_handle(file: &std::fs::File, attributes: u32) -> io::Result<()> {
    let mut basic: FILE_BASIC_INFO = info_ex(file, FileBasicInfo)?;
    basic.FileAttributes = attributes;
    // SAFETY: `basic` outlives the call and is sized for the class.
    check_bool(unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as HANDLE,
            FileBasicInfo,
            &basic as *const FILE_BASIC_INFO as *const std::ffi::c_void,
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    })
}

/// Remove exactly the entries `stamps` describe. See the Unix twin for the
/// contract and the module note above for how Windows keeps it: the tree
/// must still be exactly the stamped one; then every entry is held and
/// checked through its own handle before the first deletion; then each is
/// deleted, deepest first, through that handle.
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

    let mut held: Vec<Option<std::fs::File>> = Vec::with_capacity(stamps.len());
    for stamp in stamps {
        let path = join_rel(&root, &stamp.rel);
        let file = open_for_delete(&path, stamp.is_dir).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "{} cannot be opened for deletion ({e}), so nothing was removed",
                    stamp.display_rel()
                ),
            )
        })?;
        let got = stamp_of_file(&file, stamp.rel.clone())?;
        if !stamp.still_matches(&got) {
            return Err(io::Error::other(format!(
                "{} changed after it was verified, so nothing was removed",
                stamp.display_rel()
            )));
        }
        held.push(Some(file));
    }

    for (stamp, slot) in stamps.iter().zip(held.iter_mut()).rev() {
        let Some(file) = slot.take() else {
            continue;
        };
        let path = join_rel(&root, &stamp.rel);
        delete_by_handle(&file, &path).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("{} could not be removed: {e}", stamp.display_rel()),
            )
        })?;
        // Closing the handle is what unlinks the name (POSIX semantics)
        // or lets the classic delete-on-close happen, so the parent is
        // empty by the time its own turn comes.
        drop(file);
    }
    Ok(())
}

/// Flush a directory where the copy path depends on it (U4). The handle is
/// opened GENERIC_WRITE, which `FlushFileBuffers` requires (review W10).
/// A filesystem that cannot flush a directory at all answers
/// ERROR_INVALID_FUNCTION; on NTFS a directory entry is journaled metadata
/// that the log makes durable, so that answer is accepted. Every other
/// failure — the directory cannot be opened, the flush itself failed — is
/// returned.
pub fn sync_dir_required(path: &Path) -> io::Result<()> {
    match sync_dir(path) {
        Err(e) if e.raw_os_error() == Some(winerr::INVALID_FUNCTION as i32) => Ok(()),
        other => other,
    }
}

/// Hook 1: called on every payload entry right after it lands in the vault
/// (both the rename and the copy path). A rename keeps the entry's DACL,
/// stale inherited entries from its old folder included (review W1), and
/// every user may traverse to a path they cannot list, so the vault
/// folder's owner-only DACL alone protects nothing. The entry gets the
/// owner-only DACL explicitly and protected — the inherited entries are
/// gone — through a no-follow handle (a link is secured as itself) opened
/// MAXIMUM_ALLOWED, so the write is exactly this entry's and propagates
/// nowhere.
pub fn secure_payload(path: &Path) -> io::Result<()> {
    let file = open_for_dacl(path)?;
    let is_dir = stamp_of_file(&file, Vec::new())?.is_dir;
    let sd = LocalSd::from_sddl(if is_dir {
        OWNER_ONLY_DIR_SDDL
    } else {
        OWNER_ONLY_FILE_SDDL
    })?;
    set_dacl_by_handle(&file, sd.dacl()?, true)
}

/// Hook 2a: the entry's DACL as SDDL (with its protected/auto-inherited
/// flags), read through a no-follow handle before the move, for the
/// manifest. The owner is not recorded: a same-volume move keeps it, and
/// setting another owner needs a privilege restore must not depend on.
pub fn capture_security(path: &Path) -> io::Result<Option<String>> {
    let file = open_raw(
        path,
        READ_CONTROL | FILE_READ_ATTRIBUTES,
        FILE_SHARE_ALL,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )?;
    dacl_sddl_of(&file).map(Some)
}

/// The DACL (with its control flags) of the object `file` holds, as SDDL.
fn dacl_sddl_of(file: &std::fs::File) -> io::Result<String> {
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: out-pointers are valid; `sd` is LocalFree'd below.
    let rc = unsafe {
        GetSecurityInfo(
            file.as_raw_handle() as HANDLE,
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
    // SAFETY: `sd` is valid for the call; `text` is taken below.
    let ok = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            null_mut(),
        )
    };
    let err = (ok == 0).then(last_error);
    // SAFETY: `sd` came from GetSecurityInfo and is freed exactly once.
    unsafe {
        LocalFree(sd);
    }
    if let Some(err) = err {
        return Err(err);
    }
    // SAFETY: the conversion succeeded, so `text` is a LocalAlloc'd
    // NUL-terminated string owned by us.
    Ok(unsafe { take_local_wide(text) })
}

/// Mark an unprotected DACL as auto-inherited (`AI`, the control flag a
/// file created in its folder carries). `SetSecurityInfo` merges the
/// parent's inheritable entries but takes an ACL, not control bits
/// (measured on windows-latest: the merged DACL came back without `AI`),
/// so the merged DACL is written back with the flag through
/// `SetKernelObjectSecurity`, which writes exactly the descriptor given
/// and walks nothing. The flag is what lets a later change to the folder's
/// DACL flow down to this entry as it does to its siblings.
fn mark_auto_inherited(file: &std::fs::File) -> io::Result<()> {
    let current = dacl_sddl_of(file)?;
    let body = current
        .strip_prefix("D:")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the entry has no DACL"))?;
    let (flags, aces) = match body.find('(') {
        Some(i) => body.split_at(i),
        None => (body, ""),
    };
    if flags.contains('P') || flags.contains("AI") {
        return Ok(());
    }
    let sd = LocalSd::from_sddl(&format!("D:AI{aces}"))?;
    // SAFETY: `sd` is a valid descriptor that outlives the call; the
    // handle (MAXIMUM_ALLOWED, so WRITE_DAC for the owner) is held.
    check_bool(unsafe {
        SetKernelObjectSecurity(
            file.as_raw_handle() as HANDLE,
            DACL_SECURITY_INFORMATION,
            sd.0,
        )
    })
}

/// Hook 2b: put a [`capture_security`] record back on a restored entry.
///
/// A protected DACL is re-applied whole. An unprotected one keeps only its
/// explicit entries, and the system merges in what the destination's
/// parent passes down — the access the entry had where it lived, recomputed
/// for where it now lives. The write is through a no-follow MAXIMUM_ALLOWED
/// handle, so it never propagates into a restored directory's children
/// (each has its own record).
///
/// If the record cannot be applied — an unparseable record, a principal
/// the system rejects, no right to write the DACL — the entry is reset to
/// inherit from its destination instead (it must not keep the vault's
/// owner-only DACL by accident), and the error is returned so restore
/// warns loudly.
pub fn restore_security(path: &Path, record: &str) -> io::Result<()> {
    let applied = (|| {
        let (sddl, protected) = dacl_for_restore(record)?;
        let sd = LocalSd::from_sddl(&sddl)?;
        let file = open_for_dacl(path)?;
        set_dacl_by_handle(&file, sd.dacl()?, protected)?;
        Ok::<_, io::Error>((file, protected))
    })();
    match applied {
        Ok((_, true)) => Ok(()),
        // The access is already right; only the flag is missing, so this
        // is reported, never "fixed" by the reset below.
        Ok((file, false)) => mark_auto_inherited(&file).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("its access was restored, but it could not be marked auto-inherited: {e}"),
            )
        }),
        Err(e) => Err(reset_to_inherit(path, e)),
    }
}

/// The fallback of [`restore_security`]: an empty, unprotected explicit
/// DACL, so the entry inherits exactly what its destination passes down.
/// Returns the error to report, naming what the entry was left with.
fn reset_to_inherit(path: &Path, cause: io::Error) -> io::Error {
    let reset = (|| {
        let sd = LocalSd::from_sddl("D:")?;
        let file = open_for_dacl(path)?;
        set_dacl_by_handle(&file, sd.dacl()?, false)?;
        mark_auto_inherited(&file)
    })();
    match reset {
        Ok(()) => io::Error::new(
            cause.kind(),
            format!("{cause}; it inherits its destination's access instead"),
        ),
        Err(reset) => io::Error::new(
            cause.kind(),
            format!(
                "{cause}; resetting it to inherit its destination's access failed too ({reset}), so it may still be owner-only"
            ),
        ),
    }
}

/// What [`restore_security`] applies for a record: the DACL as SDDL and
/// whether it is protected. Pure, so it is tested directly.
///
/// The record must be a DACL alone (`D:` …). Inherited entries (`ID` in
/// the flags) of an unprotected DACL are dropped — the destination supplies
/// its own. `NO_ACCESS_CONTROL` (a NULL DACL: everyone, everything) is
/// refused, never applied.
fn dacl_for_restore(record: &str) -> io::Result<(String, bool)> {
    let invalid = |why: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the recorded security descriptor {why}"),
        )
    };
    let body = record
        .trim()
        .strip_prefix("D:")
        .ok_or_else(|| invalid("is not a DACL"))?;
    let (flags, aces) = match body.find('(') {
        Some(i) => body.split_at(i),
        None => (body, ""),
    };
    if flags.contains("NO_ACCESS_CONTROL") {
        return Err(invalid("is a NULL DACL, which would grant everyone access"));
    }
    if flags.chars().any(|c| !matches!(c, 'P' | 'A' | 'I' | 'R')) {
        return Err(invalid(
            "carries DACL flags this qshelf does not understand",
        ));
    }
    let protected = flags.contains('P');
    let mut kept = String::new();
    for ace in split_aces(aces).ok_or_else(|| invalid("has a malformed entry"))? {
        let ace_flags = ace.split(';').nth(1).unwrap_or("");
        let inherited = ace_flags.as_bytes().chunks(2).any(|pair| pair == b"ID");
        if inherited && !protected {
            continue;
        }
        kept.push('(');
        kept.push_str(ace);
        kept.push(')');
    }
    let prefix = if protected { "D:P" } else { "D:AI" };
    Ok((format!("{prefix}{kept}"), protected))
}

/// The entries of an SDDL ACL body (`(…)(…)`), each without its outer
/// parentheses. Conditional entries (`XA`, `ZA`, …) carry a parenthesised
/// expression of their own, so the split tracks depth rather than cutting
/// at the first `)`. `None` when the body is not a sequence of balanced
/// parenthesised entries.
fn split_aces(body: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, c) in body.char_indices() {
        match c {
            '(' => {
                if depth == 0 {
                    start = i + 1;
                }
                depth += 1;
            }
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    out.push(&body[start..i]);
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    (depth == 0).then_some(out)
}

/// A no-follow handle fit for reading and writing an entry's DACL.
fn open_for_dacl(path: &Path) -> io::Result<std::fs::File> {
    open_raw(
        path,
        MAXIMUM_ALLOWED,
        FILE_SHARE_ALL,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )
}

/// Set `file`'s DACL, protected (nothing inherited from above) or not (the
/// parent's inheritable entries merged in after the explicit ones).
fn set_dacl_by_handle(file: &std::fs::File, dacl: *mut ACL, protected: bool) -> io::Result<()> {
    let info = DACL_SECURITY_INFORMATION
        | if protected {
            PROTECTED_DACL_SECURITY_INFORMATION
        } else {
            UNPROTECTED_DACL_SECURITY_INFORMATION
        };
    // SAFETY: `dacl` points into a descriptor the caller keeps alive for
    // the call; SetSecurityInfo copies what it needs. The handle is held.
    let rc = unsafe {
        SetSecurityInfo(
            file.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            info,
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
}

/// Hook 3: copy one file for the cross-volume path (review W6).
/// `CopyFileExW` carries what a byte copy loses: alternate data streams
/// (`Zone.Identifier` included), the hidden/system/readonly attributes and
/// the timestamps. `COPY_FILE_FAIL_IF_EXISTS` makes it refuse an occupied
/// destination rather than overwrite it; `COPY_FILE_COPY_SYMLINK` makes a
/// source swapped for a link copy the link, which the verification that
/// follows then refuses, rather than whatever it points at. The new file
/// gets its DACL from the owner-only staging folder, not from the source
/// (`CopyFileEx` does not copy security). The verification after the copy
/// hashes the main stream, which is the payload.
pub fn copy_file(src: &Path, dst: &Path) -> io::Result<()> {
    let (s, d) = (wide(src)?, wide(dst)?);
    // SAFETY: both strings are NUL-terminated and outlive the call; no
    // progress routine, no data, no cancel flag.
    check_bool(unsafe {
        CopyFileExW(
            s.as_ptr(),
            d.as_ptr(),
            None,
            std::ptr::null(),
            null_mut(),
            COPY_FILE_FAIL_IF_EXISTS | COPY_FILE_COPY_SYMLINK,
        )
    })?;
    flush_file(dst)
}

/// Flush a just-copied file's bytes to stable storage. `FlushFileBuffers`
/// needs a GENERIC_WRITE handle, which a readonly file refuses, so a copied
/// readonly bit is lifted for the flush and put back after it.
fn flush_file(path: &Path) -> io::Result<()> {
    let attrs = attributes_of(path)?;
    let readonly = attrs & FILE_ATTRIBUTE_READONLY != 0;
    let w = wide(path)?;
    if readonly {
        // SAFETY: `w` outlives the call.
        check_bool(unsafe { SetFileAttributesW(w.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY) })?;
    }
    let flushed = open_raw(
        path,
        GENERIC_WRITE,
        FILE_SHARE_READ,
        OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT,
    )
    .and_then(|f| f.sync_all());
    if readonly {
        // SAFETY: `w` outlives the call.
        let put_back = check_bool(unsafe { SetFileAttributesW(w.as_ptr(), attrs) });
        flushed?;
        return put_back;
    }
    flushed
}

/// Extended attribute names. Windows has none qshelf reads; alternate data
/// streams travel with the file through [`copy_file`].
pub fn xattr_names(_path: &Path) -> io::Result<Vec<String>> {
    Ok(Vec::new())
}

/// What a copy would not carry, read through a no-follow handle: extra
/// hard links (a copy is a separate file) and sparseness (a copy may be
/// dense). The DACL is recorded separately ([`capture_security`]), and
/// alternate data streams are copied, so neither is named here.
pub fn extras_of(path: &Path) -> io::Result<EntryExtras> {
    let handle = open_handle_no_follow(path)?;
    let info = info_of(&handle.0)?;
    Ok(EntryExtras {
        xattrs: Vec::new(),
        acl: false,
        hard_links: (info.nNumberOfLinks > 1).then_some(u64::from(info.nNumberOfLinks)),
        sparse: info.dwFileAttributes & FILE_ATTRIBUTE_SPARSE_FILE != 0,
    })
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
    let w = wide(path)?;
    // OI+CI: the grant inherits to children, as a 0700 directory's
    // contents are owner-only in effect. Without inheritance a child
    // (a claim placeholder, a payload file) would carry an empty DACL
    // and even its owner would be denied — measured as ERROR_ACCESS_DENIED
    // in the racing-lanes test on windows-latest.
    let sd = LocalSd::from_sddl(OWNER_ONLY_DIR_SDDL)?;
    let dacl = sd.dacl()?;
    // SAFETY: `w` and `sd` (which owns `dacl`) outlive the call;
    // SetNamedSecurityInfoW copies what it needs.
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
}

fn wide_text(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// This object's owner as an SID string (`S-1-5-21-...`), for comparing
/// against ACE principals in [`sddl_allows_owner_only`]: a DACL written
/// with the owner's own SID (by us in older builds, or by other tools)
/// renders that SID literally, not as `OW`.
fn owner_sid_string(path: &Path) -> io::Result<String> {
    let w = wide(path)?;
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
    let w = wide(path)?;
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
    // inherit;principal[;condition]. Every allow type grants access:
    // `A`, the object allow `OA` (governing a directory's children), and
    // the callback/conditional allows `XA` and `ZA` — a condition only
    // narrows WHEN the grant applies, so a conditional grant to someone
    // else is still a grant to someone else. Deny ACEs narrow access,
    // EXCEPT a deny aimed at the owner, which would leave the owner locked
    // out of their own vault: that is not owner-only either.
    let body = match sddl.find('(') {
        Some(i) => &sddl[i..],
        None => "",
    };
    let Some(aces) = split_aces(body) else {
        // An ACL this check cannot read is not provably owner-only.
        return false;
    };
    let mut saw_allow = false;
    for ace in aces {
        let mut fields = ace.split(';');
        let typ = fields.next().unwrap_or("");
        let principal = fields.nth(4).unwrap_or("");
        match typ {
            "A" | "OA" | "XA" | "ZA" => {
                saw_allow = true;
                if principal != "OW" && principal != "SY" && principal != owner {
                    return false;
                }
            }
            "D" | "OD" | "XD" if principal == "OW" || principal == owner => return false,
            _ => {}
        }
    }
    saw_allow
}

/// Create a directory. When `bits` grants others nothing (the only case
/// qshelf asks for) the directory is created with the owner-only DACL in
/// its `SECURITY_ATTRIBUTES`, so it never exists, even briefly, with the
/// parent's DACL (review W8); otherwise it is created with the inherited
/// DACL. With `recursive`, missing ancestors are created with the
/// inherited DACL and an already existing directory is tightened.
pub fn create_dir_mode(path: &Path, bits: u32, recursive: bool) -> io::Result<()> {
    if bits & 0o077 != 0 {
        return if recursive {
            std::fs::create_dir_all(path)
        } else {
            std::fs::create_dir(path)
        };
    }
    if recursive
        && let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let sd = LocalSd::from_sddl(OWNER_ONLY_DIR_SDDL)?;
    let sa = sd.attributes();
    let w = wide(path)?;
    // SAFETY: `w` and `sa` (and `sd`, which it points into) outlive the
    // call.
    let ok = unsafe { CreateDirectoryW(w.as_ptr(), &sa) };
    if ok != 0 {
        return Ok(());
    }
    let err = last_error();
    if recursive
        && err.kind() == io::ErrorKind::AlreadyExists
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
    {
        return set_owner_only_dacl(path);
    }
    Err(err)
}

/// Create a new owner-only file at `path`. `CREATE_NEW` refuses anything
/// already at the name, including a dangling reparse point, and the
/// owner-only DACL is in the creation's `SECURITY_ATTRIBUTES`, so the file
/// is never readable by anyone else, not for an instant (review W8).
pub fn create_file_excl_owner_only(path: &Path) -> io::Result<std::fs::File> {
    let sd = LocalSd::from_sddl(OWNER_ONLY_FILE_SDDL)?;
    open_raw_with(
        path,
        GENERIC_READ | GENERIC_WRITE,
        0,
        CREATE_NEW,
        FILE_FLAG_OPEN_REPARSE_POINT,
        Some(&sd),
    )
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
    let w = wide(path)?;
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

/// A `SystemTime` as a FILETIME: 100 ns ticks since 1601-01-01 (review
/// W4: the offset is in ticks, and nanoseconds are divided down to ticks).
/// Times before 1601 clamp to 1601; Windows cannot name them.
fn filetime(t: std::time::SystemTime) -> windows_sys::Win32::Foundation::FILETIME {
    let ns_since_unix: i128 = match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i128::try_from(d.as_nanos()).unwrap_or(i128::MAX),
        Err(e) => -i128::try_from(e.duration().as_nanos()).unwrap_or(i128::MAX),
    };
    let ticks = (ns_since_unix / NANOS_PER_TICK)
        .saturating_add(EPOCH_DIFF_100NS)
        .clamp(0, i128::from(u64::MAX));
    let ticks = u64::try_from(ticks).unwrap_or(u64::MAX);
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
        FILE_WRITE_ATTRIBUTES,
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

/// Flush a directory's entries to stable storage. `FlushFileBuffers`
/// needs a GENERIC_WRITE handle (a read handle makes it fail every time,
/// review W10); `FILE_FLAG_BACKUP_SEMANTICS` is what opens a directory.
pub fn sync_dir(path: &Path) -> io::Result<()> {
    let file = open_raw(
        path,
        GENERIC_WRITE,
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
    let letter = if drive(&s) {
        &s[..2]
    } else {
        match s.strip_prefix("\\\\?\\") {
            Some(rest) if drive(rest) => &rest[..2],
            _ => return false,
        }
    };
    // A drive letter mapped to a share is a network vault all the same
    // (review W10): refused exactly like the UNC spelling of that share.
    !is_remote_drive(letter)
}

/// Whether a drive (`C:`) is a mapped network drive.
fn is_remote_drive(letter: &str) -> bool {
    let root = wide_text(&format!("{letter}\\"));
    // SAFETY: `root` is NUL-terminated and outlives the call.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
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

/// The filesystem type holding `path` (`NTFS`, `FAT32`, ...). The deepest
/// existing ancestor of `path` is on the volume the path would be created
/// on — including a FAT volume mounted in a folder of an NTFS drive — so
/// its volume mount point is found with `GetVolumePathNameW` and asked with
/// `GetVolumeInformationW`, which answers only for a volume root (review
/// W2: asked on a plain directory it failed, and the FAT law never ran).
/// `None` when no ancestor can be asked.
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
    let w = wide(existing).ok()?;
    // A mount point is never longer than the path it was found from.
    let mut root = vec![0u16; w.len() + 1];
    let root_len = u32::try_from(root.len()).ok()?;
    // SAFETY: `w` is NUL-terminated; `root` is writable for `root_len`
    // units; both outlive the call.
    if unsafe { GetVolumePathNameW(w.as_ptr(), root.as_mut_ptr(), root_len) } == 0 {
        return None;
    }
    let mut name_buf = vec![0u16; 64];
    // SAFETY: `root` is NUL-terminated (the API wrote it) and `name_buf`
    // is writable for its length; null out-params are documented.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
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
            .join("target")
            .join("win-tests")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A directory junction at `link` pointing at `target`, through
    /// `mklink /J` (a cmd builtin; junctions need no privilege). Paths are
    /// passed with backslashes only: `mklink` reads a `/` as a switch. On
    /// failure cmd's own output is in the panic message.
    fn make_junction(link: &Path, target: &Path) {
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "mklink /J {} {} failed ({}):\nstdout: {}\nstderr: {}",
            link.display(),
            target.display(),
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// What a DACL means for access: whether it is protected, and its
    /// entries in order. The auto-inherited control flag (`AI`) is
    /// asserted separately where it matters; it decides how a later
    /// change to the folder flows down, not who may open the file.
    fn dacl_meaning(sddl: &str) -> (bool, Vec<String>) {
        let body = sddl.strip_prefix("D:").unwrap();
        let i = body.find('(').unwrap_or(body.len());
        let aces = split_aces(&body[i..]).unwrap();
        (
            body[..i].contains('P'),
            aces.into_iter().map(str::to_string).collect(),
        )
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
    fn conditional_allow_entries_count_as_grants() {
        // W10: a callback/conditional allow to someone else is a grant to
        // someone else; red before the fix (XA/ZA were ignored).
        let owner = "S-1-5-21-1-2-3-1001";
        assert!(!sddl_allows_owner_only(
            "D:P(A;;FA;;;OW)(XA;;FA;;;WD;(Member_of {SID(BA)}))",
            owner
        ));
        assert!(!sddl_allows_owner_only(
            "D:P(A;;FA;;;OW)(ZA;;FA;;;AU;(@User.x == 1))",
            owner
        ));
        assert!(sddl_allows_owner_only(
            "D:P(A;;FA;;;OW)(XA;;FA;;;OW;(@User.x == 1))",
            owner
        ));
        assert!(!sddl_allows_owner_only(
            "D:P(A;;FA;;;OW)(XD;;FA;;;OW;(x))",
            owner
        ));
        // An unreadable ACL is not provably owner-only.
        assert!(!sddl_allows_owner_only("D:P(A;;FA;;;OW", owner));
    }

    #[test]
    fn ace_bodies_split_at_depth_zero_only() {
        assert_eq!(
            split_aces("(A;;FA;;;OW)(XA;;FA;;;WD;(a == (b)))").unwrap(),
            vec!["A;;FA;;;OW", "XA;;FA;;;WD;(a == (b))"]
        );
        assert_eq!(split_aces("").unwrap(), Vec::<&str>::new());
        assert!(split_aces("(A;;FA;;;OW").is_none());
        assert!(split_aces("A;;FA").is_none());
        assert!(split_aces("(A))").is_none());
    }

    #[test]
    fn a_restore_record_keeps_explicit_entries_and_drops_inherited_ones() {
        let (sddl, protected) =
            dacl_for_restore("D:AI(A;;FA;;;S-1-5-21-9)(A;OICIID;0x1200a9;;;BU)(A;ID;FA;;;SY)")
                .unwrap();
        assert!(!protected);
        assert_eq!(sddl, "D:AI(A;;FA;;;S-1-5-21-9)");

        let (sddl, protected) = dacl_for_restore("D:PAI(A;;FA;;;OW)(A;ID;FA;;;SY)").unwrap();
        assert!(protected, "a protected DACL is re-applied whole");
        assert_eq!(sddl, "D:P(A;;FA;;;OW)(A;ID;FA;;;SY)");

        // `ID` is a two-letter code: `OICI` must not read as inherited
        // through its middle letters.
        let (sddl, _) = dacl_for_restore("D:(A;OICI;FA;;;BU)").unwrap();
        assert_eq!(sddl, "D:AI(A;OICI;FA;;;BU)");

        for bad in [
            "O:BAG:BA",
            "D:NO_ACCESS_CONTROL",
            "D:(A;;FA;;;OW",
            "D:X(A;;FA;;;OW)",
        ] {
            assert!(dacl_for_restore(bad).is_err(), "{bad} must be refused");
        }
    }

    #[test]
    fn absolute_paths_get_the_verbatim_prefix() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(verbatim_of(&w(r"C:\a\b")), w(r"\\?\C:\a\b"));
        assert_eq!(verbatim_of(&w(r"\\srv\share\x")), w(r"\\?\UNC\srv\share\x"));
        assert_eq!(verbatim_of(&w(r"\\?\C:\a")), w(r"\\?\C:\a"));
        assert_eq!(verbatim_of(&w(r"\\.\CON")), w(r"\\.\CON"));
        // The real call: relative and `..` resolve first, then prefix.
        let got = wide(Path::new(r"C:\a\..\b")).unwrap();
        assert_eq!(got, [w(r"\\?\C:\b"), vec![0]].concat());
        assert!(
            wide(Path::new("a\u{0}b")).is_err(),
            "an embedded NUL is refused"
        );
        assert!(wide(Path::new("")).is_err());
    }

    #[test]
    fn filetimes_count_100ns_ticks_from_1601() {
        // W4: red before the fix (the offset was in microseconds and the
        // nanoseconds were not divided down to ticks).
        let ft = |t: std::time::SystemTime| {
            let f = filetime(t);
            (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
        };
        assert_eq!(ft(std::time::UNIX_EPOCH), 116_444_736_000_000_000);
        let billion = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        assert_eq!(
            ft(billion),
            116_444_736_000_000_000 + 10_000_000_000_000_000
        );
        assert_eq!(
            ticks_to_unix_ns(ft(billion) as i64),
            1_000_000_000 * 1_000_000_000
        );
    }

    #[test]
    fn the_ci_volume_reports_ntfs() {
        // W2: red before the fix (GetVolumeInformationW on a non-root
        // directory fails, so this was None).
        let dir = scratch("fsname");
        assert_eq!(filesystem_name(&dir).as_deref(), Some("NTFS"));
        assert_eq!(
            filesystem_name(&dir.join("not/yet/created")).as_deref(),
            Some("NTFS")
        );
    }

    #[test]
    fn a_junction_inside_a_tree_is_removed_as_itself() {
        // Junctions need no privilege, so unlike the symlink test this one
        // always exercises a reparse point.
        let dir = scratch("junction");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("victim.txt"), b"keep me").unwrap();
        let tree = dir.join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("a.txt"), b"payload").unwrap();
        make_junction(&tree.join("door"), &outside);
        assert!(
            attributes_of(&tree.join("door")).unwrap() & FILE_ATTRIBUTE_REPARSE_POINT != 0,
            "the fixture must be a reparse point"
        );
        let (parent, name) = open_parent(&tree).unwrap();
        remove_at(&parent, &name).unwrap();
        assert!(!tree.exists());
        assert_eq!(
            std::fs::read(outside.join("victim.txt")).unwrap(),
            b"keep me"
        );
    }

    #[test]
    fn a_held_entry_stops_the_removal_before_anything_is_deleted() {
        // W7: red before the fix (entries were deleted one by one, so the
        // ones visited before the held file were already gone).
        let dir = scratch("held");
        let tree = dir.join("tree");
        std::fs::create_dir_all(tree.join("m")).unwrap();
        std::fs::write(tree.join("a.txt"), b"a").unwrap();
        std::fs::write(tree.join("m/held.txt"), b"h").unwrap();
        std::fs::write(tree.join("z.txt"), b"z").unwrap();
        let (parent, name) = open_parent(&tree).unwrap();
        let stamps = stamp_tree_at(&parent, &name).unwrap();
        // Another process's open without FILE_SHARE_DELETE.
        let held = open_raw(
            &tree.join("m/held.txt"),
            GENERIC_READ,
            FILE_SHARE_READ,
            OPEN_EXISTING,
            0,
        )
        .unwrap();
        let err = remove_verified_at(&parent, &name, &stamps).unwrap_err();
        assert!(err.to_string().contains("nothing was removed"), "{err}");
        for f in ["a.txt", "m/held.txt", "z.txt"] {
            assert!(tree.join(f).exists(), "{f} must survive");
        }
        drop(held);
        remove_verified_at(&parent, &name, &stamps).unwrap();
        assert!(!tree.exists());
    }

    #[test]
    fn a_readonly_tree_is_removed_and_a_changed_entry_is_not() {
        let dir = scratch("readonly");
        let tree = dir.join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        let ro = tree.join("ro.txt");
        std::fs::write(&ro, b"x").unwrap();
        let mut perms = std::fs::metadata(&ro).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&ro, perms).unwrap();
        let (parent, name) = open_parent(&tree).unwrap();
        let stamps = stamp_tree_at(&parent, &name).unwrap();

        // A file that grew after stamping is evidence: refused, kept.
        let w = tree.join("w.txt");
        std::fs::write(&w, b"1").unwrap();
        let grown = stamp_tree_at(&parent, &name).unwrap();
        std::fs::write(&w, b"12").unwrap();
        assert!(remove_verified_at(&parent, &name, &grown).is_err());
        assert!(w.exists() && ro.exists());
        std::fs::remove_file(&w).unwrap();

        remove_verified_at(&parent, &name, &stamps).unwrap();
        assert!(!tree.exists());
    }

    #[test]
    fn a_payload_secured_in_place_is_owner_only_and_its_record_restores() {
        let dir = scratch("secure");
        let file = dir.join("p.txt");
        std::fs::write(&file, b"x").unwrap();
        let before = capture_security(&file).unwrap().unwrap();
        assert!(before.starts_with("D:"), "{before}");
        secure_payload(&file).unwrap();
        assert!(owner_only_ok(&file).unwrap());
        assert!(!capture_security(&file).unwrap().unwrap().contains("ID"));
        restore_security(&file, &before).unwrap();
        let after = capture_security(&file).unwrap().unwrap();
        assert_eq!(
            dacl_meaning(&after),
            dacl_meaning(&before),
            "{after} vs {before}"
        );
        assert!(
            after.starts_with("D:AI"),
            "an inheriting entry is marked AI: {after}"
        );
    }

    #[test]
    fn an_unappliable_record_falls_back_to_the_destination_dacl() {
        let dir = scratch("badrecord");
        let file = dir.join("p.txt");
        std::fs::write(&file, b"x").unwrap();
        let inherited = capture_security(&file).unwrap().unwrap();
        secure_payload(&file).unwrap();
        let err = restore_security(&file, "D:(A;;FA;;;NOT-A-SID)").unwrap_err();
        assert!(
            err.to_string().contains("inherits its destination"),
            "{err}"
        );
        let after = capture_security(&file).unwrap().unwrap();
        assert_eq!(
            dacl_meaning(&after),
            dacl_meaning(&inherited),
            "{after} vs {inherited}"
        );
        assert!(
            after.starts_with("D:AI"),
            "an inheriting entry is marked AI: {after}"
        );
    }

    #[test]
    fn copy_file_carries_streams_and_attributes_and_never_overwrites() {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        let dir = scratch("copy");
        let src = dir.join("src.txt");
        std::fs::write(&src, b"main").unwrap();
        std::fs::write(dir.join("src.txt:Zone.Identifier"), b"[ZoneTransfer]").unwrap();
        let attrs = std::fs::metadata(&src).unwrap().file_attributes();
        let w = wide(&src).unwrap();
        // SAFETY: `w` outlives the call.
        assert!(
            unsafe {
                SetFileAttributesW(
                    w.as_ptr(),
                    attrs | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_READONLY,
                )
            } != 0
        );

        let dst = dir.join("dst.txt");
        copy_file(&src, &dst).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"main");
        assert_eq!(
            std::fs::read(dir.join("dst.txt:Zone.Identifier")).unwrap(),
            b"[ZoneTransfer]"
        );
        let got = std::fs::metadata(&dst).unwrap().file_attributes();
        assert!(got & FILE_ATTRIBUTE_HIDDEN != 0 && got & FILE_ATTRIBUTE_READONLY != 0);

        let occupied = dir.join("occupied.txt");
        std::fs::write(&occupied, b"theirs").unwrap();
        assert!(copy_file(&src, &occupied).is_err());
        assert_eq!(std::fs::read(&occupied).unwrap(), b"theirs");
    }

    #[test]
    fn new_vault_entries_are_owner_only_from_creation() {
        let dir = scratch("create");
        let d = dir.join("d");
        create_dir_mode(&d, 0o700, false).unwrap();
        assert!(owner_only_ok(&d).unwrap());
        let f = d.join("f");
        drop(create_file_excl_owner_only(&f).unwrap());
        assert!(owner_only_ok(&f).unwrap());
        assert!(
            create_file_excl_owner_only(&f).is_err(),
            "CREATE_NEW refuses"
        );
        create_dir_mode(&d, 0o700, true).unwrap();
    }

    #[test]
    fn sync_dir_flushes_a_directory() {
        // W10: red before the fix (a GENERIC_READ handle cannot flush).
        let dir = scratch("sync");
        sync_dir(&dir).unwrap();
        sync_dir_required(&dir).unwrap();
    }

    #[test]
    fn a_source_held_for_renaming_cannot_be_renamed_by_another_lane() {
        // The racing-lanes regression (tests/debts.rs): MoveFileEx shares
        // delete, so a second lane could open the item, let the first
        // rename it, then rename it onto its own new name and "succeed".
        // A lane renaming now holds the source without share-delete.
        let dir = scratch("exclusive");
        let src = dir.join("item");
        std::fs::create_dir_all(src.join("payload")).unwrap();
        let first_lane = open_raw(
            &src,
            DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
        )
        .unwrap();
        let dst = dir.join("held-item");
        assert!(
            rename_noreplace(&src, &dst).is_err(),
            "a second lane must not rename a source another lane holds"
        );
        assert!(src.join("payload").exists() && !dst.exists());

        // The first lane completes through its handle; a late lane finds
        // nothing to move instead of winning too.
        assert_eq!(
            rename_by_handle(&first_lane, &dst).unwrap(),
            RenameOutcome::Renamed
        );
        drop(first_lane);
        assert!(dst.join("payload").exists());
        assert!(rename_noreplace(&src, &dst).is_err());
    }

    #[test]
    fn a_free_destination_is_renamed_into_and_an_occupied_one_refused() {
        let dir = scratch("rename");
        let src = dir.join("a.txt");
        std::fs::write(&src, b"mine").unwrap();
        let (outcome, method) = rename_noreplace(&src, &dir.join("b.txt")).unwrap();
        assert_eq!(outcome, RenameOutcome::Renamed);
        assert_eq!(method, NoReplaceMethod::FilesystemNoReplace);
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
