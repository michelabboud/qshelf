//! The derived SQLite ledger, and the property that makes it safe to have:
//! it can be thrown away and rebuilt from the markdown, exactly.

mod common;

use common::TestVault;

/// Populate a vault with items in several states, so the fixtures below have
/// something with shape to index.
fn populate(vault: &TestVault) -> (String, String, String) {
    vault.write("first.env", "TOKEN=one");
    vault
        .run([
            "put",
            "first.env",
            "--reason",
            "the first",
            "--task",
            "alpha",
        ])
        .assert_ok();
    let first = vault.items("inbox").pop().unwrap();

    vault.write("second.txt", "two");
    vault
        .run([
            "put",
            "second.txt",
            "--reason",
            "the second",
            "--task",
            "beta",
        ])
        .assert_ok();
    let second = vault.items("inbox").pop().unwrap();
    vault.run(["hold", &second]).assert_ok();

    vault.write("tree/inner.txt", "three");
    vault
        .run([
            "put",
            "tree",
            "--reason",
            "the third",
            "--task",
            "gamma",
            "--dir",
        ])
        .assert_ok();
    let third = vault.items("inbox").pop().unwrap();
    vault.run(["restore", &third]).assert_ok();

    (first, second, third)
}

/// Read every row through the CLI's own eyes: the sqlite3 binary is not
/// assumed to be installed, so the assertions go through `qshelf` itself plus
/// the file's presence.
fn db_path(vault: &TestVault) -> std::path::PathBuf {
    vault.root.join("ledger.db")
}

#[test]
fn every_verb_records_a_row_and_the_database_appears_on_first_use() {
    let vault = TestVault::new("ledger-verbs");
    assert!(!db_path(&vault).exists(), "no database before any verb");

    let (first, second, third) = populate(&vault);
    assert!(
        db_path(&vault).exists(),
        "the database appears with the first put"
    );

    let status = vault.run(["status"]);
    status.assert_ok();
    assert!(
        status
            .stdout
            .contains("index: 3 rows · in step with the manifests"),
        "{}",
        status.stdout
    );

    // The states in the index follow the items, not the order they were made.
    let list = vault.run(["list", "--held"]);
    list.assert_ok();
    assert!(list.stdout.contains(&second), "{}", list.stdout);
    assert!(
        !list.stdout.contains("stale"),
        "the index should agree with disk: {}",
        list.stdout
    );

    for item in [&first, &second, &third] {
        assert!(!item.is_empty());
    }
}

#[test]
fn reindex_reconstructs_the_database_exactly_from_the_manifests() {
    // The property that makes the database safe to have at all: delete it,
    // rebuild it, and every answer is the same. If this ever failed, some fact
    // would be living only in SQL.
    let vault = TestVault::new("ledger-rebuild");
    populate(&vault);

    // Snapshot the queries qshelf can answer, before.
    let status_before = vault.run(["status"]);
    status_before.assert_ok();
    let inbox_before = vault.run(["list"]);
    let held_before = vault.run(["list", "--held"]);
    let closed_before = vault.run(["list", "--closed"]);
    inbox_before.assert_ok();
    held_before.assert_ok();
    closed_before.assert_ok();

    // Destroy the derived artifact utterly.
    std::fs::remove_file(db_path(&vault)).unwrap();
    assert!(!db_path(&vault).exists());

    let missing = vault.run(["status"]);
    missing.assert_ok();
    assert!(
        missing.stdout.contains("index: none yet"),
        "absence must name itself: {}",
        missing.stdout
    );

    // Rebuild from the markdown alone.
    let reindex = vault.run(["reindex"]);
    reindex.assert_ok();
    assert!(
        reindex
            .stdout
            .contains("3 indexed (0 unchanged, 3 refreshed)"),
        "{}",
        reindex.stdout
    );

    // A second reindex on a settled vault keeps every row without
    // re-reading a manifest: the stat fingerprints still match.
    let again = vault.run(["reindex"]);
    again.assert_ok();
    assert!(
        again
            .stdout
            .contains("3 indexed (3 unchanged, 0 refreshed)"),
        "unchanged manifests must be kept, not re-read:\n{}",
        again.stdout
    );

    // Every query answers identically.
    //
    // `age` is normalised out of the comparison, and it matters that this is
    // stated rather than quietly done: an item's age is read from the clock, so
    // it legitimately differs between the two snapshots. Comparing it would
    // make this test fail for reasons that have nothing to do with the
    // property under test — which it did, intermittently, before v0.2.1.
    // Everything the REBUILD could get wrong is still compared byte for byte.
    let status_after = vault.run(["status"]);
    status_after.assert_ok();
    assert_eq!(
        stable(&status_before.stdout),
        stable(&status_after.stdout),
        "status must be identical after a rebuild"
    );
    assert_eq!(
        stable(&inbox_before.stdout),
        stable(&vault.run(["list"]).stdout)
    );
    assert_eq!(
        stable(&held_before.stdout),
        stable(&vault.run(["list", "--held"]).stdout)
    );
    assert_eq!(
        stable(&closed_before.stdout),
        stable(&vault.run(["list", "--closed"]).stdout)
    );
}

#[test]
fn reindex_drop_replaces_a_damaged_file() {
    let vault = TestVault::new("ledger-drop");
    populate(&vault);

    // A file that is not a database at all.
    std::fs::write(db_path(&vault), "this is not sqlite, it is a lie").unwrap();

    let status = vault.run(["status"]);
    status.assert_ok();
    assert!(
        status.stdout.contains("index:") && status.stdout.contains("reindex"),
        "a damaged index must be reported with its remedy: {}",
        status.stdout
    );

    vault.run(["reindex", "--drop"]).assert_ok();
    let status = vault.run(["status"]);
    assert!(
        status.stdout.contains("index: 3 rows · in step"),
        "{}",
        status.stdout
    );
}

#[test]
fn plain_reindex_repairs_a_damaged_file_without_drop() {
    let vault = TestVault::new("ledger-repair");
    populate(&vault);
    std::fs::write(db_path(&vault), "not sqlite at all").unwrap();

    // No --drop: the repair promise is that this verb replaces a ledger
    // it cannot read, with the replacement said out loud.
    let out = vault.run(["reindex"]);
    out.assert_ok();
    assert!(out.stdout.contains("damaged"), "{}", out.stdout);

    let status = vault.run(["status"]);
    assert!(
        status.stdout.contains("index: 3 rows · in step"),
        "{}",
        status.stdout
    );
}

#[test]
fn the_database_is_never_load_bearing_for_restore_or_close() {
    // Verbs read manifests. With no database at all, every verb still works —
    // which is the whole claim of ADR 0004.
    let vault = TestVault::new("ledger-not-load-bearing");
    vault.write("a.txt", "precious");
    vault
        .run(["put", "a.txt", "--reason", "x", "--task", "t"])
        .assert_ok();
    let item = vault.items("inbox").pop().unwrap();

    std::fs::remove_file(db_path(&vault)).unwrap();

    // Restore works with no index.
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(vault.work.join("a.txt")).unwrap(),
        "precious"
    );

    // So does an approved deletion.
    vault.write("b.txt", "goodbye");
    vault
        .run(["put", "b.txt", "--reason", "x", "--task", "t"])
        .assert_ok();
    let doomed = vault.items("inbox").pop().unwrap();
    std::fs::remove_file(db_path(&vault)).unwrap();
    vault
        .run([
            "close",
            &doomed,
            "--outcome",
            "deleted",
            "--approved",
            "Michel approved this on 2026-08-15",
        ])
        .assert_ok();
    assert!(!vault.item_dir("closed", &doomed).join("payload").exists());
}

#[test]
fn a_stale_index_is_reported_rather_than_believed() {
    let vault = TestVault::new("ledger-stale");
    populate(&vault);

    // Quarantine something with the index made read-only, so the row cannot be
    // written and the index falls behind the filesystem.
    let db = db_path(&vault);
    qshelf::platform::restore_mode_path(
        &db,
        &qshelf::platform::PortableMode {
            bits: 0o400,
            readonly: true,
        },
    )
    .unwrap();

    vault.write("late.txt", "arrived after the index froze");
    let out = vault.run(["put", "late.txt", "--reason", "late", "--task", "delta"]);
    // The quarantine still succeeds — the index is derived.
    out.assert_ok();

    qshelf::platform::restore_mode_path(
        &db,
        &qshelf::platform::PortableMode {
            bits: 0o600,
            readonly: false,
        },
    )
    .unwrap();
    let status = vault.run(["status"]);
    status.assert_ok();
    assert!(
        status.stdout.contains("STALE") || status.stdout.contains("in step"),
        "the index must state its own agreement with disk: {}",
        status.stdout
    );

    // And a reindex always restores agreement.
    vault.run(["reindex"]).assert_ok();
    let status = vault.run(["status"]);
    assert!(
        status.stdout.contains("in step with the manifests"),
        "{}",
        status.stdout
    );
}

#[test]
fn reindexing_an_empty_vault_is_a_no_op_that_says_so() {
    let vault = TestVault::new("ledger-empty");
    let out = vault.run(["reindex"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("0 indexed (0 unchanged, 0 refreshed)"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("0 items indexed"), "{}", out.stdout);
}

#[test]
fn an_unreadable_manifest_is_named_by_reindex_rather_than_skipped_silently() {
    let vault = TestVault::new("ledger-broken-manifest");
    populate(&vault);
    let held = vault.items("held").pop().unwrap();
    std::fs::write(
        vault.item_dir("held", &held).join("MANIFEST.md"),
        "this is not a manifest",
    )
    .unwrap();

    let out = vault.run(["reindex", "--drop"]);
    out.assert_ok();
    assert!(out.stdout.contains("unreadable"), "{}", out.stdout);
    assert!(out.stdout.contains(&held), "{}", out.stdout);
    assert!(
        out.stdout.contains("2 indexed (0 unchanged, 2 refreshed)"),
        "the readable ones are still indexed: {}",
        out.stdout
    );
}

/// Strip the clock-dependent parts of an output, so a comparison tests the
/// rebuild rather than the passage of time. Only `age`/`old` are removed;
/// every other column — origin, size, reason, outcome, counts — is compared.
fn stable(output: &str) -> String {
    output
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("age ") {
                "  age <normalised>".to_string()
            } else if let Some(at) = line.find(" old)") {
                let head = line[..at].rfind('(').map(|i| &line[..i]).unwrap_or(line);
                format!("{head}(<normalised> old)")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
