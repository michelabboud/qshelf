//! Regressions for the 2026-08-15 two-instrument fix round.
//!
//! One test per finding, named for the Q it closes. These are deliberately
//! *property* tests rather than *call* tests: the review found that
//! `restore_to_obeys_the_same_location_laws_as_put` proved the laws were
//! called and not that they could not be evaded, and both of the reviewer's
//! bypasses were green against it. Where a test here could be satisfied by
//! merely calling something, it passes hostile input instead.

mod common;

use common::TestVault;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

// ---------------------------------------------------------------- Q1 --------

/// Q1: a `/tmp`-rooted vault is refused outright. A successful `put` there
/// removes the source and leaves its only copy where a reboot eats it.
#[test]
fn q1_a_tmp_rooted_vault_is_refused_not_warned() {
    let vault = TestVault::new("q1-tmp");
    // The law's own temp root (platform temp_roots, canonical), NOT
    // std temp_dir(): on macOS TMPDIR is /var/folders/..., which the /tmp
    // law deliberately does not cover, so a temp_dir() root is legitimately
    // allowed there and this test would go green-for-nothing (measured on
    // the macOS CI runner while resuming report 0006).
    let tmp_vault = common::temp_root().join(format!("qshelf-q1-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp_vault);

    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", &tmp_vault)
        .args(["status"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("law: vault-root-in-tmp"), "{stderr}");
    assert!(
        !tmp_vault.join("inbox").exists(),
        "a refused root must not be populated"
    );
    let _ = std::fs::remove_dir_all(&tmp_vault);
}

/// Q1: a vault inside a repository is refused. v0.2.0 only warned, and a
/// warning does not stop git seeing, committing or cleaning the vault.
#[test]
fn q1_a_repo_contained_vault_is_refused_not_warned() {
    let vault = TestVault::new("q1-repo");
    let repo = vault.work.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let inside = repo.join("quarantine");

    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", &inside)
        .args(["status"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("law: vault-root-in-repo"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!inside.join("inbox").exists());
}

/// Q1: the decisive one. A directory that merely CONTAINS a familiar name is
/// not a vault, and `status` — a read-only verb — must not chmod it, populate
/// it, or put a schema in a SQLite file that is not ours.
#[test]
fn q1_status_against_a_non_vault_mutates_nothing_at_all() {
    let vault = TestVault::new("q1-adopt");
    let stranger = vault.work.join("someones-app");
    std::fs::create_dir_all(&stranger).unwrap();
    // Every generic marker v0.2.0 would have accepted as proof of a vault.
    std::fs::write(stranger.join("config.toml"), "[server]\nport = 8080\n").unwrap();
    std::fs::write(stranger.join("ledger.db"), "not ours").unwrap();
    std::fs::create_dir_all(stranger.join("db")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stranger, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let before = snapshot(&stranger);

    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", &stranger)
        .args(["status"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("law: vault-root-unsafe"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        snapshot(&stranger),
        before,
        "a read-only verb must not have touched a directory it refused"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&stranger).unwrap().permissions().mode() & 0o777,
            0o755,
            "permissions must be exactly as they were"
        );
    }
    assert_eq!(
        std::fs::read_to_string(stranger.join("ledger.db")).unwrap(),
        "not ours",
        "a stranger's SQLite-named file must not have gained our schema"
    );
}

/// Q1: a pre-0.2.1 vault — a complete layout with no sentinel — still works,
/// and is upgraded in place. Without this, the fix would have taken every
/// existing vault in the fleet offline, including `restore`.
#[test]
fn q1_a_legacy_vault_without_a_sentinel_still_opens_and_is_upgraded() {
    let vault = TestVault::new("q1-legacy");
    let legacy = vault.work.join("legacy-vault");
    for dir in ["inbox", "held", "closed", "db"] {
        std::fs::create_dir_all(legacy.join(dir)).unwrap();
    }
    std::fs::write(legacy.join("INDEX.md"), "# Quarantine ledger\n").unwrap();
    std::fs::write(legacy.join("README.md"), "mine\n").unwrap();
    // On Windows the fixture files inherit the runner workspace DACL,
    // which may carry no ACE for the test token's user at all (measured:
    // qshelf then correctly reports Access denied reading INDEX.md).
    // A real legacy vault's files are owner-only — qshelf created them
    // that way — so spell the fixture that way too.
    #[cfg(windows)]
    for fixture in [legacy.join("INDEX.md"), legacy.join("README.md")] {
        qshelf::platform::set_owner_only(&fixture, false).unwrap();
    }

    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", &legacy)
        .args(["status"])
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        legacy.join(".qshelf-vault").exists(),
        "the legacy vault is marked so it need not be guessed at again"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("predates v0.2.1"),
        "the upgrade is announced: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(legacy.join("README.md")).unwrap(),
        "mine\n"
    );
}

// ---------------------------------------------------------------- Q2 --------

/// Q2: approval attaches to the bytes the manifest describes, not to a
/// directory name. A payload that changed after approval contains bytes nobody
/// approved destroying.
#[test]
fn q2_integrity_failure_refuses_the_deletion_entirely() {
    let vault = TestVault::new("q2-mismatch");
    vault.write("a.txt", "the approved bytes");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    // Something gained content in the vault after the approval was formed.
    std::fs::write(
        vault.payload_path("inbox", &item, "a.txt"),
        "DIFFERENT bytes nobody approved deleting",
    )
    .unwrap();

    let out = vault.run([
        "close",
        &item,
        "--outcome",
        "deleted",
        "--approved",
        "Michel approved this on 2026-08-15",
    ]);

    assert_eq!(out.code, 3, "an integrity failure exits 3: {}", out.stderr);
    assert!(out.stderr.contains("payload-integrity"), "{}", out.stderr);
    assert_eq!(
        std::fs::read_to_string(vault.payload_path("inbox", &item, "a.txt")).unwrap(),
        "DIFFERENT bytes nobody approved deleting",
        "NOTHING may be deleted"
    );
    assert_eq!(vault.only_item("inbox"), item, "the item did not move");
}

/// Q2: an unreadable payload is the same answer — it cannot be shown to be
/// what was approved, so it is not destroyed.
#[test]
#[cfg(unix)]
fn q2_an_unreadable_payload_also_refuses_the_deletion() {
    let vault = TestVault::new("q2-unreadable");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    let payload = vault.item_dir("inbox", &item).join("payload");
    std::fs::set_permissions(&payload, std::fs::Permissions::from_mode(0o000)).unwrap();

    let out = vault.run([
        "close",
        &item,
        "--outcome",
        "deleted",
        "--approved",
        "Michel approved this on 2026-08-15",
    ]);
    std::fs::set_permissions(&payload, std::fs::Permissions::from_mode(0o700)).unwrap();

    assert_ne!(out.code, 0, "{}", out.stdout);
    assert!(payload.join("a.txt").exists(), "nothing was deleted");
}

// ---------------------------------------------------------------- Q3 --------

/// Q3: the destination is claimed by the kernel, not by a stat. Repeated,
/// because a race that only sometimes loses is still a race.
#[test]
fn q3_a_destination_that_exists_is_never_replaced_across_many_attempts() {
    let vault = TestVault::new("q3-noreplace");
    for round in 0..25 {
        let name = format!("r{round}.txt");
        vault.write(&name, "the quarantined one");
        vault.run(["put", &name, "--reason", "x"]).assert_ok();
        let item = vault.items("inbox").pop().unwrap();

        std::fs::write(vault.work.join(&name), "the newcomer").unwrap();
        vault
            .run(["restore", &item])
            .assert_refused("never-overwrite");
        assert_eq!(
            std::fs::read_to_string(vault.work.join(&name)).unwrap(),
            "the newcomer",
            "round {round}: the occupant was replaced"
        );
        vault.run(["hold", &item]).assert_ok();
    }
}

/// Q3: the same guarantee on the EXDEV path, which used to release its claim
/// and rebuild the destination with an overwriting copy.
#[test]
fn q3_the_exdev_path_also_refuses_an_occupied_destination() {
    let vault = TestVault::new("q3-exdev");
    vault.write("a.txt", "the quarantined one");
    vault
        .qshelf()
        .env("QSHELF_FORCE_EXDEV", "1")
        .args(["put", "a.txt", "--reason", "x"])
        .output()
        .unwrap();
    let item = vault.only_item("inbox");

    std::fs::write(vault.work.join("a.txt"), "the newcomer").unwrap();
    let out = vault
        .qshelf()
        .env("QSHELF_FORCE_EXDEV", "1")
        .args(["restore", &item])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        std::fs::read_to_string(vault.work.join("a.txt")).unwrap(),
        "the newcomer"
    );
    // And no staging directory was left behind in the destination's directory.
    let strays: Vec<_> = std::fs::read_dir(&vault.work)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".qshelf-staging")
        })
        .collect();
    assert!(strays.is_empty(), "staging left behind: {strays:?}");
}

// ---------------------------------------------------------------- Q5 --------

/// Q5: THE test the review said was the P1 disease. It passes hostile paths,
/// because the old one passed only already-canonical ones and both documented
/// bypasses were green against it.
#[test]
fn q5_restore_to_cannot_be_evaded_by_dot_dot_or_a_symlinked_parent() {
    let vault = TestVault::new("q5-hostile");
    vault.write("a.txt", "must not be smuggled");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    // A symlink into the vault, with no unusual path syntax at all.
    let vaultlink = vault.work.join("vaultlink");
    common::make_symlink(&vault.root, &vaultlink);

    let smuggle = vault.root.join("smuggled.txt");
    let hostile = [
        // control: the direct form, which v0.2.0 did refuse
        vault.root.join("smuggled.txt"),
        // `..` — measured as landing in the vault root
        vault.work.join("../vault/smuggled.txt"),
        // a symlinked parent — measured the same way
        vaultlink.join("smuggled.txt"),
        // and deeper
        vault.work.join("./sub/../../vault/smuggled.txt"),
    ];

    for destination in hostile {
        let out = vault.run(["restore", &item, "--to", destination.to_str().unwrap()]);
        assert_eq!(
            out.code,
            2,
            "{} was not refused:\n{}",
            destination.display(),
            out.stderr
        );
        assert!(
            out.stderr.contains("law: not-in-vault") || out.stderr.contains("law: not-vault-root"),
            "{} refused for the wrong reason: {}",
            destination.display(),
            out.stderr
        );
        assert!(
            !smuggle.exists(),
            "{} LANDED IN THE VAULT",
            destination.display()
        );
    }

    // The payload is untouched by every refusal, and still restorable.
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(vault.work.join("a.txt")).unwrap(),
        "must not be smuggled"
    );
}

/// Q5: the operator's own deny prefix is equally un-evadable.
#[test]
fn q5_a_deny_prefix_cannot_be_evaded_by_dot_dot() {
    let vault = TestVault::new("q5-deny");
    let denied = vault.work.join("denied");
    std::fs::create_dir_all(&denied).unwrap();
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    for destination in [
        denied.join("x.txt"),
        vault.work.join("../work/denied/x.txt"),
        vault.work.join("sub/../denied/x.txt"),
    ] {
        let out = vault
            .qshelf()
            .env("QSHELF_DENY_PREFIXES", &denied)
            .args(["restore", &item, "--to", destination.to_str().unwrap()])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "{} was not refused",
            destination.display()
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("law: denied-prefix"),
            "{}: {}",
            destination.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(
        std::fs::read_dir(&denied).unwrap().next().is_none(),
        "nothing landed under the denied prefix"
    );
}

/// Q5: `/tmp` too — the review noted its survival was accidental.
#[test]
fn q5_tmp_cannot_be_evaded_by_dot_dot() {
    let vault = TestVault::new("q5-tmp");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    let tmp = common::temp_root();
    let mut evasive = tmp.clone();
    evasive.push("..");
    evasive.push(tmp.file_name().unwrap());
    evasive.push("qshelf-q5.txt");
    for destination in [
        tmp.join("qshelf-q5.txt"),
        tmp.join("sub/../qshelf-q5.txt"),
        evasive,
    ] {
        let out = vault.run(["restore", &item, "--to", destination.to_str().unwrap()]);
        assert_eq!(out.code, 2, "{} was not refused", destination.display());
        assert!(out.stderr.contains("law: not-in-tmp"), "{}", out.stderr);
        assert!(!destination.exists());
    }
}

// ---------------------------------------------------------------- Q7 --------

/// Q7: an identity carrying a newline used to inject a manifest field, and the
/// first-occurrence rule made the injected one win — so `restore` targeted the
/// attacker's path.
#[test]
fn q7_a_hostile_identity_cannot_inject_a_manifest_field_or_split_a_row() {
    let vault = TestVault::new("q7-inject");
    let redirect = vault.work.join("redirected.txt");
    let hostile = format!("lane\n- original path: {}\n- by: x", redirect.display());

    vault.write("a.txt", "must go home, not elsewhere");
    vault
        .run(["put", "a.txt", "--reason", "x", "--by", &hostile])
        .assert_ok();
    let item = vault.only_item("inbox");

    // Exactly one `original path:` line, and it is the real one.
    let manifest = vault.manifest("inbox", &item);
    assert_eq!(
        manifest
            .lines()
            .filter(|l| l.starts_with("- original path:"))
            .count(),
        1,
        "a field was injected:\n{manifest}"
    );
    assert!(
        manifest.contains(&vault.work.join("a.txt").display().to_string()),
        "{manifest}"
    );
    // One ledger row, not two.
    assert_eq!(vault.index_rows().len(), 1);

    // And the restore goes HOME, not to the injected path.
    vault.run(["restore", &item]).assert_ok();
    assert!(!redirect.exists(), "the injected path was written to");
    assert_eq!(
        std::fs::read_to_string(vault.work.join("a.txt")).unwrap(),
        "must go home, not elsewhere"
    );
}

/// Q7: a manifest that somehow carries two `original path:` lines is refused
/// rather than resolved by a rule an attacker can predict.
#[test]
fn q7_a_manifest_with_two_original_paths_is_refused() {
    let vault = TestVault::new("q7-dupe");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    let path = vault.item_dir("inbox", &item).join("MANIFEST.md");
    let text = std::fs::read_to_string(&path).unwrap();
    let doctored = text.replace(
        "- original path:",
        "- original path: /tmp/attacker-chosen\n- original path:",
    );
    std::fs::write(&path, doctored).unwrap();

    let out = vault.run(["restore", &item]);
    assert_ne!(out.code, 0);
    assert!(
        out.stderr.contains("more than one `original path:`"),
        "{}",
        out.stderr
    );
}

// ---------------------------------------------------------------- Q8 --------

/// Q8: a wedged backend is killed rather than pinning the lane after the
/// quarantine is already durably done.
#[test]
#[cfg(unix)]
fn q8_a_hung_warn_backend_does_not_pin_the_lane() {
    let vault = TestVault::new("q8-hang");
    std::fs::write(
        vault.root.join("config.toml"),
        "[warn]\nbackend = \"telefox\"\n\n[warn.telefox]\ncommand = \"sleep\"\ntarget = \"x\"\nargs = [\"300\"]\ntimeout_secs = \"1\"\n",
    )
    .unwrap();

    vault.write("a.txt", "x");
    let started = std::time::Instant::now();
    let out = vault.run(["put", "a.txt", "--reason", "the backend is wedged"]);
    let elapsed = started.elapsed();

    out.assert_ok();
    assert!(
        elapsed < std::time::Duration::from_secs(30),
        "the lane was pinned for {elapsed:?}"
    );
    assert!(
        out.stderr.contains("did not finish within 1s"),
        "{}",
        out.stderr
    );
    // And the quarantine itself completed.
    let item = vault.only_item("inbox");
    assert!(vault.payload_path("inbox", &item, "a.txt").exists());
}

// --------------------------------------------------------------- Q10 --------

/// Q10: `restore --to` records where the payload actually went, in the
/// manifest AND the ledger. Without this a legitimate alternative restore is
/// unauditable and a misdirected one untraceable.
#[test]
fn q10_restore_to_records_the_real_destination_durably() {
    let vault = TestVault::new("q10-where");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    let elsewhere = vault.work.join("elsewhere/landed.txt");
    std::fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
    vault
        .run(["restore", &item, "--to", elsewhere.to_str().unwrap()])
        .assert_ok();

    let manifest = vault.manifest("closed", &item);
    // Search the RESOLVED destination (platform canonical form — the
    // harness work path may carry a verbatim prefix on Windows), in the
    // manifest's escaped spelling (backslashes doubled; a no-op on Unix).
    let landed_dir = qshelf::platform::canonicalize(elsewhere.parent().unwrap()).unwrap();
    let needle = landed_dir
        .join("landed.txt")
        .display()
        .to_string()
        .replace('\\', "\\\\");
    assert!(
        manifest.contains(&needle),
        "the manifest must say where it went:\n{manifest}"
    );
    assert!(manifest.contains("- outcome: restored"), "{manifest}");
    assert!(
        vault.index().contains("restored to"),
        "the ledger must say so too:\n{}",
        vault.index()
    );
}

/// Q10: a crash between the payload deletion and the state move must reconcile
/// as `deleted`, never as `restored` — the manifest carries the approval that
/// says which happened.
#[test]
fn q10_an_interrupted_approved_deletion_reconciles_as_deleted() {
    let vault = TestVault::new("q10-reconcile");
    vault.write("a.txt", "goodbye");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    // Exactly the crash shape: outcome and approval recorded, payload gone,
    // item still in inbox because the process died before the move.
    let dir = vault.item_dir("inbox", &item);
    let manifest_path = dir.join("MANIFEST.md");
    let text = std::fs::read_to_string(&manifest_path).unwrap();
    std::fs::write(
        &manifest_path,
        text.replace(
            "- outcome: ",
            "- outcome: deleted with Michel's approval 2026-08-15",
        ) + "\n## Approval (recorded verbatim)\n\n> Michel approved this on 2026-08-15\n",
    )
    .unwrap();
    std::fs::remove_dir_all(dir.join("payload")).unwrap();

    let out = vault.run(["close", &item]);
    out.assert_ok();

    let manifest = vault.manifest("closed", &item);
    assert!(
        manifest.contains("deleted (reconciled"),
        "an approved deletion must not be recorded as a restore:\n{manifest}"
    );
    assert!(
        !manifest.contains("- outcome: restored"),
        "the falsehood must be gone:\n{manifest}"
    );
    assert!(
        vault.index_rows()[0].ends_with("· deleted"),
        "{:?}",
        vault.index_rows()
    );
}

// --------------------------------------------------------------- Q11 --------

/// Q11: twelve lanes, twelve rows. The schema race dropped five of twelve when
/// measured.
#[test]
fn q11_twelve_concurrent_lanes_land_twelve_ledger_rows() {
    const LANES: usize = 12;
    let vault = TestVault::new("q11-ledger");

    let children: Vec<_> = (0..LANES)
        .map(|n| {
            let name = format!("f{n}.txt");
            vault.write(&name, "x");
            vault
                .qshelf()
                .args(["put", &name, "--reason", "concurrent", "--task", "race"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("spawning a lane")
        })
        .collect();

    let mut stderrs = Vec::new();
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        stderrs.push(String::from_utf8_lossy(&out.stderr).into_owned());
    }

    assert_eq!(vault.items("inbox").len(), LANES, "items on disk");
    assert_eq!(vault.index_rows().len(), LANES, "INDEX.md rows");
    for stderr in &stderrs {
        assert!(
            !stderr.contains("derived ledger was not updated"),
            "a ledger write was dropped:\n{stderr}"
        );
    }

    let status = vault.run(["status"]);
    status.assert_ok();
    assert!(
        status
            .stdout
            .contains(&format!("index: {LANES} rows · in step with the manifests")),
        "{}",
        status.stdout
    );
}

// --------------------------------------------------------------- Q13 --------

/// Q13: the approval gate is friction plus an audit record. Every place that
/// describes it must say so, including the CLI's own help.
#[test]
fn q13_the_cli_help_does_not_overclaim_the_approval_gate() {
    let vault = TestVault::new("q13-help");
    let out = vault.run(["--help"]);
    out.assert_ok();
    let help = out.stdout.to_lowercase();
    assert!(
        help.contains("audit") || help.contains("friction"),
        "the help must describe the gate honestly:\n{}",
        out.stdout
    );

    let out = vault.run(["close", "--help"]);
    out.assert_ok();
    assert!(
        out.stdout.to_lowercase().contains("not authentication"),
        "close's help must say what the gate is not:\n{}",
        out.stdout
    );
}

/// A directory's shape, for asserting nothing changed.
fn snapshot(dir: &std::path::Path) -> Vec<(String, u32, u64)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let meta = entry.metadata().unwrap();
        out.push((
            entry.file_name().to_string_lossy().into_owned(),
            qshelf::platform::portable_mode_of(&meta).bits & 0o777,
            meta.len(),
        ));
    }
    out.sort();
    out
}
