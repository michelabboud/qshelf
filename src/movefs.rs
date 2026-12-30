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

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, IoContext, Result};
use crate::fsident::{self, FileIdentity, NoReplaceMethod, RenameOutcome};
use crate::hash::{self, EntryKind, PayloadEntry};
use crate::laws;
use crate::platform::EntryStamp;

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
    /// The destination is inside the vault (`put`): every landed entry is
    /// passed to [`crate::platform::secure_payload`] (hook 1) before the
    /// move counts as done. `restore` leaves it false.
    pub into_vault: bool,
}

impl MoveOptions {
    pub fn from_env() -> Self {
        MoveOptions {
            force_exdev: std::env::var_os(FORCE_EXDEV_ENV).is_some_and(|v| v == "1"),
            into_vault: false,
        }
    }

    /// [`MoveOptions::from_env`] for a move into the vault.
    pub fn into_vault() -> Self {
        MoveOptions {
            into_vault: true,
            ..MoveOptions::from_env()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveKind {
    /// The good case: one no-replace rename.
    Rename(NoReplaceMethod),
    /// Cross-filesystem: copy, fsync, re-hash, compare, then remove.
    CopyVerify,
}

impl MoveKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MoveKind::Rename(NoReplaceMethod::Kernel) => {
                "renameat2(RENAME_NOREPLACE), atomic, same filesystem"
            }
            // Said out loud rather than glossed: on this filesystem the
            // no-replace guarantee came from a held-open claim rather than
            // from the kernel, and that is not atomic.
            MoveKind::Rename(NoReplaceMethod::ClaimAndVerify) => {
                "rename with a held-open claim (this filesystem lacks RENAME_NOREPLACE)"
            }
            MoveKind::Rename(NoReplaceMethod::FilesystemNoReplace) => {
                "rename through an exclusively held handle without replace, atomic, same volume"
            }
            MoveKind::CopyVerify => {
                "copy + fsync + re-hash + verify + bounded remove (EXDEV fallback)"
            }
        }
    }
}

/// Points in the copy path where a test can act on the source, to prove
/// that nothing written at that moment is lost. Production passes a no-op.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyStage {
    /// The source has been stamped and is about to be re-hashed.
    BeforeRehash,
    /// The re-hash matched; the closing stamp has not been taken.
    AfterRehash,
    /// The copy is published; the source has not been removed.
    AfterPublish,
}

/// Move `src` to `dest` without ever replacing anything, and without ever
/// acting on a file other than the one that was validated.
///
/// Two guarantees, both of which v0.2.0 claimed and did not have:
///
/// * **No replace.** `renameat2(RENAME_NOREPLACE)` makes the "is it free?"
///   check and the rename one indivisible kernel operation. The old code
///   claimed the destination and then called ordinary `rename`, which silently
///   replaces — anything created in that gap was destroyed by the verb whose
///   whole purpose is not destroying things.
/// * **Same file.** `pinned` is the identity of the source as seen through a
///   handle held open since validation. Because the kernel cannot recycle an
///   inode a descriptor still holds, a source swapped between validation and
///   this moment necessarily has a different inode, and is refused.
///
/// U2: the source's parent is opened ONCE, here, and the identity check, the
/// rename and (on the copy path) the removal all act through that one
/// descriptor — v0.5.0 reopened the parent by path for each step while its
/// comments said otherwise.
pub fn move_path(
    auth: crate::validate::MoveAuthorization,
    dest: &Path,
    opts: MoveOptions,
) -> Result<MoveKind> {
    let src = auth.source.as_path();
    let expected = auth.entries.as_slice();
    let pinned = auth.identity;
    let held = HeldSource::open(src)?;
    held.verify(pinned)?;

    if !opts.force_exdev {
        let (dst_parent, dst_name) = fsident::open_parent(dest)
            .map_err(|e| Error::io(format!("opening the parent of {}", dest.display()), e))?;
        let attempt =
            || fsident::rename_noreplace_at(&held.parent, &held.name, &dst_parent, &dst_name);
        let outcome = match attempt() {
            // U12: renaming a directory to a new parent rewrites its `..`
            // entry, which needs write permission on the directory itself;
            // a read-only (0555) directory is given owner write for the
            // rename and its recorded mode put back on the moved tree.
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                match read_only_dir_mode(src) {
                    Some(mode) => {
                        let writable = crate::platform::PortableMode {
                            bits: mode.bits | 0o200,
                            readonly: false,
                        };
                        crate::platform::restore_mode_path(src, &writable).map_err(|_| {
                            Error::io(format!("moving {} to {}", src.display(), dest.display()), e)
                        })?;
                        let retried = attempt();
                        let landed = matches!(retried, Ok((RenameOutcome::Renamed, _)));
                        let back = if landed { dest } else { src };
                        if let Err(e) = crate::platform::restore_mode_path(back, &mode) {
                            eprintln!(
                                "warning: could not put the read-only mode {:04o} back on {}: {e}",
                                mode.bits,
                                back.display()
                            );
                        }
                        retried
                    }
                    None => Err(e),
                }
            }
            other => other,
        };
        match outcome {
            Ok((RenameOutcome::Renamed, method)) => {
                sync_parent(dest);
                if opts.into_vault {
                    secure_tree(dest).map_err(|e| {
                        Error::env(format!(
                            "THE MOVE ALREADY HAPPENED — the payload is in the vault at {}, but \
                             restricting access to it failed: {e}. Nothing is lost; check its \
                             permissions before relying on it",
                            dest.display()
                        ))
                    })?;
                }
                return Ok(MoveKind::Rename(method));
            }
            Ok((RenameOutcome::Occupied, _)) => {
                return Err(Error::env(format!(
                    "{} already exists — refusing to overwrite it",
                    dest.display()
                )));
            }
            Ok((RenameOutcome::CrossDevice, _)) => { /* fall through to the copy */ }
            Err(e) => {
                return Err(Error::io(
                    format!("moving {} to {}", src.display(), dest.display()),
                    e,
                ));
            }
        }
    }

    copy_verify_remove_held(
        &held,
        dest,
        expected,
        pinned,
        opts,
        &mut |_| {},
        &crate::platform::sync_dir_required,
    )?;
    Ok(MoveKind::CopyVerify)
}

/// The mode of `path` when it is a directory without owner write.
fn read_only_dir_mode(path: &Path) -> Option<crate::platform::PortableMode> {
    let meta = fs::symlink_metadata(path).ok()?;
    let mode = crate::platform::portable_mode_of(&meta);
    (meta.is_dir() && mode.bits & 0o200 == 0).then_some(mode)
}

/// The source of a move, its parent held open for the whole operation.
struct HeldSource {
    path: PathBuf,
    parent: fsident::DirHandle,
    name: std::ffi::OsString,
}

impl HeldSource {
    fn open(src: &Path) -> Result<HeldSource> {
        let (parent, name) = fsident::open_parent(src)
            .map_err(|e| Error::io(format!("re-checking the identity of {}", src.display()), e))?;
        Ok(HeldSource {
            path: src.to_path_buf(),
            parent,
            name,
        })
    }

    /// Refuse if the name no longer names the inode validation pinned.
    ///
    /// Fd-relative: the identity is read by `fstatat` inside the held
    /// parent, the same descriptor the act that follows uses. What remains
    /// is the terminal name lookup inside that held directory: POSIX has no
    /// rename-by-inode, and a same-uid actor swapping the *name* in that
    /// microsecond window remains out of model (ARCHITECTURE, threat model,
    /// consequence 1). The pinned handle still buys detection: a recycled
    /// inode cannot hide, because the held descriptor keeps the original
    /// inode alive.
    fn verify(&self, pinned: FileIdentity) -> Result<()> {
        let now = fsident::identity_at(&self.parent, &self.name).map_err(|e| {
            Error::io(
                format!("re-checking the identity of {}", self.path.display()),
                e,
            )
        })?;
        if now == pinned {
            return Ok(());
        }
        Err(
            Error::refused(laws::SOURCE_SWAPPED, &self.path).with_detail(format!(
                "validated {pinned}, found {now} — something replaced it after it was inspected, \
                 and nothing was moved or removed"
            )),
        )
    }

    fn stamps(&self) -> Result<Vec<EntryStamp>> {
        crate::platform::stamp_tree_at(&self.parent, &self.name)
            .map_err(|e| Error::io(format!("examining {}", self.path.display()), e))
    }
}

/// The `EXDEV` fallback, in the only order that is safe.
///
/// Stage → verify → stamp the source → re-hash it → stamp it again →
/// publish → remove exactly the stamped entries.
///
/// The staging step is what closes the hole the old code had: it released its
/// claim on the destination and then rebuilt the destination in place with
/// `fs::copy`, which *overwrites*. Now the copy is assembled under a temporary
/// name **inside the destination's own directory** (so it is on the right
/// filesystem), in a wrapper directory only the owner can enter (U3), and
/// moved into place with a no-replace rename.
///
/// F1: the removal is BOUNDED. v0.5.0 re-hashed the source and then removed
/// whatever the tree held by then, so anything written or created after the
/// re-hash looked at it was destroyed while the command exited 0. Now the
/// source is stamped (identity, size, mtime, ctime per entry) before and
/// after the re-hash — the two must agree — and only those stamped entries
/// are removed, each re-stamped immediately before its unlink; a directory
/// that gained an entry is refused by `rmdir`. A change at any point either
/// refuses the move (nothing published) or ends as "copy published, source
/// not removed" — never as silent loss.
pub fn copy_verify_remove(
    src: &Path,
    dest: &Path,
    expected: &[PayloadEntry],
    pinned: FileIdentity,
) -> Result<()> {
    let held = HeldSource::open(src)?;
    copy_verify_remove_held(
        &held,
        dest,
        expected,
        pinned,
        MoveOptions::default(),
        &mut |_| {},
        &crate::platform::sync_dir_required,
    )
}

#[cfg(test)]
pub(crate) fn copy_verify_remove_observed(
    src: &Path,
    dest: &Path,
    expected: &[PayloadEntry],
    pinned: FileIdentity,
    observe: &mut dyn FnMut(CopyStage),
) -> Result<()> {
    let held = HeldSource::open(src)?;
    copy_verify_remove_held(
        &held,
        dest,
        expected,
        pinned,
        MoveOptions::default(),
        observe,
        &crate::platform::sync_dir_required,
    )
}

fn copy_verify_remove_held(
    held: &HeldSource,
    dest: &Path,
    expected: &[PayloadEntry],
    pinned: FileIdentity,
    opts: MoveOptions,
    observe: &mut dyn FnMut(CopyStage),
    sync_dir: &dyn Fn(&Path) -> std::io::Result<()>,
) -> Result<()> {
    let src = held.path.as_path();
    let parent = dest
        .parent()
        .ok_or_else(|| Error::env(format!("{} has no parent directory", dest.display())))?;
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "payload".to_string());
    // R4: the staging name carries a RANDOM component, and the directory is
    // created with `create_dir` (which fails if anything is there) rather than
    // reused. Ownership is established by CREATING the path, never assumed
    // from its name. U3: owner-only from creation, so a restore's staging
    // beside a user's destination never exposes a secret, not even while
    // the copy runs or after a kill.
    let wrapper = parent.join(format!(
        ".qshelf-staging-{}-{}-{name}",
        std::process::id(),
        staging_nonce()
    ));
    crate::platform::create_dir_mode(&wrapper, STAGING_MODE, false).ctx(format!(
        "creating the staging directory {}",
        wrapper.display()
    ))?;
    // From here on `wrapper` is provably ours: we made it, at a name nobody
    // could have predicted, and every cleanup below targets only it.
    let staging = wrapper.join(&name);

    let top = match copy_tree(src, &staging, sync_dir) {
        Ok(top) => top,
        Err(e) => {
            discard_staging(&staging);
            return Err(e);
        }
    };

    let actual = match hash::describe(&staging) {
        Ok(entries) => entries,
        Err(e) => {
            discard_staging(&staging);
            return Err(e);
        }
    };

    if let Err(mismatch) = verify_entries(expected, &actual, laws::COPY_VERIFY_FAILED) {
        // The copy is not provably the original, so the original stays exactly
        // where it is and the copy goes away. Nothing happened.
        discard_staging(&staging);
        return Err(mismatch);
    }
    if opts.into_vault
        && let Err(e) = secure_tree(&staging)
    {
        discard_staging(&staging);
        return Err(Error::io(
            format!("restricting access to the copy at {}", staging.display()),
            e,
        ));
    }

    // The copy matches what validation saw — but a copy takes time, and on a
    // large tree it takes minutes. Anything written into the SOURCE during
    // those minutes exists in no copy. Stamp it, re-hash it, stamp it again:
    // the re-hash proves the bytes, the matching stamps prove nothing moved
    // while the re-hash was reading.
    let checked = (|| {
        let before = held.stamps()?;
        observe(CopyStage::BeforeRehash);
        source_unchanged(src, expected)?;
        observe(CopyStage::AfterRehash);
        let after = held.stamps()?;
        if before.len() != after.len()
            || before
                .iter()
                .zip(after.iter())
                .any(|(b, a)| b.rel != a.rel || !b.still_matches(a))
        {
            let changed = before
                .iter()
                .zip(after.iter())
                .find(|(b, a)| b.rel != a.rel || !b.still_matches(a))
                .map(|(b, _)| b.display_rel())
                .unwrap_or_else(|| "an entry was added or removed".to_string());
            return Err(Error::Integrity {
                law: laws::SOURCE_CHANGED,
                subject: src.display().to_string(),
                expected: "the source as re-hashed".to_string(),
                actual: format!("{changed} changed while it was being re-hashed"),
            });
        }
        held.verify(pinned)?;
        Ok(after)
    })();
    let stamps = match checked {
        Ok(stamps) => stamps,
        Err(e) => {
            discard_staging(&staging);
            return Err(e);
        }
    };

    // Publish. No-replace, so a destination that appeared during the copy is
    // refused rather than destroyed.
    match fsident::rename_noreplace(&staging, dest) {
        Ok((RenameOutcome::Renamed, _)) => {}
        Ok((RenameOutcome::Occupied, _)) => {
            discard_staging(&staging);
            return Err(Error::env(format!(
                "{} appeared while the copy was being made — refusing to overwrite it; \
                 the original at {} is untouched",
                dest.display(),
                src.display()
            )));
        }
        Ok((RenameOutcome::CrossDevice, _)) => {
            discard_staging(&staging);
            return Err(Error::env(format!(
                "{} and {} are on different filesystems, which should be impossible for a \
                 staging directory beside its destination; the original is untouched",
                staging.display(),
                dest.display()
            )));
        }
        Err(e) => {
            discard_staging(&staging);
            return Err(Error::io(
                format!("publishing the verified copy at {}", dest.display()),
                e,
            ));
        }
    }
    let _ = remove_path_fd(&wrapper);
    // H5: from HERE the copy is PUBLISHED, so a failure must not read as
    // "nothing happened" — and must not remove the source either.
    let published = |detail: String| Error::Published {
        dest: dest.display().to_string(),
        source: src.display().to_string(),
        detail,
    };
    // U12: the top directory's recorded mode goes on only now — a
    // read-only directory could not have been renamed into place.
    if let Some((mode, meta)) = &top {
        if let Err(e) = crate::platform::restore_mode_path(dest, mode) {
            eprintln!(
                "warning: the copy at {} kept owner-writable mode; restoring {:04o} failed: {e}",
                dest.display(),
                mode.bits
            );
        }
        crate::platform::set_times(dest, meta);
    }
    // U4: the source goes only once the copy's directory entry is on
    // stable storage. A failed flush keeps both.
    sync_dir(parent).map_err(|e| {
        published(format!(
            "the copy's directory entry could not be flushed to disk ({e}), so the source was NOT removed"
        ))
    })?;

    observe(CopyStage::AfterPublish);

    // Only now, and alone: the original. Identity is checked one last time
    // through the held parent, then exactly the stamped entries are removed.
    held.verify(pinned).map_err(|e| {
        published(format!(
            "the source changed identity after publication, so it was NOT removed: {e}"
        ))
    })?;
    crate::platform::remove_verified_at(&held.parent, &held.name, &stamps).map_err(|e| {
        published(format!(
            "{e}. Every entry still at the source is newer than the copy or was not removed; \
             nothing that was not copied was deleted"
        ))
    })?;
    if let Err(e) = sync_dir(src.parent().unwrap_or(Path::new("."))) {
        eprintln!(
            "warning: the removal of {} may not survive a power loss: flushing its directory failed: {e}",
            src.display()
        );
    }
    Ok(())
}

/// Mode of the wrapper directory a copy is staged in: owner-only (U3).
const STAGING_MODE: u32 = 0o700;

/// Pass every entry under `root` (not following symlinks) to
/// [`crate::platform::secure_payload`] (hook 1).
fn secure_tree(root: &Path) -> std::io::Result<()> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        crate::platform::secure_payload(&path)?;
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            for entry in fs::read_dir(&path)? {
                stack.push(entry?.path());
            }
        }
    }
    Ok(())
}

/// Has the source moved on since validation described it?
///
/// Only meaningful on the copy path: a `rename(2)` moves the very inode that
/// was validated, whatever has been written into it since, so there is nothing
/// to lose. A copy is a snapshot, and anything written to the source after that
/// snapshot exists nowhere else.
pub fn source_unchanged(src: &Path, expected: &[PayloadEntry]) -> Result<()> {
    let now = hash::describe(src)?;
    verify_entries(expected, &now, laws::SOURCE_CHANGED)
}

/// Compare two entry lists, ignoring the leading path component so a payload
/// restored under a different name (`--to`) still verifies.
///
/// `law` is supplied by the caller because the same comparison enforces two
/// different rules: a failed cross-filesystem copy, and a payload that no
/// longer matches the manifest it was stored with.
///
/// F3: the gate is content, kind and size. A file's MODE is not part of it:
/// `chmod -R go-rwx` on the vault is housekeeping, not corruption, and v0.5.0
/// refused every restore after one. The recorded mode is metadata to put
/// back — see [`mode_drift`] and [`apply_recorded_modes`].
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

/// Entries whose current mode differs from the one recorded at quarantine
/// time, as `rel: recorded → current` lines for a warning. Same comparison
/// rule as before F3 (`PortableMode::matches_recorded`): exact bits on
/// Unix, the readonly bit on Windows. Symlinks are skipped — their mode is
/// not theirs to keep.
pub fn mode_drift(expected: &[PayloadEntry], actual: &[PayloadEntry]) -> Vec<String> {
    expected
        .iter()
        .zip(actual.iter())
        .filter(|(want, _)| want.kind != EntryKind::Symlink)
        .filter_map(|(want, got)| {
            let (recorded, current) = (want.mode?, got.mode?);
            let mode = crate::platform::PortableMode {
                bits: current,
                readonly: current & 0o222 == 0,
            };
            (!mode.matches_recorded(recorded))
                .then(|| format!("{}: recorded {recorded:04o}, now {current:04o}", want.rel))
        })
        .collect()
}

/// Put the recorded mode back on every landed entry under `root` (the path
/// the manifest's first entry now lives at). Files first, then directories
/// deepest first, so a directory made read-only does not block its
/// children. Returns one line per entry that could not be restored.
pub fn apply_recorded_modes(root: &Path, entries: &[PayloadEntry]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut dirs: Vec<(&PayloadEntry, PathBuf)> = Vec::new();
    for entry in entries {
        let Some(bits) = entry.mode else { continue };
        let rel = strip_root(&entry.rel);
        let path = if rel.is_empty() {
            root.to_path_buf()
        } else {
            root.join(rel)
        };
        match entry.kind {
            EntryKind::Symlink => continue,
            EntryKind::Dir => dirs.push((entry, path)),
            _ => {
                let mode = crate::platform::PortableMode {
                    bits,
                    readonly: bits & 0o222 == 0,
                };
                if let Err(e) = crate::platform::restore_mode_path(&path, &mode) {
                    failures.push(format!("{}: {e}", path.display()));
                }
            }
        }
    }
    dirs.sort_by_key(|(_, p)| std::cmp::Reverse(p.components().count()));
    for (entry, path) in dirs {
        let bits = entry.mode.unwrap_or(0o700);
        let mode = crate::platform::PortableMode {
            bits,
            readonly: bits & 0o222 == 0,
        };
        if let Err(e) = crate::platform::restore_mode_path(&path, &mode) {
            failures.push(format!("{}: {e}", path.display()));
        }
    }
    failures
}

/// Drop the first `/`-separated component of a relative entry path.
fn strip_root(rel: &str) -> &str {
    match rel.split_once('/') {
        Some((_, rest)) => rest,
        None => "",
    }
}

/// Work stack for the iterative copy. `FinishDir` is the post-order step: it
/// runs after every child beneath it has been copied.
enum CopyTask {
    Copy(PathBuf, PathBuf),
    FinishDir(PathBuf, PathBuf, fs::Metadata),
}

/// The top directory's recorded mode and metadata, applied by the caller
/// only after the publish rename (U12).
type DeferredTop = Option<(crate::platform::PortableMode, fs::Metadata)>;

/// Copy a tree preserving mode, mtime and (where the platform can)
/// extended attributes, flushing every file and directory to stable
/// storage before it counts as copied. Iterative (L6): an explicit stack
/// with a post-order `FinishDir` task, so depth lives on the heap. The
/// finish step must stay post-order — a directory's final mode and times are
/// restored only after its children are copied, because a mode tightened
/// early (say 0500) would refuse the very entries still to be created.
///
/// The TOP directory's mode is not applied here but returned (U12): a
/// read-only directory cannot be renamed into a new parent.
fn copy_tree(
    src: &Path,
    dest: &Path,
    sync_dir: &dyn Fn(&Path) -> std::io::Result<()>,
) -> Result<DeferredTop> {
    let mut deferred: DeferredTop = None;
    let mut stack = vec![CopyTask::Copy(src.to_path_buf(), dest.to_path_buf())];
    while let Some(task) = stack.pop() {
        let (src, dest) = match task {
            CopyTask::FinishDir(dir_src, dir_dest, meta) => {
                carry_xattrs(&dir_src, &dir_dest);
                let mode = crate::platform::portable_mode_of(&meta);
                // The top directory's finish task is the last one popped.
                if dir_dest.as_path() == dest {
                    deferred = Some((mode, meta));
                } else {
                    crate::platform::restore_mode_path(&dir_dest, &mode)
                        .ctx(format!("restoring the mode of {}", dir_dest.display()))?;
                    set_times(&dir_dest, &meta);
                }
                // H3 + U4: fsync EVERY created directory, and require it, so
                // a power loss after the source is removed cannot leave the
                // published tree missing entries whose files were synced.
                sync_dir(&dir_dest).ctx(format!("flushing {} to disk", dir_dest.display()))?;
                continue;
            }
            CopyTask::Copy(src, dest) => (src, dest),
        };
        copy_one(&src, &dest, &mut stack)?;
    }
    Ok(deferred)
}

/// Copy extended attributes (and, on Linux, the POSIX ACLs stored in
/// them) from `src` to `dest`, warning by name about any that could not be
/// carried (U11). Never fails the copy: the bytes are the payload; their
/// metadata is recorded in the manifest either way.
fn carry_xattrs(src: &Path, dest: &Path) {
    match crate::platform::copy_xattrs(src, dest) {
        Ok(failed) if failed.is_empty() => {}
        Ok(failed) => eprintln!(
            "warning: extended attributes of {} were not carried across filesystems: {}",
            src.display(),
            failed.join(", ")
        ),
        Err(e) => eprintln!(
            "warning: extended attributes of {} could not be read ({e}); the copy has none",
            src.display()
        ),
    }
}

/// One step of the iterative copy: a symlink or file is copied outright; a
/// directory is created and its finish task plus children are stacked.
fn copy_one(src: &Path, dest: &Path, stack: &mut Vec<CopyTask>) -> Result<()> {
    let meta = fs::symlink_metadata(src).ctx(format!("stat {}", src.display()))?;
    let file_type = meta.file_type();

    #[cfg(target_os = "macos")]
    match crate::platform::has_extended_acl(src) {
        Ok(true) => eprintln!(
            "warning: the macOS ACL on {} will not be copied across filesystems",
            src.display()
        ),
        Ok(false) => {}
        Err(e) => eprintln!(
            "warning: could not check the macOS ACL on {} ({e}). A copy may lose access rules",
            src.display()
        ),
    }

    if file_type.is_symlink() {
        let target = fs::read_link(src).ctx(format!("reading symlink {}", src.display()))?;
        crate::platform::create_symlink(&target, dest).ctx(format!(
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
        stack.push(CopyTask::FinishDir(
            src.to_path_buf(),
            dest.to_path_buf(),
            meta,
        ));
        // Reversed so the pop order is the old recursive sorted order.
        for child in children.into_iter().rev() {
            let name = child
                .file_name()
                .ok_or_else(|| Error::env(format!("{} has no file name", child.display())))?;
            let target = dest.join(name);
            stack.push(CopyTask::Copy(child, target));
        }
        return Ok(());
    }

    if !file_type.is_file() {
        return Err(Error::env(format!(
            "{} is neither a file, a directory nor a symlink; qshelf will not copy it across filesystems",
            src.display()
        )));
    }

    // Hook 3: the platform copies one file — created new (never truncating,
    // never through a symlink), owner-only until its mode is applied below
    // (U3), bytes flushed.
    crate::platform::copy_file(src, dest).ctx(format!(
        "copying {} to {}",
        src.display(),
        dest.display()
    ))?;
    // Extended attributes before the mode: setting user xattrs needs write
    // permission, which a recorded 0400 would take away.
    carry_xattrs(src, dest);
    // These warnings must survive independent ACL and xattr read errors.
    #[cfg(unix)]
    let (hard_links, sparse) = crate::platform::file_layout(&meta);
    #[cfg(windows)]
    let (hard_links, sparse) = match crate::platform::extras_of(src) {
        Ok(extras) => (extras.hard_links, extras.sparse),
        Err(error) => {
            eprintln!(
                "warning: could not check hard links or sparseness of {} ({error})",
                src.display()
            );
            (None, false)
        }
    };
    if let Some(links) = hard_links {
        eprintln!(
            "warning: {} had {links} hard links; the copy across filesystems is a separate file",
            src.display()
        );
    }
    if sparse {
        eprintln!(
            "warning: {} is sparse; the copy across filesystems is written in full",
            src.display()
        );
    }
    crate::platform::restore_mode_path(dest, &crate::platform::portable_mode_of(&meta))
        .ctx(format!("restoring the mode of {}", dest.display()))?;
    set_times(dest, &meta);
    Ok(())
}

/// Preserve mtime/atime. Best-effort: a filesystem that refuses timestamps is
/// not a reason to fail a quarantine, and the manifest records the original
/// mtime regardless.
fn set_times(path: &Path, meta: &fs::Metadata) {
    crate::platform::set_times(path, meta);
}

/// Flush a directory entry so the rename/creation survives a power loss.
/// Best-effort on the rename path, where the bytes never left their inode;
/// the copy path uses `sync_dir_required` instead (U4).
fn sync_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = crate::platform::sync_dir(parent);
    }
}

/// Remove a path (file, symlink, or tree) relative to its held parent
/// descriptor. Only for paths this process created (staging) — a source
/// or a payload goes through the bounded `remove_verified_at` instead.
fn remove_path_fd(path: &Path) -> std::io::Result<()> {
    let (parent, name) = fsident::open_parent(path)?;
    fsident::remove_at(&parent, &name)
}

/// Give every directory under `root` owner write and search permission, so
/// a staging tree whose directories were already set read-only can be
/// discarded (U12). Never follows a symlink; best-effort.
fn make_tree_writable(root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let mode = crate::platform::portable_mode_of(&meta);
        if mode.bits & 0o700 != 0o700 {
            let _ = crate::platform::restore_mode_path(
                &path,
                &crate::platform::PortableMode {
                    bits: mode.bits | 0o700,
                    readonly: false,
                },
            );
        }
        if let Ok(entries) = fs::read_dir(&path) {
            stack.extend(entries.filter_map(|e| e.ok()).map(|e| e.path()));
        }
    }
}

/// Remove a staging tree AND the wrapper directory this process created for
/// it. Only ever called on a path this process made, at a name nobody could
/// have predicted — never on a path merely found.
fn discard_staging(staging: &Path) {
    make_tree_writable(staging);
    remove_partial(staging);
    if let Some(wrapper) = staging.parent() {
        let _ = remove_path_fd(wrapper);
    }
}

/// A short unguessable component for a staging name. Not cryptographic — it
/// only has to make the name unpredictable to a *bystander*, so that "this
/// path exists" can never be mistaken for "this path is mine". A malicious
/// same-user process is out of model (see ARCHITECTURE's threat model); it
/// does not need to guess a name to delete a file.
pub(crate) fn staging_nonce() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    // Mixed with the address of a fresh allocation, which ASLR makes vary.
    let boxed = Box::new(0u8);
    let addr = std::ptr::addr_of!(*boxed) as usize;
    format!("{:08x}{:08x}", nanos, addr as u32)
}

/// Remove a partial copy. Errors are reported to stderr rather than replacing
/// the original error, which is always the more interesting one.
fn remove_partial(dest: &Path) {
    if fs::symlink_metadata(dest).is_err() {
        return;
    }
    let outcome = remove_path_fd(dest);
    if let Err(e) = outcome {
        eprintln!(
            "warning: could not remove the unverified partial copy at {}: {e} — the ORIGINAL is untouched; remove the partial by hand",
            dest.display()
        );
    }
}

/// Destroy a payload, and only a payload that has been verified.
///
/// Takes the authorisation BY VALUE: the only way to obtain one is
/// [`crate::validate::authorize_payload_deletion`], which performs the
/// integrity comparison itself. There is no way to express "delete without
/// verifying" using this function.
pub fn delete_payload(auth: crate::validate::DeletionAuthorization) -> Result<()> {
    delete_payload_before(auth, None)
}

// Moves allow a new root name. A retention preview authorizes exact names.
pub(crate) fn verify_retention_entries(
    expected: &[PayloadEntry],
    actual: &[PayloadEntry],
) -> Result<()> {
    verify_entries(expected, actual, laws::PAYLOAD_INTEGRITY)?;
    if expected.iter().zip(actual).any(|(a, b)| a.rel != b.rel) {
        return Err(Error::refused_str(
            laws::PAYLOAD_INTEGRITY,
            "renamed payload",
        ));
    }
    Ok(())
}

pub(crate) fn delete_payload_before(
    auth: crate::validate::DeletionAuthorization,
    cutoff: Option<i64>,
) -> Result<()> {
    let payload = auth.payload().to_path_buf();

    /// Test hook: rewrite ONE FILE INSIDE THE PAYLOAD that is about to be
    /// destroyed, so the window the re-check below exists for can be injected
    /// deterministically.
    ///
    /// **Bounded, and the bound is the point.** The value must be a single
    /// file-name component; it is resolved against the payload directory, and
    /// anything else — an absolute path, a `..`, a nested path — is ignored.
    /// v0.2.1 shipped this as an unconditional truncating write to whatever
    /// path the variable named, with the result discarded: measured destroying
    /// an unrelated file well outside the vault while the close still exited
    /// 0. A stale `export`, a wrapper script or a CI harness is enough to
    /// reach that, and environment accidents are explicitly IN the threat
    /// model — so it is fixed rather than documented.
    ///
    /// Deliberately not `#[cfg(debug_assertions)]`: the integration tests spawn
    /// the built binary, so `cargo test --release` would silently lose the R7
    /// proof. The hook therefore has to be safe to leave compiled in, which
    /// is why it additionally refuses to touch anything that is not a
    /// plain single-link regular file inside the payload: a symlink there
    /// could point outside the vault, and a hard link with another name
    /// outside would share the inode its truncating write would corrupt
    /// (found in review: the corruption landed before the integrity
    /// refusal that was supposed to make the hook harmless).
    const SWAP_HOOK: &str = "QSHELF_TEST_SWAP_BEFORE_DELETE";
    if let Some(raw) = std::env::var_os(SWAP_HOOK) {
        let name = std::path::PathBuf::from(raw);
        // BOUNDED: a single file-name component, resolved against the payload
        // directory that is about to be destroyed. Anything else — an absolute
        // path, a `..`, a nested path — is ignored. The target must also be
        // a plain regular file with exactly one hard link: following a
        // symlink or truncating a shared inode would dirty bytes OUTSIDE
        // the payload, which is the one thing this hook must never do.
        let target = payload.join(&name);
        let hookable = name.file_name() == Some(name.as_os_str())
            && fs::symlink_metadata(&target).is_ok_and(|meta| {
                meta.is_file()
                    && !meta.file_type().is_symlink()
                    && crate::platform::link_count(&target) <= 1
            });
        if hookable
            && let Err(e) = fs::write(&target, b"swapped between authorization and deletion")
        {
            return Err(Error::io(
                format!("the test hook could not rewrite {}", name.display()),
                e,
            ));
        }
    }

    // R7: re-verify IMMEDIATELY before destroying. The authorization proved
    // the payload was what the manifest described at the moment it was built;
    // between then and now a concurrent lane — or a crash-and-retry — can have
    // changed it, and bytes nobody approved destroying must not be destroyed.
    //
    // The residual window between this check and the removal is now the
    // terminal name lookup inside the held parent descriptor (Q4): there is
    // no "unlink this inode" call, and that remainder is out of model (see
    // ARCHITECTURE's threat model). It is microseconds rather than the whole
    // approval-to-deletion span, and no parent swap can redirect it.
    //
    // F1, applied here too: the payload is stamped around the re-verify and
    // only the stamped entries are removed, so bytes that arrive after the
    // check stay (and the deletion reports that it stopped).
    let (parent, name) = fsident::open_parent(&payload)
        .map_err(|e| Error::io(format!("opening the parent of {}", payload.display()), e))?;
    let stamp = || {
        crate::platform::stamp_tree_at(&parent, &name)
            .map_err(|e| Error::io(format!("examining {}", payload.display()), e))
    };
    let before = stamp()?;
    let actual = hash::describe_payload_dir(&payload)?;
    if let Some(limit) = cutoff {
        verify_retention_entries(auth.entries(), &actual)?;
        if before
            .iter()
            .any(|entry| entry.mtime_ns >= i128::from(limit) * 1_000_000_000)
        {
            return Err(Error::refused_str(
                laws::ITEM_STATE,
                "recently modified payload",
            ));
        }
    } else {
        verify_entries(auth.entries(), &actual, laws::PAYLOAD_INTEGRITY)?;
    }
    let after = stamp()?;
    if before != after {
        return Err(Error::Integrity {
            law: laws::PAYLOAD_INTEGRITY,
            subject: payload.display().to_string(),
            expected: "the payload as verified".to_string(),
            actual: "it changed while it was being verified — nothing was deleted".to_string(),
        });
    }

    crate::platform::remove_verified_at(&parent, &name, &after)
        .map_err(|e| Error::io(format!("deleting the payload at {}", payload.display()), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Identity of a path, for tests that call the movers directly.
    fn ident(path: &Path) -> FileIdentity {
        crate::platform::identity_of_path(path).unwrap()
    }

    /// An authorisation for a path, using the test-only constructor.
    fn auth(path: &Path, entries: &[PayloadEntry]) -> crate::validate::MoveAuthorization {
        crate::validate::MoveAuthorization::for_test(path, entries.to_vec(), ident(path))
    }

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
        let kind = move_path(auth(&src, &expected), &dest, MoveOptions::default()).unwrap();

        // WHICH no-replace method is a property of the kernel, not of the move.
        // `renameat2(RENAME_NOREPLACE)` is Linux; every other Unix takes the
        // documented claim-and-verify path. This assertion hardcoded `Kernel`,
        // so it encoded "we only ever run on Linux" — true until CI added a
        // macOS runner in 0.2.3, where it failed on the first push. The
        // behaviour under test is that a same-filesystem move is a *rename*;
        // the method is asserted per platform so a Linux box losing the kernel
        // primitive is still caught.
        // macOS joined Linux in 0.5.1: `renameatx_np(RENAME_EXCL)` is its
        // kernel no-replace rename (U6), so APFS reports `Kernel` too.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert_eq!(kind, MoveKind::Rename(NoReplaceMethod::Kernel));
        #[cfg(windows)]
        assert_eq!(kind, MoveKind::Rename(NoReplaceMethod::FilesystemNoReplace));
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        assert_eq!(kind, MoveKind::Rename(NoReplaceMethod::ClaimAndVerify));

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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(src.join("a.txt"), fs::Permissions::from_mode(0o600)).unwrap();
        }
        let expected = hash::describe(&src).unwrap();

        let dest = dir.join("dest-tree");
        let kind = move_path(
            auth(&src, &expected),
            &dest,
            MoveOptions {
                force_exdev: true,
                into_vault: false,
            },
        )
        .unwrap();

        assert_eq!(kind, MoveKind::CopyVerify);
        assert!(
            !src.exists(),
            "the original must be gone after verification"
        );
        assert_eq!(fs::read(dest.join("sub/b.txt")).unwrap(), b"bbb");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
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
    }

    // Exercise the actual copy and publication path. Only the chosen
    // directory flush fails. Injection is local to this call, never an
    // environment switch or a process-wide change to fsync.
    #[test]
    fn required_flush_failures_preserve_the_source_before_and_after_publication() {
        for published in [false, true] {
            let dir = scratch(if published {
                "flush-parent"
            } else {
                "flush-child"
            });
            let src = dir.join("original");
            let dest = dir.join("destination");
            let file = Path::new("child").join("data");
            fs::create_dir_all(src.join("child")).unwrap();
            fs::write(src.join(&file), b"only copy").unwrap();
            let flush = |path: &Path| {
                let fail = if published {
                    path == dir
                } else {
                    path.ends_with("child")
                };
                if fail {
                    Err(std::io::Error::other("injected directory flush failure"))
                } else {
                    crate::platform::sync_dir_required(path)
                }
            };
            let err = copy_verify_remove_held(
                &HeldSource::open(&src).unwrap(),
                &dest,
                &hash::describe(&src).unwrap(),
                ident(&src),
                MoveOptions::default(),
                &mut |_| {},
                &flush,
            )
            .unwrap_err();
            assert!(
                err.to_string().contains("injected directory flush failure"),
                "{err}"
            );
            assert_eq!(matches!(err, Error::Published { .. }), published);
            assert_eq!(fs::read(src.join(&file)).unwrap(), b"only copy");
            if published {
                assert_eq!(fs::read(dest.join(&file)).unwrap(), b"only copy");
            } else {
                assert!(!dest.exists());
            }
            assert_eq!(
                fs::read_dir(&dir).unwrap().count(),
                1 + usize::from(published)
            );
        }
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
        let err = copy_verify_remove(&src, &dest, &lying, ident(&src)).unwrap_err();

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
            mode: None,
        }];
        let actual = vec![PayloadEntry {
            rel: "y/a".into(),
            kind: EntryKind::File,
            size: 11,
            sha256: Some("a".repeat(64)),
            mode: None,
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
                mode: None,
            },
            PayloadEntry {
                rel: "old/a".into(),
                kind: EntryKind::File,
                size: 1,
                sha256: Some("b".repeat(64)),
                mode: None,
            },
        ];
        let actual = vec![
            PayloadEntry {
                rel: "new".into(),
                kind: EntryKind::Dir,
                size: 0,
                sha256: None,
                mode: None,
            },
            PayloadEntry {
                rel: "new/a".into(),
                kind: EntryKind::File,
                size: 1,
                sha256: Some("b".repeat(64)),
                mode: None,
            },
        ];
        assert!(verify_entries(&expected, &actual, laws::COPY_VERIFY_FAILED).is_ok());
    }

    #[test]
    fn a_source_that_changed_during_the_copy_is_caught_before_it_is_removed() {
        // The copy path takes real time — minutes on a large tree — and
        // anything written into the SOURCE during that window exists in no
        // copy. Comparing the copy against validation cannot see it: both
        // lack the new file. The source has to be re-examined too.
        let dir = scratch("source-changed");
        let src = dir.join("tree");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), b"aaa").unwrap();
        let expected = hash::describe(&src).unwrap();

        assert!(source_unchanged(&src, &expected).is_ok());

        // A service writes into the directory mid-copy.
        fs::write(src.join("new-job-991"), b"work that would be lost").unwrap();
        let err = source_unchanged(&src, &expected).unwrap_err();
        assert_eq!(err.law().unwrap().id, laws::SOURCE_CHANGED.id);
        assert_eq!(err.exit_code(), crate::error::EXIT_INTEGRITY);

        // And an edit to an existing file is caught the same way.
        fs::remove_file(src.join("new-job-991")).unwrap();
        fs::write(src.join("a.txt"), b"bbb").unwrap();
        assert!(source_unchanged(&src, &expected).is_err());
    }

    #[test]
    fn a_claimed_destination_cannot_be_silently_replaced() {
        // rename(2) replaces its destination without complaint, so the
        // "never overwrite" guarantee has to be an atomic claim rather than a
        // preceding stat.
        let dir = scratch("claim");
        let src = dir.join("src.txt");
        fs::write(&src, b"mine").unwrap();
        let expected = hash::describe(&src).unwrap();

        let dest = dir.join("dest.txt");
        fs::write(&dest, b"someone else's").unwrap();
        assert!(move_path(auth(&src, &expected), &dest, MoveOptions::default()).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"someone else's");

        // A directory destination is claimed with mkdir, which fails the same
        // way when something is already there.
        let src_dir = dir.join("src-tree");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("x"), b"x").unwrap();
        let expected = hash::describe(&src_dir).unwrap();
        let dest_dir = dir.join("dest-tree");
        fs::create_dir_all(&dest_dir).unwrap();
        fs::write(dest_dir.join("occupant"), b"do not lose me").unwrap();
        assert!(move_path(auth(&src_dir, &expected), &dest_dir, MoveOptions::default()).is_err());
        assert!(dest_dir.join("occupant").exists());
        assert!(src_dir.join("x").exists());
    }

    /// R4 (round 3): staging is OWNED, not merely named. The old code deleted
    /// anything at a predictable `.qshelf-staging-{pid}-{name}` path simply
    /// because it existed — so a directory another actor happened to leave
    /// there was recursively removed. A unit test, because the staging name
    /// depends on `process::id()` and must be predicted exactly.
    #[test]
    fn a_pre_existing_path_at_our_staging_name_is_never_deleted() {
        let dir = scratch("staging-ownership");
        let src = dir.join("a.txt");
        fs::write(&src, b"x").unwrap();
        let expected = hash::describe(&src).unwrap();
        let dest = dir.join("dest.txt");

        // Exactly the name the old scheme would choose for this destination.
        let planted = dir.join(format!(".qshelf-staging-{}-dest.txt", std::process::id()));
        fs::create_dir_all(&planted).unwrap();
        fs::write(planted.join("someone-elses-work"), b"must survive").unwrap();

        let _ = copy_verify_remove(&src, &dest, &expected, ident(&src));

        assert!(
            planted.join("someone-elses-work").exists(),
            "a path we merely GUESSED was ours was recursively deleted"
        );
    }

    #[test]
    fn a_source_swapped_after_validation_is_refused_rather_than_moved() {
        // The race the identity pin exists for: validation inspects one file,
        // and by the time the move runs the path names a different one. v0.2.0
        // renamed whatever occupied the pathname.
        let dir = scratch("swapped");
        let src = dir.join("target.txt");
        fs::write(&src, b"the validated file").unwrap();
        let expected = hash::describe(&src).unwrap();

        // Pin it the way `validate_put` does, then swap the path underneath.
        let pin = crate::platform::open_handle_no_follow(&src).unwrap();
        let pinned = crate::platform::identity_of_handle(&pin).unwrap();
        fs::remove_file(&src).unwrap();
        fs::write(&src, b"an impostor").unwrap();

        let authorization = crate::validate::MoveAuthorization::for_test(&src, expected, pinned);
        let err =
            move_path(authorization, &dir.join("dest.txt"), MoveOptions::default()).unwrap_err();

        assert_eq!(err.law().unwrap().id, laws::SOURCE_SWAPPED.id);
        assert!(
            src.exists() && !dir.join("dest.txt").exists(),
            "nothing may be moved when the source is not the validated file"
        );
        assert_eq!(fs::read(&src).unwrap(), b"an impostor");
        drop(pin);
    }

    /// L6: `copy_tree` used to recurse where `hash::walk` was deliberately
    /// made iterative. Same proof shape as the `disk_size` test: a deep tree
    /// on a small stack aborts the recursive form and passes the iterative
    /// one, which also checks the leaf bytes and a mid-tree mode survived.
    #[test]
    fn copy_tree_survives_a_deep_tree_on_a_small_stack() {
        let dir = scratch("deep-copy");
        let src = dir.join("tree");
        // Depth fits macOS PATH_MAX (1024) there; see the disk_size test.
        #[cfg(target_os = "linux")]
        const DEPTH: usize = 1200;
        #[cfg(windows)]
        const DEPTH: usize = 60;
        #[cfg(not(any(target_os = "linux", windows)))]
        const DEPTH: usize = 400;
        let mut current = src.clone();
        for _ in 0..DEPTH {
            current = current.join("d");
        }
        fs::create_dir_all(&current).unwrap();
        fs::write(current.join("leaf.txt"), b"deep bytes").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(src.join("d"), fs::Permissions::from_mode(0o751)).unwrap();
        }
        let dest = dir.join("copy");
        let (src2, dest2) = (src.clone(), dest.clone());
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || copy_tree(&src2, &dest2, &crate::platform::sync_dir_required))
            .unwrap();
        handle.join().unwrap().unwrap();
        let mut copied = dest;
        for _ in 0..DEPTH {
            copied = copied.join("d");
        }
        assert_eq!(fs::read(copied.join("leaf.txt")).unwrap(), b"deep bytes");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(dir.join("copy/d"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o751,
                "directory modes survive the deep copy"
            );
        }
    }

    /// F1: one test per moment a writer can strike on the copy path, for a
    /// write into an existing file and for a newly created file. Each must
    /// end either refused (nothing published) or published-but-not-removed —
    /// and in every case the written bytes must still exist.
    fn f1_case(label: &str, stage: CopyStage, new_file: bool) {
        let dir = scratch(&format!("f1-{label}"));
        let src = dir.join("tree");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"aaa").unwrap();
        fs::write(src.join("sub/b.txt"), b"bbb").unwrap();
        let expected = hash::describe(&src).unwrap();
        let dest = dir.join("copy");
        let (target, bytes): (PathBuf, &[u8]) = if new_file {
            (src.join("sub/late.txt"), b"created late")
        } else {
            (src.join("a.txt"), b"aaa plus an append")
        };
        let mut observe = |at: CopyStage| {
            if at == stage {
                fs::write(&target, bytes).unwrap();
            }
        };
        let outcome =
            copy_verify_remove_observed(&src, &dest, &expected, ident(&src), &mut observe);
        assert_eq!(
            fs::read(&target).ok().as_deref(),
            Some(bytes),
            "{label}: the bytes written at {stage:?} were destroyed (outcome {outcome:?})"
        );
        let err = outcome.expect_err("a changed source must not end in a clean success");
        match stage {
            CopyStage::AfterPublish => assert!(
                matches!(err, Error::Published { .. }),
                "{label}: after publication the answer is 'copy published, source not removed', got {err}"
            ),
            _ => {
                assert_eq!(
                    err.law().map(|l| l.id),
                    Some(laws::SOURCE_CHANGED.id),
                    "{label}: {err}"
                );
                assert!(
                    !dest.exists(),
                    "{label}: nothing is published when the re-check fails"
                );
            }
        }
    }

    #[test]
    fn f1_a_write_before_the_rehash_is_refused() {
        f1_case("write-before", CopyStage::BeforeRehash, false);
        f1_case("create-before", CopyStage::BeforeRehash, true);
    }

    #[test]
    fn f1_a_write_during_the_recheck_is_never_destroyed() {
        f1_case("write-during", CopyStage::AfterRehash, false);
        f1_case("create-during", CopyStage::AfterRehash, true);
    }

    #[test]
    fn f1_a_write_after_the_recheck_is_never_destroyed() {
        f1_case("write-after", CopyStage::AfterPublish, false);
        f1_case("create-after", CopyStage::AfterPublish, true);
    }

    #[test]
    fn f1_a_single_file_appended_after_publication_is_kept() {
        let dir = scratch("f1-single");
        let src = dir.join("log.txt");
        fs::write(&src, b"line 1\n").unwrap();
        let expected = hash::describe(&src).unwrap();
        let mut observe = |at: CopyStage| {
            if at == CopyStage::AfterPublish {
                use std::io::Write;
                let mut f = fs::OpenOptions::new().append(true).open(&src).unwrap();
                f.write_all(b"line 2\n").unwrap();
            }
        };
        let err = copy_verify_remove_observed(
            &src,
            &dir.join("copy.txt"),
            &expected,
            ident(&src),
            &mut observe,
        )
        .unwrap_err();
        assert!(matches!(err, Error::Published { .. }), "{err}");
        assert_eq!(fs::read(&src).unwrap(), b"line 1\nline 2\n");
        assert_eq!(fs::read(dir.join("copy.txt")).unwrap(), b"line 1\n");
    }

    /// U3: the staging wrapper is owner-only and files are created 0600, so
    /// a secret copied across filesystems beside a user's destination is
    /// never readable by others mid-copy. Observed at the first moment a
    /// test can see the staging tree (the re-hash stage).
    #[cfg(unix)]
    #[test]
    fn u3_the_staging_tree_is_owner_only_while_the_copy_runs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("u3-staging");
        let src = dir.join("secret.env");
        fs::write(&src, b"TOKEN=x").unwrap();
        fs::set_permissions(&src, fs::Permissions::from_mode(0o600)).unwrap();
        let expected = hash::describe(&src).unwrap();
        let mut seen = None;
        let mut observe = |at: CopyStage| {
            if at == CopyStage::BeforeRehash {
                let wrapper = fs::read_dir(&dir)
                    .unwrap()
                    .filter_map(|e| e.ok())
                    .find(|e| {
                        e.file_name()
                            .to_string_lossy()
                            .starts_with(".qshelf-staging-")
                    })
                    .unwrap()
                    .path();
                seen = Some(fs::metadata(&wrapper).unwrap().permissions().mode() & 0o777);
            }
        };
        copy_verify_remove_observed(
            &src,
            &dir.join("out.env"),
            &expected,
            ident(&src),
            &mut observe,
        )
        .unwrap();
        assert_eq!(seen, Some(0o700), "the staging wrapper must be owner-only");
        assert_eq!(
            fs::metadata(dir.join("out.env"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    /// U12: a read-only directory moves to a new parent on both paths, and
    /// keeps its mode.
    #[cfg(unix)]
    #[test]
    fn u12_a_read_only_directory_moves_on_both_paths() {
        use std::os::unix::fs::PermissionsExt;
        for force_exdev in [false, true] {
            let dir = scratch(&format!("u12-{force_exdev}"));
            let src = dir.join("ro");
            fs::create_dir_all(&src).unwrap();
            fs::write(src.join("f"), b"x").unwrap();
            fs::set_permissions(&src, fs::Permissions::from_mode(0o555)).unwrap();
            let expected = hash::describe(&src).unwrap();
            fs::create_dir_all(dir.join("elsewhere")).unwrap();
            let dest = dir.join("elsewhere/ro");
            let result = move_path(
                auth(&src, &expected),
                &dest,
                MoveOptions {
                    force_exdev,
                    into_vault: false,
                },
            );
            let leftovers: Vec<_> = fs::read_dir(dir.join("elsewhere"))
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.file_name())
                .filter(|n| n != "ro")
                .collect();
            // Tidy before asserting so a failure does not strand 0555 dirs.
            let _ = fs::set_permissions(&src, fs::Permissions::from_mode(0o755));
            let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o755));
            result.unwrap_or_else(|e| panic!("force_exdev={force_exdev}: {e}"));
            assert!(leftovers.is_empty(), "staging residue: {leftovers:?}");
            assert!(!src.exists());
            assert_eq!(fs::read(dest.join("f")).unwrap(), b"x");
        }
    }

    /// F3: mode is metadata, not integrity.
    #[test]
    fn a_mode_difference_is_drift_not_an_integrity_failure() {
        let want = vec![PayloadEntry {
            rel: "p/a".into(),
            kind: EntryKind::File,
            size: 1,
            sha256: Some("c".repeat(64)),
            mode: Some(0o600),
        }];
        let got = vec![PayloadEntry {
            mode: Some(0o400),
            ..want[0].clone()
        }];
        assert!(verify_entries(&want, &got, laws::PAYLOAD_INTEGRITY).is_ok());
        // 0600 → 0400 is a drift on Windows too: it flips the readonly bit.
        let drift = mode_drift(&want, &got);
        assert_eq!(drift.len(), 1, "{drift:?}");
    }

    #[test]
    fn refuses_to_overwrite_an_existing_destination() {
        let dir = scratch("overwrite");
        let src = dir.join("a");
        let dest = dir.join("b");
        fs::write(&src, b"src").unwrap();
        fs::write(&dest, b"pre-existing").unwrap();
        let expected = hash::describe(&src).unwrap();

        assert!(move_path(auth(&src, &expected), &dest, MoveOptions::default()).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"pre-existing");
        assert!(src.exists());
    }
}
