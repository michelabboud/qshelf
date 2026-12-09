//! Regressions for the findings of the 2026-08-15 adversarial safety review.
//!
//! Each test is named for the defect it pins down. They are collected here
//! rather than scattered through the verb suites so that the review's findings
//! can be checked off against something executable.

mod common;

use common::TestVault;

/// Finding #6: `never-overwrite` was a `stat` followed by `rename(2)`, and
/// `rename` SILENTLY REPLACES its destination. The check is now an atomic
/// claim, so the guarantee no longer depends on winning a race.
#[test]
fn the_restore_destination_is_claimed_atomically_not_merely_checked() {
    let vault = TestVault::new("reg-claim");
    vault.write("a.txt", "the quarantined one");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    // Occupied destination: the refusal must fire, and the occupant survive.
    std::fs::write(vault.work.join("a.txt"), "the newcomer").unwrap();
    vault
        .run(["restore", &item])
        .assert_refused("never-overwrite");
    assert_eq!(
        std::fs::read_to_string(vault.work.join("a.txt")).unwrap(),
        "the newcomer"
    );

    // A directory payload takes the same path through claim(); an occupied
    // destination must refuse there too rather than being renamed over.
    vault.write("tree/inner.txt", "tree contents");
    vault
        .run(["put", "tree", "--reason", "x", "--dir"])
        .assert_ok();
    let tree_item = vault
        .items("inbox")
        .into_iter()
        .find(|i| i != &item)
        .expect("a second item");
    std::fs::create_dir_all(vault.work.join("tree")).unwrap();
    std::fs::write(vault.work.join("tree/regenerated.txt"), "new").unwrap();
    vault
        .run(["restore", &tree_item])
        .assert_refused("never-overwrite");
    assert!(vault.work.join("tree/regenerated.txt").exists());
}

/// Finding #7: the standing transcript exclusion was expressed as
/// `starts_with($HOME/.claude/projects)`, so it evaporated when HOME was unset
/// — which is how agents routinely run.
#[test]
fn the_transcript_law_holds_even_with_no_home_in_the_environment() {
    let vault = TestVault::new("reg-transcripts");
    let fake_store = vault.work.join("elsewhere/.claude/projects/some-project");
    std::fs::create_dir_all(&fake_store).unwrap();
    std::fs::write(fake_store.join("session.jsonl"), "{}").unwrap();

    let out = vault
        .qshelf()
        .env_remove("HOME")
        .args([
            "put",
            fake_store.join("session.jsonl").to_str().unwrap(),
            "--reason",
            "x",
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("law: no-transcripts"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(fake_store.join("session.jsonl").exists());
}

/// Finding #8: the location laws governed what could be taken in but not where
/// `restore --to` could hand it back.
///
/// **Replaced in the 2026-08-15 fix round.** The original version of this test
/// passed only already-canonical paths, so it proved `refuse_forbidden_locations`
/// was *called* and not that it could not be *evaded* — and two documented
/// bypasses (`..` and a symlinked parent) were green against it. The property
/// version lives in `tests/fix_round.rs::q5_*`, which passes hostile paths.
/// This one is kept as the control it always was, and says so.
#[test]
fn restore_to_obeys_the_location_laws_for_canonical_paths_control_only() {
    let vault = TestVault::new("reg-restore-to");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    let into_tmp = common::temp_root().join("qshelf-should-never-land-here");
    vault
        .run(["restore", &item, "--to", into_tmp.to_str().unwrap()])
        .assert_refused("not-in-tmp");
    assert!(!into_tmp.exists());

    let into_vault = vault.root.join("smuggled.txt");
    vault
        .run(["restore", &item, "--to", into_vault.to_str().unwrap()])
        .assert_refused("not-in-vault");
    assert!(!into_vault.exists());

    // The payload is untouched by either refusal.
    assert!(vault.payload_path("inbox", &item, "a.txt").exists());
}

/// Finding #9: `QSHELF_ROOT` was trusted absolutely, and the layout assertion
/// chmods the root to 0700 on EVERY invocation — including `status`. A typo
/// could therefore lock every user out of `/home`.
#[test]
fn a_root_that_is_not_a_vault_is_refused_before_anything_is_chmodded() {
    let vault = TestVault::new("reg-root");
    let not_a_vault = vault.work.join("someones-home");
    std::fs::create_dir_all(not_a_vault.join("Documents")).unwrap();
    std::fs::write(not_a_vault.join("notes.txt"), "unrelated").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&not_a_vault, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", &not_a_vault)
        .args(["status"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("law: vault-root-unsafe"));
    // Since the fix round the rule is a versioned sentinel, not a guess from
    // directory names — see tests/fix_round.rs::q1_*.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&not_a_vault)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755,
            "permissions must not have been changed"
        );
    }
    assert!(
        !not_a_vault.join("inbox").exists(),
        "nothing may be created"
    );
    assert!(not_a_vault.join("notes.txt").exists());
}

/// Finding #11: a non-UTF-8 name was recorded lossily, so the payload would
/// have been restored to a different path from the one it came from.
///
/// Linux-only: macOS filesystems reject invalid-UTF-8 names at creation
/// (EILSEQ), so the refusal is unreachable there — see tests/debts.rs.
#[cfg(target_os = "linux")]
#[test]
fn a_non_utf8_name_is_refused_rather_than_silently_renamed() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let vault = TestVault::new("reg-utf8");
    let name = OsStr::from_bytes(b"data\xE9.csv");
    let path = vault.work.join(name);
    std::fs::write(&path, "latin-1 named").unwrap();

    let out = vault
        .qshelf()
        .args([
            OsStr::new("put"),
            path.as_os_str(),
            OsStr::new("--reason"),
            OsStr::new("x"),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("law: name-must-be-utf8"));
    assert!(path.exists(), "the file must be left exactly where it is");
    assert!(vault.items("inbox").is_empty());
}

/// Finding #12: `Path::new("..").file_name()` is None, so `find_item` fell
/// back to the literal `..` — and `inbox/..` is a directory, which made the
/// vault root itself look like an item to every verb, including the deleting
/// one.
#[test]
fn dot_dot_is_not_an_item_name() {
    let vault = TestVault::new("reg-dotdot");
    vault.run(["status"]).assert_ok();

    for name in ["..", ".", "../..", ""] {
        let out = vault.run([
            "close",
            name,
            "--outcome",
            "deleted",
            "--approved",
            "Michel says so",
        ]);
        assert_ne!(out.code, 0, "`{name}` must not resolve to an item");
        assert!(
            out.stderr.contains("item-name-invalid") || out.stderr.contains("item-must-exist"),
            "`{name}`: {}",
            out.stderr
        );
    }
    assert!(vault.root.join("INDEX.md").exists());
    assert!(vault.root.join("inbox").is_dir());
}

/// Finding #14: `set_status` rewrote the trailing field of any line containing
/// the item name, including a hand-written note in the ledger.
#[test]
fn a_hand_written_ledger_note_is_not_rewritten_as_if_it_were_a_row() {
    let vault = TestVault::new("reg-ledger-note");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    let note = format!("note: I looked at · {item} · myself and it seemed fine · really");
    let mut ledger = std::fs::read_to_string(vault.root.join("INDEX.md")).unwrap();
    ledger.push_str(&note);
    ledger.push('\n');
    std::fs::write(vault.root.join("INDEX.md"), &ledger).unwrap();

    vault.run(["hold", &item]).assert_ok();

    let after = std::fs::read_to_string(vault.root.join("INDEX.md")).unwrap();
    assert!(after.contains(&note), "the note was rewritten:\n{after}");
    assert_eq!(vault.index_rows().len(), 1);
    assert!(vault.index_rows()[0].ends_with("· held"));
}

/// Finding #4: the payload was destroyed before the approval that authorised
/// it was written down.
#[test]
fn the_approval_is_on_disk_before_the_payload_is_destroyed() {
    let vault = TestVault::new("reg-approval-order");
    vault.write("a.txt", "goodbye");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    let attestation = "Michel approved this deletion on 2026-08-15";

    vault
        .run([
            "close",
            &item,
            "--outcome",
            "deleted",
            "--approved",
            attestation,
        ])
        .assert_ok();

    let manifest = vault.manifest("closed", &item);
    assert!(manifest.contains(attestation));
    // The state of the payload at deletion time is recorded, so an audit can
    // tell a clean deletion from one where the bytes had already drifted.
    assert!(
        manifest.contains("payload matched its manifest at deletion time"),
        "{manifest}"
    );
}
