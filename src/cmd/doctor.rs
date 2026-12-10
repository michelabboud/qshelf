//! `qshelf doctor` — prove the platform this vault lives on can keep the
//! guarantees the tool makes.
//!
//! Read-only about the vault: it resolves the root and inspects, but opens
//! nothing (no layout assertion, no tightening, no ledger creation), so it
//! is safe — and most useful — on a vault that is currently refused. Two
//! probes write outside the vault: each creates its own exclusively-owned
//! directory under the system temp directory (unpredictable name, never
//! following anything pre-planted there), probes inside it, and removes
//! exactly that directory. Both say so in their detail lines.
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
        Some(name) => {
            if crate::platform::is_fat_family(&name) {
                push(
                    checks,
                    "filesystem",
                    Level::Fail,
                    format!(
                        "{name} — no ACLs and no stable file identity; move the vault to NTFS, ext4 or APFS"
                    ),
                );
            } else {
                push(checks, "filesystem", Level::Pass, name);
            }
        }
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
        // db backups count too (their INDEX rows carry the provenance).
        // A failed state scan is reported as an incomplete check, never
        // silently treated as an empty vault.
        let mut disk_names: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut scan_error: Option<String> = None;
        for state in State::ALL {
            match vault.items_in(state) {
                Ok(items) => {
                    disk_names.extend(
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
        let expected = crate::index::expected_index_names(&vault, &disk_names);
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
                        "{} rows for {total_items} indexed things on disk (manifests + db backups) — INDEX.md and the manifests disagree",
                        rows.len()
                    ),
                ),
                Err(e) => push(checks, "INDEX.md drift", Level::Warn, e.to_string()),
            },
        }

        let db_path = root.join(crate::ledger::FILE_NAME);
        match crate::ledger::Ledger::schema_version_of(&db_path) {
            Some(v) if v == crate::ledger::SCHEMA_VERSION => {
                // Rows agreeing with the manifests, not merely countable:
                // a current-schema ledger full of stale rows is a Fail,
                // not a Pass with a row count.
                let ledger = crate::ledger::Ledger::open_readonly(root);
                match ledger.and_then(|l| {
                    let matches = l.matches_disk(&vault)?;
                    let n = l.count()?;
                    Ok((matches, n))
                }) {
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
                    Err(e) => push(checks, "derived ledger", Level::Warn, e.to_string()),
                }
            }
            Some(v) => push(
                checks,
                "derived ledger",
                Level::Fail,
                format!(
                    "schema version {v}, this qshelf speaks {} — run `qshelf reindex --drop`",
                    crate::ledger::SCHEMA_VERSION
                ),
            ),
            None if db_path.exists() => push(
                checks,
                "derived ledger",
                Level::Fail,
                format!(
                    "{} is not readable as the ledger — run `qshelf reindex --drop`",
                    db_path.display()
                ),
            ),
            None => push(checks, "derived ledger", Level::Skip, "no ledger yet"),
        }
    } else {
        push(
            checks,
            "vault sentinel",
            Level::Warn,
            "the vault does not exist yet — the first verb creates it",
        );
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
    // never recursively: anything else in there is not ours to delete.
    let _cleanup = std::fs::remove_file(&probe).and_then(|()| std::fs::remove_dir(&dir));
    match outcome {
        Ok(_) => push(
            checks,
            "temp directory",
            Level::Pass,
            format!("writable ({}), probed and cleaned up", base.display()),
        ),
        Err(e) => push(
            checks,
            "temp directory",
            Level::Warn,
            format!("{} did not accept a probe file: {e}", base.display()),
        ),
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
        Ok(()) => "symlink creation works (directory, target and link probed in temp, cleaned up)"
            .to_string(),
        Err(e) => format!(
            "symlink creation denied ({e}) — cross-device copies of symlinks will fail until this is fixed (developer mode or privilege on Windows)"
        ),
    };
    // Only our own two entries, then the empty directory. A leftover
    // (someone else's entry appeared despite the owner-only directory)
    // is reported in the detail instead of silently recursed into.
    let cleanup = std::fs::remove_file(&link)
        .and_then(|()| std::fs::remove_file(&target))
        .and_then(|()| std::fs::remove_dir(&dir));
    let detail = match cleanup {
        Ok(()) => detail,
        Err(e) => format!(
            "{detail} (probe directory {} may remain: {e})",
            dir.display()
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
