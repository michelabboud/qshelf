//! `qshelf hold` and `qshelf close` — the deliberate keep, and the only verb
//! that destroys anything.

mod common;

use common::TestVault;

fn quarantine_one(vault: &TestVault, name: &str, contents: &str) -> String {
    vault.write(name, contents);
    vault
        .run(["put", name, "--reason", "set aside for the test"])
        .assert_ok();
    vault.only_item("inbox")
}

#[test]
fn hold_moves_the_item_and_records_the_outcome() {
    let vault = TestVault::new("hold-happy");
    let item = quarantine_one(&vault, "a.txt", "still uncertain");

    let out = vault.run(["hold", &item]);
    out.assert_ok();

    assert!(vault.items("inbox").is_empty());
    assert_eq!(vault.only_item("held"), item);
    assert!(vault.manifest("held", &item).contains("- outcome: held 2"));
    assert!(vault.index_rows()[0].ends_with("· held"));
    // Held is not a dead end: the way back is the last thing printed.
    assert_eq!(out.last_stdout_line(), format!("qshelf restore {item}"));
    assert!(vault.payload_path("held", &item, "a.txt").exists());
}

#[test]
fn holding_twice_is_refused_rather_than_silently_repeated() {
    let vault = TestVault::new("hold-twice");
    let item = quarantine_one(&vault, "a.txt", "x");
    vault.run(["hold", &item]).assert_ok();
    vault.run(["hold", &item]).assert_refused("item-state");
}

#[test]
fn close_refuses_to_delete_without_an_approval() {
    let vault = TestVault::new("close-noapproval");
    let item = quarantine_one(&vault, "a.txt", "precious");

    vault
        .run(["close", &item, "--outcome", "deleted"])
        .assert_refused("deletion-needs-approval");

    // Nothing was deleted, nothing moved.
    assert_eq!(vault.only_item("inbox"), item);
    assert_eq!(
        std::fs::read_to_string(vault.payload_path("inbox", &item, "a.txt")).unwrap(),
        "precious"
    );
}

#[test]
fn a_generic_approval_is_not_michels_approval() {
    let vault = TestVault::new("close-generic");
    let item = quarantine_one(&vault, "a.txt", "precious");

    for attempt in [
        "approved",
        "ok by the owner",
        "the user said yes",
        "   ",
        "michel",
    ] {
        let out = vault.run([
            "close",
            &item,
            "--outcome",
            "deleted",
            "--approved",
            attempt,
        ]);
        assert_eq!(out.code, 2, "`{attempt}` should not have been accepted");
        assert!(
            out.stderr.contains("approval-names-michel")
                || out.stderr.contains("deletion-needs-approval"),
            "`{attempt}` refused for the wrong reason: {}",
            out.stderr
        );
    }
    assert!(vault.payload_path("inbox", &item, "a.txt").exists());
}

#[test]
fn an_approved_close_deletes_the_payload_and_keeps_the_manifest_forever() {
    let vault = TestVault::new("close-approved");
    let item = quarantine_one(&vault, "a.txt", "goodbye");
    let attestation = "Michel approved deletion on 2026-08-15 in the war room";

    vault
        .run([
            "close",
            &item,
            "--outcome",
            "deleted",
            "--approved",
            attestation,
        ])
        .assert_ok()
        .assert_never_leaks("goodbye");

    assert!(vault.items("inbox").is_empty());
    assert_eq!(vault.only_item("closed"), item);
    assert!(
        !vault.item_dir("closed", &item).join("payload").exists(),
        "the payload must be gone"
    );

    let manifest = vault.manifest("closed", &item);
    assert!(
        manifest.contains("- outcome: deleted with Michel's approval 2"),
        "{manifest}"
    );
    assert!(
        manifest.contains(attestation),
        "the attestation must be recorded verbatim:\n{manifest}"
    );
    // The provenance of the deleted file survives it.
    assert!(manifest.contains("- sha256: "), "{manifest}");
    assert!(manifest.contains("- original path: "), "{manifest}");
    assert!(vault.index_rows()[0].ends_with("· deleted"));
}

#[test]
fn close_without_an_outcome_only_finishes_an_already_empty_item() {
    let vault = TestVault::new("close-plain");
    let item = quarantine_one(&vault, "a.txt", "still here");

    vault
        .run(["close", &item])
        .assert_refused("close-needs-empty-payload");
    assert_eq!(vault.only_item("inbox"), item);

    // Simulate the hand procedure's `mv` having put the file back already.
    let payload = vault.payload_path("inbox", &item, "a.txt");
    std::fs::rename(&payload, vault.work.join("a.txt")).unwrap();

    vault.run(["close", &item]).assert_ok();
    assert_eq!(vault.only_item("closed"), item);
    assert!(
        vault
            .manifest("closed", &item)
            .contains("payload already absent")
    );
    assert!(vault.index_rows()[0].ends_with("· restored"));
}

#[test]
fn an_unknown_outcome_word_is_refused() {
    let vault = TestVault::new("close-badoutcome");
    let item = quarantine_one(&vault, "a.txt", "x");
    let out = vault.run([
        "close",
        &item,
        "--outcome",
        "destroyed",
        "--approved",
        "Michel says so",
    ]);
    out.assert_refused("item-state");
    assert!(vault.payload_path("inbox", &item, "a.txt").exists());
}

#[test]
fn an_item_with_an_unreadable_manifest_is_never_deleted() {
    let vault = TestVault::new("close-nomanifest");
    let item = quarantine_one(&vault, "a.txt", "precious");
    // The manifest is the provenance; without it there is nothing to audit,
    // so the deletion must not proceed.
    std::fs::remove_file(vault.item_dir("inbox", &item).join("MANIFEST.md")).unwrap();

    let out = vault.run([
        "close",
        &item,
        "--outcome",
        "deleted",
        "--approved",
        "Michel approved this on 2026-08-15",
    ]);
    assert_ne!(out.code, 0, "a manifest-less item must not be deleted");
    assert!(
        vault.payload_path("inbox", &item, "a.txt").exists(),
        "the payload must survive"
    );
}

#[test]
fn a_symlink_planted_in_a_state_directory_is_not_an_item() {
    // is_dir() follows symlinks, so a link planted in inbox/ once looked like
    // an item — and `close --outcome deleted` would have followed it out of
    // the vault. Exploiting this needs write access to a 0700 vault, but the
    // tool should not depend on that for safety.
    let vault = TestVault::new("close-symlink");
    let outside = vault.work.join("precious-dir");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("keep.txt"), "must survive").unwrap();

    // Any invocation asserts the layout, so inbox/ exists to plant into.
    vault.run(["status"]).assert_ok();
    let planted = "2026-08-15_planted_link_01";
    std::os::unix::fs::symlink(&outside, vault.state_dir("inbox").join(planted)).unwrap();

    vault
        .run([
            "close",
            planted,
            "--outcome",
            "deleted",
            "--approved",
            "Michel approved this on 2026-08-15",
        ])
        .assert_refused("item-must-exist");

    assert!(
        outside.join("keep.txt").exists(),
        "the link's target must survive"
    );
    // And it is not listed as an item either.
    let out = vault.run(["list"]);
    out.assert_ok();
    assert!(!out.stdout.contains(planted), "{}", out.stdout);
}
