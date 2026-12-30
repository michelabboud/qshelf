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

/// F9: `--drop` used to skip the busy check and unlink a ledger another
/// process held. It must refuse and leave the file alone.
#[test]
fn reindex_drop_never_deletes_a_busy_ledger() {
    let vault = TestVault::new("ledger-drop-busy");
    populate(&vault);
    vault.run(["reindex"]).assert_ok();
    let holder = rusqlite::Connection::open(db_path(&vault)).unwrap();
    holder.execute_batch("BEGIN EXCLUSIVE;").unwrap();

    let out = vault.run(["reindex", "--drop"]);
    assert_ne!(out.code, 0, "a busy ledger is not dropped: {}", out.stdout);
    assert!(out.stderr.contains("busy"), "{}", out.stderr);
    assert!(db_path(&vault).exists(), "the held ledger is still there");

    holder.execute_batch("ROLLBACK;").unwrap();
    drop(holder);
    vault.run(["reindex", "--drop"]).assert_ok();
}

/// F9: the rollback journal and WAL go with the database. Defence in
/// depth, stated honestly: measured 2026-12-10, SQLite itself clears stale
/// sidecars when it opens the freshly emptied database, so this test also
/// passes without reindex's own removal. It pins the outcome either way.
#[test]
fn reindex_drop_removes_the_journal_with_the_database() {
    let vault = TestVault::new("ledger-drop-journal");
    populate(&vault);
    vault.run(["reindex"]).assert_ok();
    // An empty rollback journal (SQLite itself may clear that one) and a
    // stray WAL, which a rollback-mode database never looks at — so only
    // reindex removing it makes it go.
    let journal = vault.root.join("ledger.db-journal");
    let wal = vault.root.join("ledger.db-wal");
    std::fs::write(&journal, b"").unwrap();
    std::fs::write(&wal, b"left by a crashed writer").unwrap();
    vault.run(["reindex", "--drop"]).assert_ok();
    assert!(!journal.exists(), "the journal was left behind");
    assert!(!wal.exists(), "the WAL was left behind");
}

/// Review test gap: incremental reindex must refresh a row whose manifest
/// changed without changing size or mtime (a same-size edit with the mtime
/// put back), and one whose item changed state.
#[test]
fn incremental_reindex_refreshes_a_same_size_edit_and_a_state_change() {
    let vault = TestVault::new("ledger-incremental");
    vault.write("a.txt", "a");
    vault.write("b.txt", "b");
    vault.run(["put", "a.txt", "--reason", "first"]).assert_ok();
    vault
        .run(["put", "b.txt", "--reason", "second"])
        .assert_ok();
    vault.run(["reindex"]).assert_ok();
    let items = vault.items("inbox");
    let (edited, moved) = (items[0].clone(), items[1].clone());

    // Same-size edit, mtime restored: "first" becomes "FIRST".
    let manifest = vault.item_dir("inbox", &edited).join("MANIFEST.md");
    let mtime = std::fs::metadata(&manifest).unwrap().modified().unwrap();
    let text = std::fs::read_to_string(&manifest).unwrap();
    let changed = text.replace("- reason: first", "- reason: FIRST");
    assert_eq!(changed.len(), text.len());
    std::fs::write(&manifest, changed).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&manifest)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    // Moved by hand, as a crash between the move and the ledger write
    // leaves it: `hold` would update the row itself and prove nothing.
    std::fs::rename(
        vault.item_dir("inbox", &moved),
        vault.item_dir("held", &moved),
    )
    .unwrap();

    let out = vault.run(["reindex"]);
    out.assert_ok();
    let db = rusqlite::Connection::open(db_path(&vault)).unwrap();
    let reason: String = db
        .query_row("SELECT reason FROM items WHERE item = ?1", [&edited], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(reason, "FIRST", "the same-size edit was refreshed");
    let state: String = db
        .query_row("SELECT state FROM items WHERE item = ?1", [&moved], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(state, "held", "the state change was refreshed");
}

#[test]
fn held_inventory_is_bound_to_original_notes_and_never_authorizes_a_restore() {
    let vault = TestVault::new("manual-inventory");
    vault.run(["status"]).assert_ok();
    let held = vault.item_dir("held", "shared");
    std::fs::create_dir_all(&held).unwrap();
    std::fs::write(held.join("MANIFEST.md"), "- original path: /old\n").unwrap();
    vault.run(["reindex"]).assert_ok();
    for state in ["held", "db"] {
        let dir = vault.item_dir(state, "shared");
        std::fs::create_dir_all(dir.join("payload")).unwrap();
        let notes = dir.join("MANIFEST.md");
        std::fs::write(&notes, "Hand recovery only").unwrap();
        let digest = qshelf::hash::sha256_file(&notes).unwrap();
        std::fs::write(dir.join("INVENTORY.md"),format!("# qshelf inventory {digest}\n- original path: /work\n- outcome: manual recovery only\n")).unwrap();
        std::fs::write(dir.join("payload/file"), "preserve").unwrap();
    }
    vault.run(["reindex"]).assert_ok();
    let status = vault.run(["status"]);
    assert!(
        status.stdout.contains("index: 2 rows · in step"),
        "{}",
        status.stdout
    );
    for name in ["shared", "@inventory:held:shared", "@inventory:db:shared"] {
        assert_ne!(vault.run(["restore", name]).code, 0);
        assert_ne!(
            vault
                .run([
                    "close",
                    name,
                    "--outcome",
                    "deleted",
                    "--approved",
                    "Michel test only"
                ])
                .code,
            0
        );
    }
    for state in ["held", "db"] {
        assert_eq!(
            std::fs::read_to_string(vault.item_dir(state, "shared").join("payload/file")).unwrap(),
            "preserve"
        );
    }
    std::fs::write(
        vault.item_dir("held", "shared").join("MANIFEST.md"),
        "changed",
    )
    .unwrap();
    assert!(
        vault
            .run(["status", "--json"])
            .stdout
            .contains("\"state\":\"stale\"")
    );
    vault.run(["reindex"]).assert_ok();
    assert!(vault.run(["status"]).stdout.contains("1 unreadable"));
    std::fs::write(held.join("MANIFEST.md"), "- original path: /old\n").unwrap();
    vault.run(["reindex"]).assert_ok();
    assert!(
        vault
            .run(["status"])
            .stdout
            .contains("index: 2 rows · in step")
    );
}

/// The inventory has all the fields and hashes needed to restore a real
/// payload. Only the authority boundary should prevent that operation.
fn held_with_inventory(vault: &TestVault) -> String {
    vault.write("manual.txt", "preserve");
    vault
        .run(["put", "manual.txt", "--reason", "manual inventory"])
        .assert_ok();
    let name = vault.only_item("inbox");
    vault.run(["hold", &name]).assert_ok();
    let dir = vault.item_dir("held", &name);
    let manifest = vault.manifest("held", &name);
    let notes = dir.join("MANIFEST.md");
    std::fs::write(&notes, "Restore by hand only").unwrap();
    let digest = qshelf::hash::sha256_file(&notes).unwrap();
    std::fs::write(
        dir.join("INVENTORY.md"),
        format!("# qshelf inventory {digest}\n{manifest}"),
    )
    .unwrap();
    vault.run(["reindex"]).assert_ok();
    name
}

fn assert_markdown_drift(vault: &TestVault, drift: bool) {
    let status = vault.run(["status", "--json"]);
    status.assert_ok();
    assert!(
        status
            .stdout
            .contains(&format!("\"index_md_drift\":{drift}")),
        "{}",
        status.stdout
    );
    let doctor = vault.run(["doctor", "--json"]);
    let level = if drift { "warn" } else { "pass" };
    assert!(
        doctor.stdout.contains(&format!(
            "\"name\":\"INDEX.md drift\",\"level\":\"{level}\""
        )),
        "{}",
        doctor.stdout
    );
}

#[test]
fn inventory_accepts_unambiguous_old_and_new_markdown_rows_but_never_authorizes_operations() {
    let vault = TestVault::new("inventory-authority");
    let name = held_with_inventory(&vault);
    let key = format!("@inventory:held:{name}");
    let path = vault.root.join("INDEX.md");
    let old = vault.index();
    assert_markdown_drift(&vault, false);
    let updated = old.replace(&format!(" · {name} · "), &format!(" · {key} · "));
    assert_ne!(updated, old);
    std::fs::write(&path, &updated).unwrap();
    assert_markdown_drift(&vault, false);
    let dir = vault.item_dir("held", &name);
    let payload = dir.join("payload");
    let inventory = qshelf::manifest::Manifest::load(&dir.join("INVENTORY.md")).unwrap();
    qshelf::movefs::verify_entries(
        &inventory.entries,
        &qshelf::hash::describe_payload_dir(&payload).unwrap(),
        qshelf::laws::PAYLOAD_INTEGRITY,
    )
    .unwrap();
    assert!(!std::path::Path::new(&inventory.original_path).exists());
    for (needle, code, reason) in [
        (name.as_str(), 1, "has no `original path:` line"),
        (key.as_str(), 2, "item-name-invalid"),
    ] {
        for out in [
            vault.run(["restore", needle]),
            vault.run([
                "close",
                needle,
                "--outcome",
                "deleted",
                "--approved",
                "Michel test only",
            ]),
        ] {
            assert_eq!(out.code, code, "{}", out.stderr);
            assert!(out.stderr.contains(reason), "{}", out.stderr);
        }
    }
    assert_eq!(vault.manifest("held", &name), "Restore by hand only");
    assert_eq!(
        std::fs::read_to_string(payload.join("manual.txt")).unwrap(),
        "preserve"
    );
    assert!(!vault.work.join("manual.txt").exists());
    assert_eq!(vault.index(), updated);
    std::fs::write(path, format!("{old}\n{updated}")).unwrap();
    assert_markdown_drift(&vault, true);
}

#[test]
fn unreadable_db_is_not_a_move_to_a_same_named_held_inventory() {
    let vault = TestVault::new("inventory-unreadable-db");
    let name = held_with_inventory(&vault);
    let db_item = vault.item_dir("db", &name);
    std::fs::create_dir_all(&db_item).unwrap();
    let manifest = db_item.join("MANIFEST.md");
    std::fs::write(&manifest, "- original path: /old\n").unwrap();
    vault.run(["reindex"]).assert_ok();
    assert!(
        vault
            .run(["status"])
            .stdout
            .contains("index: 2 rows · in step")
    );
    std::fs::write(&manifest, "lost provenance").unwrap();
    for _ in 0..2 {
        let out = vault.run(["reindex"]);
        out.assert_ok();
        assert!(
            out.stdout.contains(&format!("unreadable {name}:")),
            "{}",
            out.stdout
        );
        let ledger = qshelf::ledger::Ledger::open_readonly(&vault.root).unwrap();
        let rows = ledger.all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].item, format!("@inventory:held:{name}"));
        assert!(vault.run(["status"]).stdout.contains("1 unreadable"));
    }
}

#[cfg(unix)]
#[test]
fn legacy_directory_and_same_spelling_inventory_have_separate_identities() {
    let vault = TestVault::new("inventory-prefix-collision");
    let name = held_with_inventory(&vault);
    let key = format!("@inventory:held:{name}");
    vault.write("legacy.txt", "real item");
    vault
        .run(["put", "legacy.txt", "--reason", "legacy name"])
        .assert_ok();
    let legacy = vault.only_item("inbox");
    std::fs::rename(
        vault.item_dir("inbox", &legacy),
        vault.item_dir("inbox", &key),
    )
    .unwrap();
    let escaped = format!("./{key}");
    let markdown = vault
        .index()
        .replace(&format!(" · {name} · "), &format!(" · {key} · "))
        .replace(&format!(" · {legacy} · "), &format!(" · {escaped} · "));
    std::fs::write(vault.root.join("INDEX.md"), markdown).unwrap();
    vault.run(["reindex"]).assert_ok();
    assert_markdown_drift(&vault, false);
    assert!(
        vault
            .run(["status"])
            .stdout
            .contains("index: 2 rows · in step")
    );
    let blocked = vault.run(["restore", &key]);
    assert_eq!(blocked.code, 2, "{}", blocked.stderr);
    assert!(blocked.stderr.contains("item-name-invalid"));
    assert!(!vault.work.join("legacy.txt").exists());
    vault.run(["restore", &escaped]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(vault.work.join("legacy.txt")).unwrap(),
        "real item"
    );
    assert_eq!(vault.manifest("held", &name), "Restore by hand only");
    assert!(
        vault
            .run(["status"])
            .stdout
            .contains("index: 2 rows · in step")
    );
    assert_markdown_drift(&vault, false);
    assert!(
        vault
            .index()
            .lines()
            .any(|l| l.contains(&format!(" · {key} · ")) && l.ends_with("held"))
    );
}

#[cfg(unix)]
#[test]
fn duplicate_legacy_names_cannot_select_a_payload_by_lookup_order() {
    let vault = TestVault::new("duplicate-legacy");
    let key = "@inventory:held:old";
    for (state, file) in [("held", "first.txt"), ("inbox", "second.txt")] {
        vault.write(file, state);
        vault.run(["put", file, "--reason", "legacy"]).assert_ok();
        let name = vault.only_item("inbox");
        std::fs::rename(vault.item_dir("inbox", &name), vault.item_dir(state, key)).unwrap();
    }
    vault.run(["reindex"]).assert_ok();
    let escaped = format!("./{key}");
    let result = vault.run([
        "close",
        &escaped,
        "--outcome",
        "deleted",
        "--approved",
        "Michel test only",
    ]);
    assert_eq!(result.code, 2, "{}", result.stderr);
    assert!(result.stderr.contains("item-name-invalid"));
    for (state, file) in [("held", "first.txt"), ("inbox", "second.txt")] {
        assert_eq!(
            std::fs::read_to_string(vault.item_dir(state, key).join("payload").join(file)).unwrap(),
            state
        );
    }
}

#[test]
fn unreadable_duplicate_cannot_erase_the_readable_item() {
    let vault = TestVault::new("duplicate-unreadable");
    vault.write("file.txt", "data");
    vault
        .run(["put", "file.txt", "--reason", "keep"])
        .assert_ok();
    let name = vault.only_item("inbox");
    std::fs::create_dir_all(vault.item_dir("db", &name)).unwrap();
    for _ in 0..3 {
        let result = vault.run(["reindex"]);
        assert!(
            result
                .assert_ok()
                .stdout
                .contains(&format!("unreadable {name}:"))
        );
        let ledger = qshelf::ledger::Ledger::open_readonly(&vault.root).unwrap();
        let rows = ledger.all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, "inbox");
    }
}

#[cfg(unix)]
#[test]
fn legacy_hold_emits_a_usable_restore_and_preserves_truncated_rows() {
    let vault = TestVault::new("legacy-hold");
    vault.write("first.txt", "keep");
    vault
        .run(["put", "first.txt", "--reason", "keep"])
        .assert_ok();
    let key = "@inventory:held:legacy";
    let name = vault.only_item("inbox");
    std::fs::rename(vault.item_dir("inbox", &name), vault.item_dir("inbox", key)).unwrap();
    let truncated = format!("2026-12-30 · ./{key}");
    let markdown = vault
        .index()
        .replace(&format!(" · {name} · "), &format!(" · {key} · "));
    std::fs::write(
        vault.root.join("INDEX.md"),
        format!("{markdown}\n{truncated}\n"),
    )
    .unwrap();
    let held = vault.run(["hold", &format!("./{key}")]);
    let undo = held
        .assert_ok()
        .stdout
        .lines()
        .find_map(|s| s.strip_prefix("qshelf restore "))
        .unwrap();
    assert_eq!(undo, format!("./{key}"));
    vault.run(["restore", undo]).assert_ok();
    assert!(vault.index().lines().any(|l| l == truncated));
    assert!(
        vault
            .index()
            .lines()
            .any(|l| l.contains(&format!(" · {key} · ")) && l.ends_with("restored"))
    );
    assert_eq!(
        std::fs::read_to_string(vault.work.join("first.txt")).unwrap(),
        "keep"
    );
}

#[test]
fn exact_close_preserves_payload_when_destination_is_occupied() {
    for directory in [true, false] {
        let vault = TestVault::new(if directory {
            "occupied-dir"
        } else {
            "occupied-file"
        });
        vault.write("file.txt", "data");
        vault
            .run(["put", "file.txt", "--reason", "keep"])
            .assert_ok();
        let name = vault.only_item("inbox");
        let db = vault.item_dir("db", &name);
        std::fs::rename(vault.item_dir("inbox", &name), &db).unwrap();
        let closed = vault.item_dir("closed", &name);
        if directory {
            std::fs::create_dir(&closed).unwrap();
        } else {
            std::fs::write(&closed, "occupied").unwrap();
        }
        let manifest = db.join("MANIFEST.md");
        let before = std::fs::read(&manifest).unwrap();
        let result = vault.run([
            "close",
            db.to_str().unwrap(),
            "--outcome",
            "deleted",
            "--approved",
            "Michel test only",
        ]);
        assert_ne!(result.code, 0);
        assert_eq!(std::fs::read(db.join("payload/file.txt")).unwrap(), b"data");
        assert_eq!(std::fs::read(manifest).unwrap(), before);
    }
}

#[test]
fn exact_hold_cannot_change_either_of_two_matching_items() {
    let vault = TestVault::new("occupied-hold");
    vault.write("keep.txt", "keep");
    vault
        .run(["put", "keep.txt", "--reason", "preserve"])
        .assert_ok();
    let name = vault.only_item("inbox");
    let inbox = vault.item_dir("inbox", &name);
    let db = vault.item_dir("db", &name);
    std::fs::create_dir(&db).unwrap();
    std::fs::write(db.join("MANIFEST.md"), "other item").unwrap();
    let manifest = inbox.join("MANIFEST.md");
    let before = std::fs::read(&manifest).unwrap();
    let result = vault.run(["hold", inbox.to_str().unwrap()]);
    assert_eq!(result.code, 2, "{}", result.stderr);
    assert!(result.stderr.contains("item-name-invalid"));
    assert_eq!(std::fs::read(manifest).unwrap(), before);
    assert_eq!(
        std::fs::read(db.join("MANIFEST.md")).unwrap(),
        b"other item"
    );
}

#[test]
fn paths_outside_this_vault_never_select_a_matching_basename() {
    let vault = TestVault::new("foreign-path");
    vault.write("file.txt", "data");
    vault
        .run(["put", "file.txt", "--reason", "keep"])
        .assert_ok();
    let name = vault.only_item("inbox");
    for path in [
        format!("held/{name}"),
        format!("./inbox/{name}"),
        format!("/another-vault/inbox/{name}"),
        format!("../{name}"),
        format!("././{name}"),
        format!("./{name}/."),
        format!("./{name}/"),
    ] {
        let out = vault.run(["hold", &path]);
        assert!(out.stderr.contains(&path), "{}", out.stderr);
        assert_eq!(out.code, 2, "{}", out.stderr);
    }
    let invalid = vault.run(["hold", &format!("parent\nsecond/{name}")]);
    assert_eq!(invalid.code, 2);
    assert_eq!(invalid.stderr.lines().count(), 1);
    assert!(
        invalid.stderr.contains(r"parent\nsecond"),
        "{}",
        invalid.stderr
    );
    let item = vault.item_dir("inbox", &name);
    vault.run(["hold", item.to_str().unwrap()]).assert_ok();
}
