//! Phase two: the move — the one mutating operation of its phase.
//!
//! `QUARANTINE.md` §1 law 1: *move, never copy-then-delete*. `rename(2)` is
//! atomic within a filesystem and keeps the original bytes, mtime and mode; no
//! window exists in which the file is neither here nor there.
//!
//! The single permitted exception is `EXDEV` — the vault living on a different
//! filesystem from the target, where the kernel cannot rename. Then, and only
//! then, we copy, flush to disk, re-hash the copy, compare it to the hash taken
//! during validation, and remove the original *only* on a match. A mismatch
//! aborts loudly with the original untouched and the partial copy removed: the
//! failure mode of this tool must always be "nothing happened", never "half of
//! it happened".

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::error::{Error, IoContext, Result};
use crate::hash::{self, EntryKind, PayloadEntry};
use crate::laws;

/// `EXDEV` — "invalid cross-device link". Linux's errno for a rename across
/// filesystems.
const EXDEV: i32 = 18;

/// Test/diagnostic hook: pretend every rename returns `EXDEV`, so the copy path
/// can be exercised without a second filesystem. Documented in the README; it
/// can only make the tool *more* careful, never less.
pub const FORCE_EXDEV_ENV: &str = "QSHELF_FORCE_EXDEV";

/// How a move should behave. Passed explicitly rather than read from the
/// environment down here, so that unit tests exercise the copy path without
/// mutating process-global state that parallel tests would race on.
#[derive(Debug, Clone, Copy, Default)]
pub struct MoveOptions {
    pub force_exdev: bool,
}

impl MoveOptions {
    pub fn from_env() -> Self {
        MoveOptions {
            force_exdev: std::env::var_os(FORCE_EXDEV_ENV).is_some_and(|v| v == "1"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveKind {
    /// The good case: one atomic `rename(2)`.
    Rename,
    /// Cross-filesystem: copy, fsync, re-hash, compare, then remove.
    CopyVerify,
}

impl MoveKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MoveKind::Rename => "rename(2), atomic, same filesystem",
            MoveKind::CopyVerify => "copy + fsync + re-hash + verify + remove (EXDEV fallback)",
        }
    }
}

/// Move `src` to `dest`, verifying against `expected` if a copy is needed.
///
/// `expected` is the entry list produced during validation. It is only consulted
/// on the `EXDEV` path — a rename moves the very same inode, so there is nothing
/// to verify.
pub fn move_path(
    src: &Path,
    dest: &Path,
    expected: &[PayloadEntry],
    opts: MoveOptions,
) -> Result<MoveKind> {
    if dest.exists() {
        return Err(Error::env(format!(
            "{} already exists — refusing to overwrite it",
            dest.display()
        )));
    }

    if !opts.force_exdev {
        match fs::rename(src, dest) {
            Ok(()) => {
                sync_parent(dest);
                return Ok(MoveKind::Rename);
            }
            Err(e) if e.raw_os_error() == Some(EXDEV) => { /* fall through */ }
            Err(e) => {
                return Err(Error::io(
                    format!("moving {} to {}", src.display(), dest.display()),
                    e,
                ));
            }
        }
    }

    copy_verify_remove(src, dest, expected)?;
    Ok(MoveKind::CopyVerify)
}

/// The `EXDEV` fallback, in the only order that is safe.
///
/// Copy → flush → re-hash → compare → remove. The original is not touched until
/// the copy has been proven byte-identical, and if anything goes wrong the
/// partial copy is cleaned up so a half-written payload can never be mistaken
/// for a whole one.
pub fn copy_verify_remove(src: &Path, dest: &Path, expected: &[PayloadEntry]) -> Result<()> {
    if let Err(e) = copy_tree(src, dest) {
        remove_partial(dest);
        return Err(e);
    }

    let actual = match hash::describe(dest) {
        Ok(entries) => entries,
        Err(e) => {
            remove_partial(dest);
            return Err(e);
        }
    };

    if let Err(mismatch) = verify_entries(expected, &actual, laws::COPY_VERIFY_FAILED) {
        // The copy is not provably the original, so the original stays exactly
        // where it is and the copy goes away. Nothing happened.
        remove_partial(dest);
        return Err(mismatch);
    }

    // Only now, and alone: the original.
    let meta =
        fs::symlink_metadata(src).ctx(format!("stat {} before removing it", src.display()))?;
    if meta.is_dir() {
        fs::remove_dir_all(src).ctx(format!(
            "removing {} after its copy verified",
            src.display()
        ))?;
    } else {
        fs::remove_file(src).ctx(format!(
            "removing {} after its copy verified",
            src.display()
        ))?;
    }
    sync_parent(src);
    sync_parent(dest);
    Ok(())
}

/// Compare two entry lists, ignoring the leading path component so a payload
/// restored under a different name (`--to`) still verifies.
///
/// `law` is supplied by the caller because the same comparison enforces two
/// different rules: a failed cross-filesystem copy, and a payload that no
/// longer matches the manifest it was stored with.
pub fn verify_entries(
    expected: &[PayloadEntry],
    actual: &[PayloadEntry],
    law: crate::laws::Law,
) -> Result<()> {
    if expected.len() != actual.len() {
        return Err(Error::Integrity {
            law,
            subject: "payload entry count".to_string(),
            expected: format!("{} entries", expected.len()),
            actual: format!("{} entries", actual.len()),
        });
    }
    for (want, got) in expected.iter().zip(actual.iter()) {
        let (want_rel, got_rel) = (strip_root(&want.rel), strip_root(&got.rel));
        if want_rel != got_rel || want.kind != got.kind {
            return Err(Error::Integrity {
                law,
                subject: format!("payload entry {}", want.rel),
                expected: format!("{} ({})", want.rel, want.kind.as_str()),
                actual: format!("{} ({})", got.rel, got.kind.as_str()),
            });
        }
        if want.kind == EntryKind::File && want.size != got.size {
            return Err(Error::Integrity {
                law,
                subject: format!("payload entry {}", want.rel),
                expected: format!("{} bytes", want.size),
                actual: format!("{} bytes", got.size),
            });
        }
        if want.sha256 != got.sha256 {
            return Err(Error::Integrity {
                law,
                subject: want.rel.clone(),
                expected: want.sha256.clone().unwrap_or_else(|| "(none)".into()),
                actual: got.sha256.clone().unwrap_or_else(|| "(none)".into()),
            });
        }
    }
    Ok(())
}

/// Drop the first `/`-separated component of a relative entry path.
fn strip_root(rel: &str) -> &str {
    match rel.split_once('/') {
        Some((_, rest)) => rest,
        None => "",
    }
}

/// Recursive copy that preserves mode and mtime, and flushes every file to
/// stable storage before it counts as copied.
fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(src).ctx(format!("stat {}", src.display()))?;
    let file_type = meta.file_type();

    if file_type.is_symlink() {
        let target = fs::read_link(src).ctx(format!("reading symlink {}", src.display()))?;
        std::os::unix::fs::symlink(&target, dest).ctx(format!(
            "recreating symlink {} -> {}",
            dest.display(),
            target.display()
        ))?;
        return Ok(());
    }

    if file_type.is_dir() {
        fs::create_dir(dest).ctx(format!("creating {}", dest.display()))?;
        let mut children: Vec<_> = fs::read_dir(src)
            .ctx(format!("reading {}", src.display()))?
            .collect::<std::result::Result<Vec<_>, _>>()
            .ctx(format!("reading entries of {}", src.display()))?
            .into_iter()
            .map(|e| e.path())
            .collect();
        children.sort();
        for child in children {
            let name = child
                .file_name()
                .ok_or_else(|| Error::env(format!("{} has no file name", child.display())))?;
            copy_tree(&child, &dest.join(name))?;
        }
        fs::set_permissions(dest, fs::Permissions::from_mode(meta.permissions().mode()))
            .ctx(format!("restoring the mode of {}", dest.display()))?;
        set_times(dest, &meta);
        return Ok(());
    }

    if !file_type.is_file() {
        return Err(Error::env(format!(
            "{} is neither a file, a directory nor a symlink; qshelf will not copy it across filesystems",
            src.display()
        )));
    }

    fs::copy(src, dest).ctx(format!("copying {} to {}", src.display(), dest.display()))?;
    let file = File::options()
        .write(true)
        .open(dest)
        .ctx(format!("opening {} to flush it", dest.display()))?;
    file.sync_all()
        .ctx(format!("flushing {} to disk", dest.display()))?;
    drop(file);
    set_times(dest, &meta);
    Ok(())
}

/// Preserve mtime/atime. Best-effort: a filesystem that refuses timestamps is
/// not a reason to fail a quarantine, and the manifest records the original
/// mtime regardless.
fn set_times(path: &Path, meta: &fs::Metadata) {
    let (Ok(accessed), Ok(modified)) = (meta.accessed(), meta.modified()) else {
        return;
    };
    let times = fs::FileTimes::new()
        .set_accessed(accessed)
        .set_modified(modified);
    if let Ok(file) = File::options().write(true).open(path) {
        let _ = file.set_times(times);
    }
}

/// Flush a directory entry so the rename/creation survives a power loss.
/// Best-effort by design: durability is a bonus, not a precondition.
fn sync_parent(path: &Path) {
    if let Some(parent) = path.parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }
}

/// Remove a partial copy. Errors are reported to stderr rather than replacing
/// the original error, which is always the more interesting one.
fn remove_partial(dest: &Path) {
    let outcome = match fs::symlink_metadata(dest) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(dest),
        Ok(_) => fs::remove_file(dest),
        Err(_) => return,
    };
    if let Err(e) = outcome {
        eprintln!(
            "warning: could not remove the unverified partial copy at {}: {e} — the ORIGINAL is untouched; remove the partial by hand",
            dest.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target/movefs-tests")
            .join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn same_filesystem_moves_are_renames() {
        let dir = scratch("rename");
        let src = dir.join("a.txt");
        fs::write(&src, b"hello").unwrap();
        let expected = hash::describe(&src).unwrap();

        let dest = dir.join("moved.txt");
        assert_eq!(
            move_path(&src, &dest, &expected, MoveOptions::default()).unwrap(),
            MoveKind::Rename
        );
        assert!(!src.exists());
        assert_eq!(fs::read(&dest).unwrap(), b"hello");
    }

    #[test]
    fn the_forced_exdev_path_copies_verifies_and_removes() {
        let dir = scratch("exdev");
        let src = dir.join("tree");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"aaa").unwrap();
        fs::write(src.join("sub/b.txt"), b"bbb").unwrap();
        fs::set_permissions(src.join("a.txt"), fs::Permissions::from_mode(0o600)).unwrap();
        let expected = hash::describe(&src).unwrap();

        let dest = dir.join("dest-tree");
        let kind = move_path(&src, &dest, &expected, MoveOptions { force_exdev: true }).unwrap();

        assert_eq!(kind, MoveKind::CopyVerify);
        assert!(
            !src.exists(),
            "the original must be gone after verification"
        );
        assert_eq!(fs::read(dest.join("sub/b.txt")).unwrap(), b"bbb");
        assert_eq!(
            fs::metadata(dest.join("a.txt"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "modes must survive the copy"
        );
    }

    #[test]
    fn a_hash_mismatch_aborts_with_the_original_untouched() {
        let dir = scratch("mismatch");
        let src = dir.join("payload.txt");
        fs::write(&src, b"the real bytes").unwrap();

        // Simulate a corrupted copy by validating against a hash that the
        // source does not have — the same shape as a bad block on the way out.
        let mut lying = hash::describe(&src).unwrap();
        lying[0].sha256 = Some("0".repeat(64));

        let dest = dir.join("copy.txt");
        let err = copy_verify_remove(&src, &dest, &lying).unwrap_err();

        assert_eq!(err.exit_code(), crate::error::EXIT_INTEGRITY);
        assert!(src.exists(), "the original must survive a failed verify");
        assert_eq!(fs::read(&src).unwrap(), b"the real bytes");
        assert!(!dest.exists(), "the unverified copy must be removed");
    }

    #[test]
    fn a_changed_size_is_caught_even_when_hashes_are_absent() {
        let expected = vec![PayloadEntry {
            rel: "x/a".into(),
            kind: EntryKind::File,
            size: 10,
            sha256: Some("a".repeat(64)),
        }];
        let actual = vec![PayloadEntry {
            rel: "y/a".into(),
            kind: EntryKind::File,
            size: 11,
            sha256: Some("a".repeat(64)),
        }];
        let err = verify_entries(&expected, &actual, laws::COPY_VERIFY_FAILED).unwrap_err();
        assert_eq!(err.law().unwrap().id, laws::COPY_VERIFY_FAILED.id);
        assert_eq!(
            err.exit_code(),
            crate::error::EXIT_INTEGRITY,
            "a size disagreement is an integrity failure, not a refusal"
        );
    }

    #[test]
    fn renaming_under_a_different_name_still_compares_equal() {
        // `restore --to` gives the payload a new leading component; everything
        // below it must still line up.
        let expected = vec![
            PayloadEntry {
                rel: "old".into(),
                kind: EntryKind::Dir,
                size: 0,
                sha256: None,
            },
            PayloadEntry {
                rel: "old/a".into(),
                kind: EntryKind::File,
                size: 1,
                sha256: Some("b".repeat(64)),
            },
        ];
        let actual = vec![
            PayloadEntry {
                rel: "new".into(),
                kind: EntryKind::Dir,
                size: 0,
                sha256: None,
            },
            PayloadEntry {
                rel: "new/a".into(),
                kind: EntryKind::File,
                size: 1,
                sha256: Some("b".repeat(64)),
            },
        ];
        assert!(verify_entries(&expected, &actual, laws::COPY_VERIFY_FAILED).is_ok());
    }

    #[test]
    fn refuses_to_overwrite_an_existing_destination() {
        let dir = scratch("overwrite");
        let src = dir.join("a");
        let dest = dir.join("b");
        fs::write(&src, b"src").unwrap();
        fs::write(&dest, b"pre-existing").unwrap();
        let expected = hash::describe(&src).unwrap();

        assert!(move_path(&src, &dest, &expected, MoveOptions::default()).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"pre-existing");
        assert!(src.exists());
    }
}
