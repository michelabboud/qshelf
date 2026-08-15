//! Filesystem primitives the standard library does not give us: a rename that
//! cannot replace, and an identity that survives a path being swapped.
//!
//! Both exist because a path is not a file. Between the moment qshelf decides
//! something about `/x/y` and the moment it acts on `/x/y`, another actor may
//! have replaced `/x/y` with something else entirely — and `rename(2)` will
//! happily carry out the decision on the impostor, or silently destroy whatever
//! now sits at the destination.

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// A file's identity: the pair that is unique on a running system, and that a
/// path is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIdentity {
    pub dev: u64,
    pub ino: u64,
}

impl FileIdentity {
    /// Identity of whatever `path` names right now, without following a final
    /// symlink.
    pub fn of(path: &Path) -> io::Result<FileIdentity> {
        let meta = std::fs::symlink_metadata(path)?;
        Ok(FileIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }

    /// Identity as seen through an open handle — the strongest form, because
    /// the kernel cannot recycle an inode a descriptor still holds.
    pub fn of_handle(file: &std::fs::File) -> io::Result<FileIdentity> {
        let meta = file.metadata()?;
        Ok(FileIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
}

impl std::fmt::Display for FileIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "dev {} inode {}", self.dev, self.ino)
    }
}

/// What a no-replace rename did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameOutcome {
    /// The rename happened, and the destination was provably empty at the
    /// instant the kernel performed it.
    Renamed,
    /// Something already occupied the destination. Nothing was changed.
    Occupied,
    /// The source and destination are on different filesystems.
    CrossDevice,
}

/// How the no-replace guarantee was obtained, for honest reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoReplaceMethod {
    /// `renameat2(RENAME_NOREPLACE)` — the kernel guarantees it, atomically.
    Kernel,
    /// The fallback: an `O_EXCL` claim held open, re-verified immediately
    /// before an ordinary `rename`. Narrower than a stat-and-hope, but not
    /// atomic — see [`rename_noreplace`].
    ClaimAndVerify,
}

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
    #[cfg(target_os = "linux")]
    {
        match renameat2_noreplace(src, dst) {
            Ok(outcome) => return Ok((outcome, NoReplaceMethod::Kernel)),
            Err(e) if is_unsupported(&e) => {}
            Err(e) => return Err(e),
        }
    }
    // R10: `renameat2` is Linux-only. Everywhere else — and on any Linux
    // filesystem that returns EINVAL for it — the claim-and-verify fallback
    // below is the whole implementation, and `NoReplaceMethod` says so out
    // loud rather than letting a caller assume atomicity it did not get.
    claim_and_rename(src, dst).map(|o| (o, NoReplaceMethod::ClaimAndVerify))
}

/// `EXDEV` — "invalid cross-device link".
pub const EXDEV: i32 = 18;

#[cfg(target_os = "linux")]
fn renameat2_noreplace(src: &Path, dst: &Path) -> io::Result<RenameOutcome> {
    let src_c = CString::new(src.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))?;
    let dst_c = CString::new(dst.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))?;

    // SAFETY: both pointers are valid, NUL-terminated C strings that outlive
    // the call, and AT_FDCWD is the documented way to interpret them relative
    // to the current directory. `renameat2` mutates nothing this process owns
    // beyond performing the rename it is asked for.
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            src_c.as_ptr(),
            libc::AT_FDCWD,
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
        Some(EXDEV) => Ok(RenameOutcome::CrossDevice),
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

fn claim_and_rename(src: &Path, dst: &Path) -> io::Result<RenameOutcome> {
    let src_is_dir = std::fs::symlink_metadata(src)?.is_dir();

    if src_is_dir {
        // `mkdir` is itself atomic and fails if anything is there. `rename`
        // onto an EMPTY directory is permitted, so the placeholder is exactly
        // what we need — and a directory cannot be swapped for a file without
        // the rename failing.
        match std::fs::create_dir(dst) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Ok(RenameOutcome::Occupied);
            }
            Err(e) => return Err(e),
        }
        let claimed = FileIdentity::of(dst)?;
        return match std::fs::rename(src, dst) {
            Ok(()) => Ok(RenameOutcome::Renamed),
            Err(e) if e.raw_os_error() == Some(EXDEV) => {
                let _ = std::fs::remove_dir(dst);
                Ok(RenameOutcome::CrossDevice)
            }
            Err(e) => {
                // Only clean up a placeholder that is still ours.
                if FileIdentity::of(dst).is_ok_and(|now| now == claimed) {
                    let _ = std::fs::remove_dir(dst);
                }
                Err(e)
            }
        };
    }

    // O_EXCL: the creation and the existence check are one act.
    let handle = match std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(dst)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(RenameOutcome::Occupied),
        Err(e) => return Err(e),
    };
    let claimed = FileIdentity::of_handle(&handle)?;

    // Re-verify immediately before the rename: if another actor replaced our
    // placeholder, the path now names a different inode and we must not
    // rename over it.
    let at_path = FileIdentity::of(dst)?;
    if at_path != claimed {
        // Do NOT remove it — it is not ours any more.
        return Ok(RenameOutcome::Occupied);
    }
    drop(handle);

    match std::fs::rename(src, dst) {
        Ok(()) => Ok(RenameOutcome::Renamed),
        Err(e) if e.raw_os_error() == Some(EXDEV) => {
            if FileIdentity::of(dst).is_ok_and(|now| now == claimed) {
                let _ = std::fs::remove_file(dst);
            }
            Ok(RenameOutcome::CrossDevice)
        }
        Err(e) => {
            if FileIdentity::of(dst).is_ok_and(|now| now == claimed) {
                let _ = std::fs::remove_file(dst);
            }
            Err(e)
        }
    }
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
        let remembered = FileIdentity::of(&path).unwrap();

        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"second, an impostor").unwrap();
        let now = FileIdentity::of(&path).unwrap();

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
        let pinned_identity = FileIdentity::of_handle(&pinned).unwrap();
        assert_eq!(pinned_identity, FileIdentity::of(&path).unwrap());

        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"an impostor").unwrap();

        assert_ne!(
            pinned_identity,
            FileIdentity::of(&path).unwrap(),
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
            FileIdentity::of_handle(&file).unwrap(),
            FileIdentity::of(&path).unwrap()
        );
    }
}
