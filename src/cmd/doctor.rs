//! `qshelf doctor` — prove the platform this vault lives on can keep the
//! guarantees the tool makes.
//!
//! Read-only about the vault: it resolves the root and inspects, but opens
//! nothing (no layout assertion, no tightening, no ledger creation), so it
//! is safe — and most useful — on a vault that is currently refused. Two
//! probes write outside the vault: each creates its own exclusively-owned
//! directory under the system temp directory (unpredictable name, never
//! following anything pre-planted there), probes inside it, and removes
//! exactly what it created, on every path. Both say so in their detail
//! lines — and say plainly when the cleanup did not succeed.
//!
//! Exit status follows the findings: failing checks exit nonzero (through
//! the usual error path) so a script can gate on them; warnings do not.

use std::path::PathBuf;

use crate::cmd::json_string;
use crate::error::{Error, Result};
use crate::style::Style;
use crate::vault::{State, Vault};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Pass,
    Warn,
    Fail,
    Skip,
}

impl Level {
    fn as_str(&self) -> &'static str {
        match self {
            Level::Pass => "pass",
            Level::Warn => "warn",
            Level::Fail => "fail",
            Level::Skip => "skip",
        }
    }
}

struct Check {
    name: &'static str,
    level: Level,
    detail: String,
}

pub fn run(style: &Style, json: bool) -> Result<()> {
    let mut checks: Vec<Check> = Vec::new();
    let mut root_label = "unresolved".to_string();

    match Vault::resolve_root() {
        Ok(root) => {
            root_label = root.display().to_string();
            check_root(&root, &mut checks);
        }
        Err(e) => checks.push(Check {
            name: "vault root resolves",
            level: Level::Fail,
            detail: e.to_string(),
        }),
    }
    check_temp_probe(&mut checks);
    check_symlink_probe(&mut checks);
    check_long_paths(&mut checks);

    let failures = checks.iter().filter(|c| c.level == Level::Fail).count();
    if json {
        print_json(&root_label, &checks, failures);
    } else {
        print_human(style, &root_label, &checks);
    }
    if failures > 0 {
        return Err(Error::env(format!(
            "doctor found {failures} failing check{} — see the report above",
            if failures == 1 { "" } else { "s" }
        )));
    }
    Ok(())
}

fn push(checks: &mut Vec<Check>, name: &'static str, level: Level, detail: impl Into<String>) {
    checks.push(Check {
        name,
        level,
        detail: detail.into(),
    });
}

fn check_root(root: &std::path::Path, checks: &mut Vec<Check>) {
    let vault = Vault::at_root(root.to_path_buf());
    match vault.check_root_is_adoptable() {
        Ok(()) => push(checks, "vault root", Level::Pass, "adoptable as a vault"),
        Err(e) => push(checks, "vault root", Level::Fail, e.to_string()),
    }

    // Ask on the canonicalised-on-disk prefix, like the vault law does,
    // so a symlinked parent cannot make this preview disagree with it.
    let fs_path = canonical_existing_prefix(root);
    match crate::platform::filesystem_name(&fs_path) {
        Some(name) => match classify_filesystem(&name) {
            FsClass::Fat => push(
                checks,
                "filesystem",
                Level::Fail,
                format!(
                    "{name} — no ACLs and no stable file identity; move the vault to NTFS, ext4 or APFS"
                ),
            ),
            FsClass::RamBacked => push(
                checks,
                "filesystem",
                Level::Fail,
                format!(
                    "{name} — RAM-backed: everything set aside here is lost at the next reboot, and it is held in memory meanwhile; move the vault to a disk filesystem"
                ),
            ),
            FsClass::OpaqueVolume => push(
                checks,
                "filesystem",
                Level::Fail,
                format!(
                    "{name} may hide a FAT volume. Use a native local filesystem for new vaults. Existing vaults remain accessible"
                ),
            ),
            FsClass::NetworkOrVirtual => push(
                checks,
                "filesystem",
                Level::Warn,
                format!(
                    "{name} — a network or virtual filesystem: no-replace renames, owner-only modes and file identity may not hold as on a local disk; prefer a local filesystem"
                ),
            ),
            FsClass::Local => push(checks, "filesystem", Level::Pass, name),
        },
        None => push(
            checks,
            "filesystem",
            Level::Skip,
            "the OS did not name this filesystem",
        ),
    }

    if root.exists() {
        match crate::platform::owner_only_ok(root) {
            Ok(true) => push(
                checks,
                "owner-only root",
                Level::Pass,
                "accessible to the owner alone",
            ),
            Ok(false) => push(
                checks,
                "owner-only root",
                Level::Warn,
                "not owner-only — the next verb will tighten it (doctor changes nothing)",
            ),
            Err(e) => push(checks, "owner-only root", Level::Warn, e.to_string()),
        }

        let sentinel = root.join(crate::vault::SENTINEL_FILE);
        if sentinel.exists() {
            push(
                checks,
                "vault sentinel",
                Level::Pass,
                "this root is a marked vault",
            );
        } else {
            push(
                checks,
                "vault sentinel",
                Level::Warn,
                "no sentinel — not a vault yet, or a legacy vault the next verb will upgrade",
            );
        }

        // INDEX.md rows vs manifests on disk, by name — count equality
        // alone hides a missing row traded for a duplicate. Only
        // manifest-bearing dirs count (a stray dir can never gain a row);
        // published db copies count too (their INDEX rows carry the
        // provenance), and staging leftovers of an interrupted `qshelf db`
        // do not (they never get a row — M5). A failed scan is reported as
        // an incomplete check, never silently treated as an empty vault.
        let mut expected: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut scan_error: Option<String> = None;
        for state in State::ALL {
            match vault.items_in(state) {
                Ok(items) => {
                    expected.extend(
                        items
                            .into_iter()
                            .filter(|item| item.manifest_path().exists())
                            .map(|item| item.name),
                    );
                }
                Err(e) => {
                    scan_error = Some(e.to_string());
                    break;
                }
            }
        }
        match crate::cmd::db::list_copies(&vault) {
            Ok(listing) => {
                expected.extend(listing.copies.into_iter().map(|c| c.name));
                if !listing.staging_leftovers.is_empty() {
                    push(
                        checks,
                        "db staging",
                        Level::Warn,
                        format!(
                            "{} abandoned staging file(s) from an interrupted `qshelf db` in db/ ({}) — never published, not a copy; check and remove by hand",
                            listing.staging_leftovers.len(),
                            listing.staging_leftovers.join(", ")
                        ),
                    );
                }
            }
            Err(e) => scan_error = scan_error.or(Some(e.to_string())),
        }
        let total_items = expected.len();
        match &scan_error {
            Some(e) => push(
                checks,
                "INDEX.md drift",
                Level::Warn,
                format!("state scan incomplete ({e}) — drift unknown"),
            ),
            None => match crate::index::rows(&vault) {
                Ok(rows) if !crate::index::drifts(&rows, &expected) => push(
                    checks,
                    "INDEX.md drift",
                    Level::Pass,
                    format!("{} rows for {total_items} indexed things", rows.len()),
                ),
                Ok(rows) => push(
                    checks,
                    "INDEX.md drift",
                    Level::Warn,
                    format!(
                        "{} rows for {total_items} indexed things on disk (manifests + db copies) — INDEX.md and the manifests disagree",
                        rows.len()
                    ),
                ),
                Err(e) => push(checks, "INDEX.md drift", Level::Warn, e.to_string()),
            },
        }

        check_ledger(root, &vault, checks);
    } else {
        push(
            checks,
            "vault sentinel",
            Level::Warn,
            "the vault does not exist yet — the first verb creates it",
        );
    }
}

/// The derived ledger, classified read-only with `schema_state` (I3). A
/// BUSY ledger is another process at work — "retry", never a
/// recommendation to `--drop`, which would unlink a live database under
/// its writer. A damaged or wrong-schema one is repaired by plain
/// `qshelf reindex` (it replaces both), so that is the advice.
fn check_ledger(root: &std::path::Path, vault: &Vault, checks: &mut Vec<Check>) {
    use crate::ledger::{Ledger, SCHEMA_VERSION, SchemaState};
    let db_path = root.join(crate::ledger::FILE_NAME);
    let busy = |e: &str| {
        format!("busy ({e}) — another qshelf process holds the ledger; retry when it finishes")
    };
    match Ledger::schema_state(&db_path) {
        SchemaState::Missing => push(checks, "derived ledger", Level::Skip, "no ledger yet"),
        SchemaState::Busy(e) => push(checks, "derived ledger", Level::Warn, busy(&e)),
        SchemaState::Unreadable(e) => push(
            checks,
            "derived ledger",
            Level::Fail,
            format!(
                "{} cannot be read ({e}) — check its permissions and the disk; reindex will not replace it",
                db_path.display()
            ),
        ),
        SchemaState::Damaged(e) => push(
            checks,
            "derived ledger",
            Level::Fail,
            format!(
                "{} is not readable as the ledger ({e}) — run `qshelf reindex`",
                db_path.display()
            ),
        ),
        SchemaState::Version(v) if v != SCHEMA_VERSION => push(
            checks,
            "derived ledger",
            Level::Fail,
            format!(
                "schema version {v}, this qshelf speaks {SCHEMA_VERSION} — run `qshelf reindex`"
            ),
        ),
        SchemaState::Version(v) => {
            // Rows agreeing with the manifests, not merely countable: a
            // current-schema ledger full of stale rows is a Fail, not a
            // Pass with a row count.
            let compared = Ledger::open_readonly(root).and_then(|l| {
                let matches = l.matches_disk(vault)?;
                let n = l.count()?;
                Ok((matches, n))
            });
            match compared {
                Ok((true, n)) => push(
                    checks,
                    "derived ledger",
                    Level::Pass,
                    format!("schema v{v}, {n} rows · in step with the manifests"),
                ),
                Ok((false, _)) => push(
                    checks,
                    "derived ledger",
                    Level::Fail,
                    format!(
                        "schema v{v} but rows disagree with the manifests (names, states or fingerprints) — run `qshelf reindex`"
                    ),
                ),
                // A writer can take the ledger between the probe and the
                // read: re-probe so busy is never reported as anything else.
                Err(e) => match Ledger::schema_state(&db_path) {
                    SchemaState::Busy(b) => push(checks, "derived ledger", Level::Warn, busy(&b)),
                    _ => push(checks, "derived ledger", Level::Warn, e.to_string()),
                },
            }
        }
    }
}

/// What kind of filesystem holds the vault, as far as the guarantees go.
#[derive(Debug, PartialEq, Eq)]
enum FsClass {
    /// FAT/exFAT: no ACLs, no stable identity.
    Fat,
    /// tmpfs/ramfs: the vault would vanish at reboot (I4).
    RamBacked,
    /// A local volume whose backing format cannot be verified.
    OpaqueVolume,
    /// Network or virtual (NFS, SMB, 9p, FUSE): the kernel
    /// semantics the moves rely on may not hold (I4).
    NetworkOrVirtual,
    Local,
}

/// Classify a filesystem name as `platform::filesystem_name` reports it.
///
/// Uses the same platform helpers as the vault filesystem law, so this
/// preview and the law cannot disagree about a filesystem.
fn classify_filesystem(name: &str) -> FsClass {
    if crate::platform::is_fat_family(name) {
        FsClass::Fat
    } else if crate::platform::is_ram_backed(name) {
        FsClass::RamBacked
    } else if crate::platform::opaque_local_volume(name) {
        FsClass::OpaqueVolume
    } else if crate::platform::is_network_or_virtual(name) {
        FsClass::NetworkOrVirtual
    } else {
        FsClass::Local
    }
}

/// The longest existing prefix of `path`, canonicalised, with the
/// not-yet-existing remainder reattached. A missing vault root still
/// resolves through its real parent; a fully missing path falls back to
/// itself.
fn canonical_existing_prefix(path: &std::path::Path) -> PathBuf {
    let mut existing = path;
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(canonical) = std::fs::canonicalize(existing) {
            let mut out = canonical;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match existing.parent() {
            Some(parent) => {
                if let Some(name) = existing.file_name() {
                    rest.push(name.to_os_string());
                }
                existing = parent;
            }
            None => return path.to_path_buf(),
        }
    }
}

/// Create a fresh directory under `base` that we provably own: the name
/// carries pid, a nanosecond timestamp and an attempt counter, and
/// `create_dir` refuses to follow or reuse anything already there
/// (a pre-planted symlink or file at a guessed name just collides and
/// the next name is tried). Only the directory this function returns is
/// ever cleaned up.
fn private_probe_dir(base: &std::path::Path, tag: &str) -> Option<PathBuf> {
    for attempt in 0..32u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = base.join(format!(
            "qshelf-doctor-{tag}-{}-{nanos}-{attempt}",
            std::process::id()
        ));
        // Owner-only from birth (0700 / owner-only DACL): with a
        // group-writable umask a shared-mode directory would let another
        // user plant entries our cleanup must never delete for them.
        match crate::platform::create_dir_mode(&dir, 0o700, false) {
            Ok(()) => return Some(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

fn check_temp_probe(checks: &mut Vec<Check>) {
    let Some(base) = crate::platform::temp_roots()
        .into_iter()
        .find(|p| p.is_dir())
    else {
        push(
            checks,
            "temp directory",
            Level::Skip,
            "no temp root exists to probe",
        );
        return;
    };
    let Some(dir) = private_probe_dir(&base, "tmp") else {
        push(
            checks,
            "temp directory",
            Level::Warn,
            format!(
                "could not create a private probe directory in {}",
                base.display()
            ),
        );
        return;
    };
    let probe = dir.join("probe.txt");
    let outcome = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .map(|_| ());
    // Remove only what we made, then the (now empty) directory itself —
    // never recursively. Runs on every path, the failed-create one
    // included (M8): the directory was ours either way.
    let cleanup = remove_probe(&dir, &[&probe]);
    let (level, detail) = match (&outcome, &cleanup) {
        (Ok(()), Ok(())) => (
            Level::Pass,
            format!("writable ({}), probed and cleaned up", base.display()),
        ),
        (Ok(()), Err(left)) => (
            Level::Warn,
            format!(
                "writable ({}), probed — but cleanup failed, so the probe may remain: {left}",
                base.display()
            ),
        ),
        (Err(e), Ok(())) => (
            Level::Warn,
            format!(
                "{} did not accept a probe file: {e} (probe directory removed)",
                base.display()
            ),
        ),
        (Err(e), Err(left)) => (
            Level::Warn,
            format!(
                "{} did not accept a probe file: {e}; cleanup failed too, so the probe may remain: {left}",
                base.display()
            ),
        ),
    };
    push(checks, "temp directory", level, detail);
}

/// Remove exactly what a probe created — each listed entry, if it exists —
/// then the probe directory itself. Never recursive: anything else in
/// there is not ours to delete, and makes the final `remove_dir` fail,
/// which is reported. `Err` names everything that could not be removed.
fn remove_probe(
    dir: &std::path::Path,
    created: &[&std::path::Path],
) -> std::result::Result<(), String> {
    let mut left: Vec<String> = Vec::new();
    for entry in created {
        match std::fs::symlink_metadata(entry) {
            Ok(_) => {
                if let Err(e) = std::fs::remove_file(entry) {
                    left.push(format!("{} ({e})", entry.display()));
                }
            }
            // Never created (the probe failed first): nothing to remove.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => left.push(format!("{} ({e})", entry.display())),
        }
    }
    if let Err(e) = std::fs::remove_dir(dir) {
        left.push(format!("{} ({e})", dir.display()));
    }
    if left.is_empty() {
        Ok(())
    } else {
        Err(left.join("; "))
    }
}

fn check_symlink_probe(checks: &mut Vec<Check>) {
    let Some(dir) = private_probe_dir(&std::env::temp_dir(), "link") else {
        push(
            checks,
            "symlink creation",
            Level::Skip,
            "could not create a private probe directory in temp",
        );
        return;
    };
    let target = dir.join("target.txt");
    let link = dir.join("link.txt");
    let probed = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .and_then(|file| {
            drop(file);
            crate::platform::create_symlink(&target, &link)
        });
    let outcome = match probed {
        Ok(()) => Level::Pass,
        Err(_) => Level::Warn,
    };
    let detail = match &probed {
        Ok(()) => "symlink creation works (directory, target and link probed in temp)".to_string(),
        Err(e) => format!(
            "symlink creation denied ({e}) — cross-device copies of symlinks will fail until this is fixed (developer mode or privilege on Windows)"
        ),
    };
    // Only our own two entries (whichever were created), then the empty
    // directory. A leftover — someone else's entry appeared despite the
    // owner-only directory — is reported, never silently recursed into.
    // "cleaned up" is claimed only once the cleanup actually succeeded.
    let (outcome, detail) = match remove_probe(&dir, &[&link, &target]) {
        Ok(()) => (outcome, format!("{detail}, cleaned up")),
        Err(left) => (
            Level::Warn,
            format!("{detail} — but cleanup failed, so the probe may remain: {left}"),
        ),
    };
    push(checks, "symlink creation", outcome, detail);
}

fn check_long_paths(checks: &mut Vec<Check>) {
    #[cfg(windows)]
    {
        match crate::platform::long_paths_enabled() {
            // Full support needs BOTH: the MSVC manifest opts this
            // process in, but qshelf also makes ordinary Win32 calls —
            // without the registry policy, long paths can still fail
            // inside qshelf itself, not just in other tools.
            Some(true) if cfg!(target_env = "msvc") => push(
                checks,
                "long paths",
                Level::Pass,
                "LongPathsEnabled is on, and this MSVC build ships a longPathAware manifest",
            ),
            Some(true) => push(
                checks,
                "long paths",
                Level::Warn,
                "LongPathsEnabled is on, but this non-MSVC build has no longPathAware manifest — paths over 260 characters may fail",
            ),
            Some(false) => push(
                checks,
                "long paths",
                Level::Warn,
                "LongPathsEnabled is off in the registry — this build's manifest opts the process in, but qshelf's ordinary Win32 path calls can still fail over 260 characters; enable the policy for full support",
            ),
            None => push(
                checks,
                "long paths",
                Level::Skip,
                "the registry policy could not be read",
            ),
        }
    }
    #[cfg(not(windows))]
    push(
        checks,
        "long paths",
        Level::Skip,
        "not applicable on Unix (no 260-character ceiling)",
    );
}

fn print_human(style: &Style, root: &str, checks: &[Check]) {
    println!("{}", style.bold(&format!("doctor — {root}")));
    for check in checks {
        let label = match check.level {
            Level::Pass => style.green("ok"),
            Level::Warn => style.yellow("warn"),
            Level::Fail => style.red("FAIL"),
            Level::Skip => style.dim("skip"),
        };
        println!("  {label:<14} {} — {}", check.name, check.detail);
    }
}

fn print_json(root: &str, checks: &[Check], failures: usize) {
    let mut out = format!(
        "{{\"root\":{},\"ok\":{},\"checks\":[",
        json_string(root),
        failures == 0
    );
    for (i, check) in checks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"name\":{},\"level\":{},\"detail\":{}}}",
            json_string(check.name),
            json_string(check.level.as_str()),
            json_string(&check.detail),
        ));
    }
    out.push_str("]}");
    println!("{out}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filesystems_are_classified_for_the_vault_guarantees() {
        assert_eq!(classify_filesystem("tmpfs"), FsClass::RamBacked);
        assert_eq!(classify_filesystem("ramfs"), FsClass::RamBacked);
        for net in ["nfs", "nfs4", "cifs", "smb3", "9p", "fuse.sshfs"] {
            assert_eq!(classify_filesystem(net), FsClass::NetworkOrVirtual, "{net}");
        }
        for opaque in ["drvfs", "fuseblk"] {
            assert_eq!(classify_filesystem(opaque), FsClass::OpaqueVolume);
        }
        assert_eq!(classify_filesystem("vfat"), FsClass::Fat);
        for local in ["ext4", "xfs", "btrfs", "zfs", "apfs", "NTFS", "ReFS"] {
            assert_eq!(classify_filesystem(local), FsClass::Local, "{local}");
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("doctor-tests-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_probe_that_never_created_its_file_still_removes_its_directory() {
        // The failed-create path used to chain remove_file → remove_dir,
        // so the missing file aborted the chain and the directory leaked.
        let base = scratch("probe-missing");
        let dir = base.join("probe");
        std::fs::create_dir(&dir).unwrap();
        let never_made = dir.join("probe.txt");
        assert_eq!(remove_probe(&dir, &[&never_made]), Ok(()));
        assert!(!dir.exists(), "the probe directory must be gone");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_foreign_entry_is_never_deleted_and_the_failure_is_reported() {
        let base = scratch("probe-foreign");
        let dir = base.join("probe");
        std::fs::create_dir(&dir).unwrap();
        let ours = dir.join("probe.txt");
        std::fs::write(&ours, b"x").unwrap();
        let foreign = dir.join("someone-elses");
        std::fs::write(&foreign, b"keep").unwrap();
        let result = remove_probe(&dir, &[&ours]);
        assert!(
            result.is_err(),
            "a non-empty probe dir cannot be claimed clean"
        );
        assert!(!ours.exists(), "our own entry is removed");
        assert!(
            foreign.exists(),
            "an entry we did not create is never deleted"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
