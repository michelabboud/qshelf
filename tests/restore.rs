//! `qshelf restore` — putting things back, and the refusals that protect
//! whatever moved in while the original was away.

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
fn a_restored_file_returns_byte_identical_and_the_item_closes() {
    let vault = TestVault::new("restore-happy");
    let contents = "TOKEN=restore-me";
    let item = quarantine_one(&vault, ".env", contents);

    let out = vault.run(["restore", &item]);
    out.assert_ok().assert_never_leaks(contents);

    let restored = vault.work.join(".env");
    assert_eq!(std::fs::read_to_string(&restored).unwrap(), contents);
    // The printed landing path is the RESOLVED destination: on macOS the
    // harness work dir sits under /var/folders, and resolving it yields the
    // /private/var… spelling. Compare canonical to canonical.
    let resolved = qshelf::platform::canonicalize(&restored).unwrap();
    assert_eq!(out.last_stdout_line(), resolved.display().to_string());

    // The item moved to closed/, its manifest survived, its payload did not.
    assert!(vault.items("inbox").is_empty());
    assert_eq!(vault.only_item("closed"), item);
    let manifest = vault.manifest("closed", &item);
    assert!(manifest.contains("- outcome: restored 2"), "{manifest}");
    assert!(
        !vault.item_dir("closed", &item).join("payload").exists(),
        "the payload directory moves out with the file"
    );

    // The ledger says restored.
    assert!(
        vault.index_rows()[0].ends_with("· restored"),
        "{:?}",
        vault.index_rows()
    );
}

#[test]
fn restore_never_overwrites_something_that_appeared_meanwhile() {
    let vault = TestVault::new("restore-occupied");
    let item = quarantine_one(&vault, ".env", "the original");

    // Someone regenerated the file while it was quarantined.
    std::fs::write(vault.work.join(".env"), "the replacement").unwrap();

    vault
        .run(["restore", &item])
        .assert_refused("never-overwrite");

    // Nothing was touched: the replacement stands, the payload is intact, the
    // item is still in the inbox.
    assert_eq!(
        std::fs::read_to_string(vault.work.join(".env")).unwrap(),
        "the replacement"
    );
    assert_eq!(
        std::fs::read_to_string(vault.payload_path("inbox", &item, ".env")).unwrap(),
        "the original"
    );
    assert_eq!(vault.only_item("inbox"), item);

    // --to is the documented way out, and it works.
    let alt = vault.work.join(".env.from-quarantine");
    vault
        .run(["restore", &item, "--to", alt.to_str().unwrap()])
        .assert_ok();
    assert_eq!(std::fs::read_to_string(&alt).unwrap(), "the original");
    assert_eq!(
        std::fs::read_to_string(vault.work.join(".env")).unwrap(),
        "the replacement"
    );
}

#[test]
fn a_tampered_payload_fails_verification_instead_of_being_restored() {
    let vault = TestVault::new("restore-tamper");
    let item = quarantine_one(&vault, "data.bin", "the original bytes");

    // Corruption, or an edit in the vault — either way the payload is no
    // longer provably the thing that was taken.
    std::fs::write(
        vault.payload_path("inbox", &item, "data.bin"),
        "different bytes!!",
    )
    .unwrap();

    vault
        .run(["restore", &item])
        .assert_integrity("payload-integrity");

    // The tool refused to put unverified bytes back where the original was.
    assert!(!vault.work.join("data.bin").exists());
    assert_eq!(vault.only_item("inbox"), item, "the item stays put");
}

#[test]
fn a_directory_payload_is_verified_entry_by_entry_and_restored_whole() {
    let vault = TestVault::new("restore-tree");
    vault.write("tree/a.txt", "aaa");
    vault.write("tree/nested/b.txt", "bbb");
    vault
        .run(["put", "tree", "--reason", "whole tree", "--dir"])
        .assert_ok();
    let item = vault.only_item("inbox");

    vault.run(["restore", &item]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(vault.work.join("tree/nested/b.txt")).unwrap(),
        "bbb"
    );
    assert_eq!(vault.only_item("closed"), item);
}

#[test]
fn restoring_something_that_is_not_there_refuses_by_name() {
    let vault = TestVault::new("restore-missing");
    vault
        .run(["restore", "2026-01-01_nothing_here_01"])
        .assert_refused("item-must-exist");
}

#[test]
fn a_closed_item_has_nothing_left_to_restore() {
    let vault = TestVault::new("restore-closed");
    let item = quarantine_one(&vault, "a.txt", "x");
    vault.run(["restore", &item]).assert_ok();
    vault.run(["restore", &item]).assert_refused("item-state");
}

#[test]
fn a_held_item_can_still_be_restored() {
    let vault = TestVault::new("restore-held");
    let item = quarantine_one(&vault, "a.txt", "held then wanted");
    vault.run(["hold", &item]).assert_ok();
    assert_eq!(vault.only_item("held"), item);

    vault.run(["restore", &item]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(vault.work.join("a.txt")).unwrap(),
        "held then wanted"
    );
    assert_eq!(vault.only_item("closed"), item);
}

#[test]
fn restoring_into_a_directory_that_no_longer_exists_refuses_with_advice() {
    let vault = TestVault::new("restore-noparent");
    vault.write("gone/a.txt", "x");
    vault
        .run(["put", "gone/a.txt", "--reason", "x"])
        .assert_ok();
    let item = vault.only_item("inbox");
    std::fs::remove_dir_all(vault.work.join("gone")).unwrap();

    let out = vault.run(["restore", &item]);
    out.assert_refused("never-overwrite");
    assert!(
        out.stderr.contains("--to"),
        "the refusal must offer a way forward"
    );
}

#[test]
fn dry_run_verifies_without_moving_anything() {
    let vault = TestVault::new("restore-dry-run");
    vault.write("a.txt", "come back soon");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    let origin = vault.work.join("a.txt");
    assert!(!origin.exists());

    let out = vault.run(["restore", &item, "--dry-run"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("dry-run") && out.stdout.contains("nothing was moved"),
        "the dry run must say what it did not do:\n{}",
        out.stdout
    );
    assert!(!origin.exists(), "a dry run must not restore the file");
    assert_eq!(vault.only_item("inbox"), item, "the item must stay put");
    assert!(
        vault.payload_path("inbox", &item, "a.txt").exists(),
        "the payload must stay in the vault"
    );

    // And the real restore still works afterwards.
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(std::fs::read_to_string(&origin).unwrap(), "come back soon");
}

#[test]
fn dry_run_refuses_a_tampered_payload_like_a_real_restore() {
    let vault = TestVault::new("restore-dry-run-tamper");
    vault.write("a.txt", "precious");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    std::fs::write(vault.payload_path("inbox", &item, "a.txt"), "tampered").unwrap();

    vault
        .run(["restore", &item, "--dry-run"])
        .assert_integrity("payload-integrity");
    assert_eq!(vault.only_item("inbox"), item);
}

#[test]
fn dry_run_refuses_an_occupied_destination() {
    let vault = TestVault::new("restore-dry-run-occupied");
    vault.write("a.txt", "the original");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    // Something new now sits at the destination.
    vault.write("a.txt", "someone else's new file");

    vault
        .run(["restore", &item, "--dry-run"])
        .assert_refused("never-overwrite");
    assert_eq!(vault.only_item("inbox"), item);
}
