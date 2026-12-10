mod common;

use common::TestVault;

/// A base directory on a DISK filesystem, for the checks that must pass.
/// The harness's default vault lives on `/dev/shm` on Linux — tmpfs, which
/// doctor rightly fails — so a healthy-vault test needs its own place:
/// the first candidate that is neither RAM-backed nor inside a repository
/// (both of which the vault law or doctor refuse). Candidates: a sibling
/// of the checkout (what the harness itself uses on macOS), then the
/// user's cache directory. `None` when the machine offers neither — the
/// caller then says SKIPPED out loud rather than passing.
struct DiskBase(std::path::PathBuf);

impl DiskBase {
    fn new(name: &str) -> Option<Self> {
        let mut candidates: Vec<std::path::PathBuf> = Vec::new();
        if let Some(parent) = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent() {
            candidates.push(parent.join(".qshelf-it-bases"));
        }
        if let Some(home) = qshelf::platform::home_dir() {
            candidates.push(home.join(".cache").join("qshelf-it-bases"));
        }
        for parent in candidates {
            if std::fs::create_dir_all(&parent).is_err() {
                continue;
            }
            let Ok(parent) = qshelf::platform::canonicalize(&parent) else {
                continue;
            };
            let fs = qshelf::platform::filesystem_name(&parent).unwrap_or_default();
            if fs == "tmpfs" || fs == "ramfs" || qshelf::vault::repo_root(&parent).is_some() {
                continue;
            }
            // `qshelf-it-disk-`, not the harness MARKER alone: TestVault bases
            // live in the same parent, and a shared name would let this
            // helper delete a vault the same test is using.
            let base = parent.join(format!("qshelf-it-disk-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            if std::fs::create_dir_all(&base).is_ok() {
                return Some(DiskBase(base));
            }
        }
        None
    }

    /// A marked, owner-only vault root inside the base.
    fn vault_root(&self) -> std::path::PathBuf {
        let root = self.0.join("vault");
        qshelf::platform::create_dir_mode(&root, 0o700, true).expect("creating the disk root");
        std::fs::write(root.join(".qshelf-vault"), "layout-version: 1\n").unwrap();
        root
    }
}

impl Drop for DiskBase {
    fn drop(&mut self) {
        // Only ever a directory this test named.
        if self
            .0
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("qshelf-it-"))
        {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn run_at(vault: &TestVault, root: &std::path::Path, args: &[&str]) -> common::Out {
    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", root)
        .args(args)
        .output()
        .unwrap();
    common::Out {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

#[test]
fn doctor_passes_a_healthy_vault_in_text_and_json() {
    let vault = TestVault::new("doctor");
    let Some(disk) = DiskBase::new("doctor-healthy") else {
        eprintln!("SKIPPED: no disk directory outside a repository to test a healthy vault on");
        return;
    };
    let root = disk.vault_root();
    vault.write("a.txt", "x");
    run_at(&vault, &root, &["put", "a.txt", "--reason", "x"]).assert_ok();

    let out = run_at(&vault, &root, &["doctor"]);
    out.assert_ok();
    for needle in [
        "vault root",
        "filesystem",
        "owner-only root",
        "vault sentinel",
        "derived ledger",
    ] {
        assert!(
            out.stdout.contains(needle),
            "missing `{needle}`:\n{}",
            out.stdout
        );
    }

    assert!(
        !out.stdout.contains("FAIL"),
        "a healthy vault must have no failing check:\n{}",
        out.stdout
    );

    let out = run_at(&vault, &root, &["doctor", "--json"]);
    out.assert_ok();
    assert!(out.stdout.contains("\"ok\":true"), "{}", out.stdout);
    assert!(out.stdout.contains("\"level\":\"pass\""), "{}", out.stdout);
}

#[test]
fn doctor_fails_loudly_for_a_root_the_law_refuses() {
    let vault = TestVault::new("doctor-tmp");
    let bad_root = common::temp_root().join("qshelf-doctor-refused-vault");
    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", &bad_root)
        .args(["doctor"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("FAIL"), "{stdout}");
    assert!(stdout.contains("vault-root-in-tmp"), "{stdout}");
}

#[test]
fn doctor_reports_a_vault_that_does_not_exist_yet_without_failing() {
    let vault = TestVault::new("doctor-fresh");
    let Some(disk) = DiskBase::new("doctor-fresh") else {
        eprintln!("SKIPPED: no disk directory outside a repository to test a fresh vault on");
        return;
    };
    let missing = disk.0.join("not-created-yet");
    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", &missing)
        .args(["doctor"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("does not exist yet"), "{stdout}");
    assert!(!missing.exists(), "doctor must not create the vault");
}

#[test]
fn doctor_fails_a_vault_on_a_ram_backed_filesystem() {
    let vault = TestVault::new("doctor-tmpfs");
    let fs = qshelf::platform::filesystem_name(&vault.root).unwrap_or_default();
    if fs != "tmpfs" && fs != "ramfs" {
        eprintln!("SKIPPED: the harness vault is on {fs:?}, not tmpfs/ramfs, on this machine");
        return;
    }
    let out = vault.run(["doctor"]);
    assert_eq!(
        out.code, 1,
        "a RAM-backed vault must fail doctor:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("FAIL") && out.stdout.contains("RAM-backed"),
        "{}",
        out.stdout
    );
}

#[test]
#[cfg(unix)]
fn doctor_leaves_an_existing_loose_vault_untouched() {
    use std::os::unix::fs::PermissionsExt;
    let vault = TestVault::new("doctor-loose");
    std::fs::create_dir_all(vault.root.join("inbox")).unwrap();
    std::fs::set_permissions(&vault.root, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(
        vault.root.join("inbox"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let snapshot = |root: &std::path::Path| {
        let mut entries: Vec<(String, u32)> = std::fs::read_dir(root)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let mode = e.metadata().unwrap().permissions().mode() & 0o7777;
                (e.file_name().to_string_lossy().into_owned(), mode)
            })
            .collect();
        entries.sort();
        let root_mode = std::fs::metadata(root).unwrap().permissions().mode() & 0o7777;
        (root_mode, entries)
    };
    let before = snapshot(&vault.root);

    let out = vault.run(["doctor"]);
    assert!(
        out.stdout.contains("not owner-only"),
        "the loose root is reported:\n{}",
        out.stdout
    );
    assert_eq!(
        snapshot(&vault.root),
        before,
        "doctor must not tighten, create or remove anything in the vault"
    );
}

#[test]
fn doctor_and_status_report_a_busy_ledger_as_busy_never_as_drop() {
    let vault = TestVault::new("doctor-busy");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    vault.run(["reindex"]).assert_ok();

    // Another process holding the ledger, the way a long reindex does.
    let holder = rusqlite::Connection::open(vault.root.join("ledger.db")).unwrap();
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();

    let out = vault.run(["doctor"]);
    assert!(
        out.stdout.contains("busy") && out.stdout.contains("retry"),
        "doctor names the busy ledger:\n{}",
        out.stdout
    );
    assert!(
        !out.stdout.contains("--drop"),
        "doctor must never advise --drop for a busy ledger:\n{}",
        out.stdout
    );

    let out = vault.run(["status"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("busy") && out.stdout.contains("retry"),
        "status names the busy ledger:\n{}",
        out.stdout
    );
    assert!(!out.stdout.contains("--drop"), "{}", out.stdout);

    holder.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn doctor_fails_a_stale_ledger_and_reindex_clears_it() {
    let vault = TestVault::new("doctor-stale");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    vault.run(["reindex"]).assert_ok();
    // A manifest that changed behind the ledger's back (a hand edit, a
    // crashed lane): its fingerprint no longer matches the row.
    let item = vault.only_item("inbox");
    let manifest = vault.item_dir("inbox", &item).join("MANIFEST.md");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, format!("{text}\n")).unwrap();

    let out = vault.run(["doctor"]);
    assert!(
        out.stdout.contains("rows disagree with the manifests"),
        "{}",
        out.stdout
    );
    assert!(!out.stdout.contains("--drop"), "{}", out.stdout);

    vault.run(["reindex"]).assert_ok();
    let out = vault.run(["doctor"]);
    assert!(
        out.stdout.contains("in step with the manifests"),
        "{}",
        out.stdout
    );
}

/// A ledger that cannot be opened for a reason outside the file (here:
/// permission denied) is reported with its cause, never as damage and
/// never with a reindex prescription — reindex refuses to replace it
/// (F9), so advising it would send the operator in circles.
#[cfg(unix)]
#[test]
fn doctor_and_status_name_an_inaccessible_ledger_without_prescribing_reindex() {
    use std::os::unix::fs::PermissionsExt;
    let vault = TestVault::new("doctor-inaccessible");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    vault.run(["reindex"]).assert_ok();

    let ledger = vault.root.join("ledger.db");
    std::fs::set_permissions(&ledger, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&ledger).is_ok() {
        // Running with privileges that ignore file modes: the condition
        // cannot be produced here, so the test has nothing to prove.
        std::fs::set_permissions(&ledger, std::fs::Permissions::from_mode(0o600)).unwrap();
        eprintln!("skipped: this user can open a 0000 file");
        return;
    }

    let doctor = vault.run(["doctor"]);
    let status = vault.run(["status"]);
    std::fs::set_permissions(&ledger, std::fs::Permissions::from_mode(0o600)).unwrap();

    assert!(
        doctor.stdout.contains("cannot be read"),
        "doctor names the inaccessible ledger:\n{}",
        doctor.stdout
    );
    assert!(
        !doctor.stdout.contains("qshelf reindex"),
        "doctor must not prescribe reindex for an inaccessible ledger:\n{}",
        doctor.stdout
    );
    status.assert_ok();
    assert!(
        status.stdout.contains("cannot be read") && !status.stdout.contains("run `qshelf reindex`"),
        "status names the cause and does not prescribe reindex:\n{}",
        status.stdout
    );
}
