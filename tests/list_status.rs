//! `qshelf list`, `qshelf status`, `qshelf laws`, and the vault-layout
//! assertion that runs on every invocation.

mod common;

use common::TestVault;

#[test]
fn status_creates_the_layout_on_a_cold_vault_and_touches_nothing_else() {
    let vault = TestVault::new("status-cold");
    let out = vault.run(["status"]);
    out.assert_ok();

    for dir in ["inbox", "held", "closed", "db"] {
        assert!(vault.root.join(dir).is_dir(), "{dir} was not created");
    }
    assert!(vault.root.join("README.md").is_file());
    assert!(vault.root.join("INDEX.md").is_file());
    assert!(out.stdout.contains("nothing is set aside"));
    // Plain output under NO_COLOR — no escapes anywhere.
    assert!(
        !out.stdout.contains('\u{1b}'),
        "NO_COLOR output must be plain"
    );
}

#[test]
fn an_existing_readme_and_ledger_are_never_rewritten() {
    let vault = TestVault::new("status-preserve");
    std::fs::create_dir_all(&vault.root).unwrap();
    std::fs::write(vault.root.join("README.md"), "# my own notes\nkeep me\n").unwrap();
    std::fs::write(
        vault.root.join("INDEX.md"),
        "# Quarantine ledger\nhand-written history\n",
    )
    .unwrap();

    vault.run(["status"]).assert_ok();

    assert_eq!(
        std::fs::read_to_string(vault.root.join("README.md")).unwrap(),
        "# my own notes\nkeep me\n"
    );
    assert!(vault.index().contains("hand-written history"));

    // A later put appends to the operator's ledger rather than replacing it.
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    assert!(vault.index().contains("hand-written history"));
    assert_eq!(vault.index_rows().len(), 1);
}

#[test]
#[cfg(unix)]
fn a_loose_vault_is_tightened_to_owner_only_with_a_warning() {
    use std::os::unix::fs::PermissionsExt;

    let vault = TestVault::new("status-tighten");
    std::fs::create_dir_all(vault.root.join("inbox")).unwrap();
    std::fs::set_permissions(&vault.root, std::fs::Permissions::from_mode(0o755)).unwrap();

    let out = vault.run(["status"]);
    out.assert_ok();
    assert!(
        out.stderr.contains("tightened") && out.stderr.contains("0700"),
        "the operator must be told: {}",
        out.stderr
    );
    assert_eq!(
        std::fs::metadata(&vault.root).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[test]
fn status_and_list_show_what_is_set_aside_without_showing_its_contents() {
    let vault = TestVault::new("list-populated");
    let secret = "PASSWORD=hunter2";
    vault.write(".env", secret);
    vault.write("keep.txt", "another one");
    vault
        .run([
            "put",
            ".env",
            "--reason",
            "doubtful provenance",
            "--task",
            "audit",
        ])
        .assert_ok();
    vault
        .run([
            "put",
            "keep.txt",
            "--reason",
            "still deciding",
            "--task",
            "audit",
        ])
        .assert_ok();
    let held = vault.items("inbox")[1].clone();
    vault.run(["hold", &held]).assert_ok();

    let list = vault.run(["list"]);
    list.assert_ok().assert_never_leaks(secret);
    assert!(list.stdout.contains("inbox — 1 item"), "{}", list.stdout);
    assert!(list.stdout.contains("doubtful provenance"));
    assert!(
        !list.stdout.contains("still deciding"),
        "held items are not in inbox"
    );

    let held_list = vault.run(["list", "--held"]);
    held_list.assert_ok();
    assert!(
        held_list.stdout.contains("still deciding"),
        "{}",
        held_list.stdout
    );

    let status = vault.run(["status"]);
    status.assert_ok().assert_never_leaks(secret);
    assert!(status.stdout.contains("oldest in inbox"));
    assert!(
        status.stdout.contains("ledger: 2 rows"),
        "{}",
        status.stdout
    );
}

#[test]
fn an_unreadable_manifest_is_shown_loudly_rather_than_hidden() {
    let vault = TestVault::new("list-broken");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    std::fs::write(
        vault.item_dir("inbox", &item).join("MANIFEST.md"),
        "corrupted",
    )
    .unwrap();

    let out = vault.run(["list"]);
    out.assert_ok();
    assert!(out.stdout.contains(&item), "the item must still be listed");
    assert!(
        out.stdout.contains("manifest is unreadable"),
        "the damage must be visible: {}",
        out.stdout
    );
}

#[test]
fn the_laws_verb_works_without_a_usable_vault() {
    let vault = TestVault::new("laws");
    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", vault.work.join("qshelf-cannot-exist"))
        .args(["laws"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    for law in [
        "not-in-tmp",
        "never-overwrite",
        "deletion-needs-approval",
        "no-symlinks",
    ] {
        assert!(
            stdout.contains(law),
            "`{law}` missing from the laws listing"
        );
    }
}

#[test]
fn an_unusable_vault_root_fails_cleanly_rather_than_panicking() {
    let vault = TestVault::new("bad-root");
    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", "relative/path")
        .args(["status"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("absolute path"));
}

#[test]
fn list_json_on_an_empty_vault_is_still_one_json_object() {
    let vault = TestVault::new("list-json-empty");
    let out = vault.run(["list", "--json"]);
    out.assert_ok();
    let body = out.stdout.trim();
    assert!(body.starts_with('{') && body.ends_with('}'), "{body}");
    assert!(body.contains("\"state\":\"inbox\""), "{body}");
    assert!(body.contains("\"items\":[]"), "{body}");
    assert_eq!(out.stdout.lines().count(), 1, "one line, not a page");
}

#[test]
fn list_json_carries_the_fields_and_escapes_them() {
    let vault = TestVault::new("list-json");
    vault.write("a.txt", "hello");
    vault
        .run(["put", "a.txt", "--reason", "say \"hi\"\nthen tidy up"])
        .assert_ok();
    let item = vault.only_item("inbox");

    let out = vault.run(["list", "--json"]);
    out.assert_ok();
    assert_eq!(out.stdout.lines().count(), 1, "one line:\n{}", out.stdout);
    assert!(
        out.stdout.contains(&format!("\"item\":\"{item}\"")),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("\"payload_bytes\":5"), "{}", out.stdout);
    assert!(out.stdout.contains("\"manifest\":\"ok\""), "{}", out.stdout);
    // The quote and the newline in the reason arrive escaped, so a parser —
    // not a human squinting at columns — is the way in.
    assert!(
        out.stdout.contains("say \\\"hi\\\""),
        "quotes must be escaped:\n{}",
        out.stdout
    );
    assert!(
        !out.stdout.contains("\"reason\":\"say \""),
        "an unescaped quote would break the object:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("\"index_stale\":false"),
        "a fresh put keeps the index in step:\n{}",
        out.stdout
    );
}

#[test]
fn status_json_summarizes_the_vault_as_numbers() {
    let vault = TestVault::new("status-json");
    vault.write("a.txt", "hello");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();

    let out = vault.run(["status", "--json"]);
    out.assert_ok();
    assert_eq!(out.stdout.lines().count(), 1, "one line:\n{}", out.stdout);
    assert!(out.stdout.contains("\"total_items\":1"), "{}", out.stdout);
    // Status bytes count whole item directories (manifest included), exactly
    // as the human page does — so the number is present, numeric, and more
    // than the 5 payload bytes.
    assert!(
        out.stdout.contains("\"total_bytes\":") && !out.stdout.contains("\"total_bytes\":5"),
        "{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("\"inbox\":{\"items\":1"),
        "{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("\"index\":{\"state\":\"in-step\""),
        "{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("\"oldest_inbox\":{\"item\":"),
        "{}",
        out.stdout
    );
}

#[test]
fn status_names_unreadable_manifests_not_endless_stale() {
    let vault = TestVault::new("status-unreadable");
    vault.write("a.txt", "hello");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    // Corrupt the manifest, then reindex: the row vanishes and cannot come
    // back until the manifest is repaired. Status must say that, not loop
    // forever on "run reindex".
    std::fs::write(
        vault.item_dir("inbox", &item).join("MANIFEST.md"),
        "not a manifest\n",
    )
    .unwrap();
    vault.run(["reindex"]).assert_ok();

    let out = vault.run(["status"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("unreadable manifest") && out.stdout.contains("cannot be indexed"),
        "status must name the real cause:\n{}",
        out.stdout
    );

    let out = vault.run(["status", "--json"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("\"unreadable_manifests\":1"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("\"state\":\"stale\""), "{}", out.stdout);
}

#[test]
fn status_disk_lists_largest_items_first() {
    let vault = TestVault::new("status-disk");
    vault.write("small.txt", "tiny");
    vault
        .run(["put", "small.txt", "--reason", "x", "--task", "small"])
        .assert_ok();
    let big = "b".repeat(50_000);
    vault.write("big.txt", &big);
    vault
        .run(["put", "big.txt", "--reason", "x", "--task", "big"])
        .assert_ok();

    let out = vault.run(["status", "--disk"]);
    out.assert_ok();
    assert!(out.stdout.contains("largest items:"), "{}", out.stdout);
    // Search only the breakdown: the "oldest in inbox" line names the small
    // item earlier in the page, which would win a whole-output find.
    let section = &out.stdout[out.stdout.find("largest items:").unwrap()..];
    let big_pos = section.find("_big_").expect("big item listed");
    let small_pos = section.find("_small_").expect("small item listed");
    assert!(big_pos < small_pos, "largest first:\n{}", out.stdout);

    let out = vault.run(["status", "--disk", "--json"]);
    out.assert_ok();
    assert!(out.stdout.contains("\"largest\":["), "{}", out.stdout);
    assert!(out.stdout.contains("_big_"), "{}", out.stdout);

    // Without --disk the breakdown stays off the page.
    let out = vault.run(["status"]);
    out.assert_ok();
    assert!(!out.stdout.contains("largest items:"), "{}", out.stdout);
}

#[test]
fn an_unreadable_manifest_in_closed_does_not_claim_a_payload_that_is_gone() {
    let vault = TestVault::new("list-closed-broken");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(vault.only_item("closed"), item);
    std::fs::write(
        vault.item_dir("closed", &item).join("MANIFEST.md"),
        "corrupted",
    )
    .unwrap();

    let out = vault.run(["list", "--closed"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("manifest is unreadable"),
        "{}",
        out.stdout
    );
    assert!(
        !out.stdout.contains("payload is still here"),
        "the payload was restored — claiming it is still here sends the operator looking for nothing:\n{}",
        out.stdout
    );
    assert!(out.stdout.contains("nothing remains"), "{}", out.stdout);

    let out = vault.run(["report", "--since", "2000-01-01"]);
    out.assert_ok();
    assert!(
        !out.stdout.contains("payload is still"),
        "report must not claim the payload either:\n{}",
        out.stdout
    );
    assert!(out.stdout.contains("nothing remains"), "{}", out.stdout);
}

#[test]
fn an_unreadable_manifest_with_its_payload_still_says_so() {
    let vault = TestVault::new("list-inbox-broken-payload");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    std::fs::write(
        vault.item_dir("inbox", &item).join("MANIFEST.md"),
        "corrupted",
    )
    .unwrap();
    let out = vault.run(["list"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("payload is still here"),
        "{}",
        out.stdout
    );
}

#[test]
fn read_only_verbs_never_write_the_derived_ledger() {
    let vault = TestVault::new("ledger-readonly");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    // A ledger file the read-only verbs must leave exactly as they found
    // it: empty (schema version 0). Opening it writable would create the
    // schema in it — and tighten its mode.
    let ledger = vault.root.join("ledger.db");
    let _ = std::fs::remove_file(&ledger);
    std::fs::write(&ledger, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&ledger, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    for args in [
        vec!["status"],
        vec!["status", "--json"],
        vec!["list"],
        vec!["list", "--json"],
    ] {
        vault.run(&args).assert_ok();
    }
    let out = vault.run(["query"]);
    assert_eq!(out.code, 1, "{}", out.stderr);
    assert!(out.stderr.contains("qshelf reindex"), "{}", out.stderr);

    assert_eq!(
        std::fs::metadata(&ledger).unwrap().len(),
        0,
        "status, list and query must not create a schema in the ledger"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&ledger).unwrap().permissions().mode() & 0o777,
            0o640,
            "read-only verbs must not re-permission the ledger"
        );
    }
}

#[test]
#[cfg(unix)]
fn sizes_count_a_hard_link_once_and_name_unreadable_entries() {
    use std::os::unix::fs::PermissionsExt;
    let vault = TestVault::new("size-honest");
    let dir = vault.work.join("tree");
    std::fs::create_dir_all(dir.join("locked")).unwrap();
    std::fs::write(dir.join("big.bin"), vec![7u8; 1000]).unwrap();
    std::fs::hard_link(dir.join("big.bin"), dir.join("same.bin")).unwrap();
    std::fs::write(dir.join("locked").join("hidden.bin"), vec![1u8; 500]).unwrap();
    vault
        .run(["put", "tree", "--dir", "--reason", "sizes"])
        .assert_ok();
    let item = vault.only_item("inbox");

    let out = vault.run(["list", "--json"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("\"payload_bytes\":1500"),
        "two links to one 1000-byte file are 1000 bytes, plus 500:\n{}",
        out.stdout
    );

    let locked = vault
        .item_dir("inbox", &item)
        .join("payload")
        .join("tree")
        .join("locked");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&locked).is_ok() {
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        eprintln!("SKIPPED the unreadable half: running with privileges that read a 000 directory");
        return;
    }
    let out = vault.run(["list"]);
    let status = vault.run(["status"]);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    out.assert_ok();
    assert!(
        out.stdout.contains("1 unreadable entry not counted"),
        "an unreadable subtree is named, not silently dropped:\n{}",
        out.stdout
    );
    status.assert_ok();
    assert!(
        status.stdout.contains("unreadable entry not counted"),
        "{}",
        status.stdout
    );
}
