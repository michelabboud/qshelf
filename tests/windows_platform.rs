//! Windows-platform behaviour that the portable suite cannot express:
//! DACL owner-only access instead of mode bits, the `%TEMP%` spelling of
//! the temp law, NTFS-illegal names, and the PowerShell restore line.
//! Everything here is `#![cfg(windows)]` — on other OSes this file is an
//! empty test binary, which is exactly the point of per-OS coverage.

#![cfg(windows)]

mod common;

use common::TestVault;

#[test]
fn the_vault_is_owner_only_by_dacl_not_by_mode_bits() {
    let vault = TestVault::new("win-dacl");
    vault.run(["status"]).assert_ok();
    assert!(
        qshelf::platform::owner_only_ok(&vault.root).unwrap(),
        "the vault root DACL must grant the owner alone"
    );
    assert!(
        qshelf::platform::owner_only_ok(&vault.state_dir("inbox")).unwrap(),
        "state directories must be owner-only too"
    );
    for state in ["held", "closed"] {
        assert!(
            qshelf::platform::owner_only_ok(&vault.state_dir(state)).unwrap(),
            "{state} must be owner-only too"
        );
    }
}

#[test]
fn a_loose_vault_dacl_is_tightened_with_a_warning() {
    let vault = TestVault::new("win-tighten");
    // Loosen by hand (icacls is a test-only tool here; the product sets
    // DACLs through the OS crate, never a shell): grant the built-in
    // Users group read, which is exactly an allow ACE for a non-owner.
    let status = std::process::Command::new("icacls")
        .args([
            vault.root.as_os_str(),
            std::ffi::OsStr::new("/grant"),
            std::ffi::OsStr::new("*S-1-5-32-545:R"),
        ])
        .status()
        .expect("running icacls to loosen the fixture");
    assert!(status.success(), "icacls failed to loosen the fixture");
    assert!(
        !qshelf::platform::owner_only_ok(&vault.root).unwrap(),
        "the fixture must start loose"
    );
    let out = vault.run(["status"]);
    assert!(
        out.stderr.contains("tightened") && out.stderr.contains("0700"),
        "the tightening must be announced:\n{}",
        out.stderr
    );
    assert!(
        qshelf::platform::owner_only_ok(&vault.root).unwrap(),
        "status must have tightened the DACL back to the owner alone"
    );
}

#[test]
fn put_and_restore_round_trip_with_a_powershell_restore_line() {
    let vault = TestVault::new("win-round-trip");
    let target = vault.write("hello.txt", "windows bytes");
    vault
        .run(["put", "hello.txt", "--reason", "win test", "--task", "win"])
        .assert_ok();
    assert!(
        qshelf::platform::owner_only_ok(&vault.root.join("ledger.db")).unwrap(),
        "the ledger carries paths and reasons, so it is owner-only too"
    );
    let item = vault.only_item("inbox");
    assert!(vault.payload_path("inbox", &item, "hello.txt").exists());

    let manifest = vault.manifest("inbox", &item);
    assert!(
        manifest.contains("- restore: Move-Item -LiteralPath '"),
        "the binary-absent restore line must be PowerShell on Windows:\n{manifest}"
    );
    assert!(
        !manifest.contains("\\\\?\\"),
        "manifests must not carry verbatim prefixes:\n{manifest}"
    );

    vault.run(["restore", &item]).assert_ok();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "windows bytes");
}

#[test]
fn the_forced_cross_volume_copy_path_round_trips() {
    let vault = TestVault::new("win-exdev");
    vault.write("tree/a.txt", "aaa");
    vault.write("tree/sub/b.txt", "bbb");
    let out = vault
        .qshelf()
        .env("QSHELF_FORCE_EXDEV", "1")
        .args(["put", "tree", "--reason", "forced copy path", "--dir"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let item = vault.only_item("inbox");
    assert!(
        !vault.work.join("tree").exists(),
        "the original is removed only after the copy verifies"
    );
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(vault.work.join("tree/sub/b.txt")).unwrap(),
        "bbb"
    );
}

#[test]
fn an_occupied_restore_destination_is_never_overwritten() {
    let vault = TestVault::new("win-never-overwrite");
    vault.write("a.txt", "mine");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    vault.write("a.txt", "someone else's");
    vault
        .run(["restore", &item])
        .assert_refused("never-overwrite");
    assert_eq!(
        std::fs::read_to_string(vault.work.join("a.txt")).unwrap(),
        "someone else's"
    );
}

#[test]
fn a_trailing_dot_name_is_refused_rather_than_silently_renamed() {
    // The name qshelf is asked to judge is the spelling the operator
    // typed; NTFS strips a trailing dot at lookup, so the file found and
    // the legal name differ — the silent-rename the UTF-8 law exists to
    // refuse, in Windows spelling. The refusal is lexical by design.
    let vault = TestVault::new("win-illegal");
    vault.write("trailing.", "x");
    vault
        .run(["put", "trailing.", "--reason", "x"])
        .assert_refused("name-illegal-on-this-os");
}

#[test]
fn the_temp_dir_is_refused_by_the_temp_law() {
    let vault = TestVault::new("win-tmp");
    let probe = common::temp_root().join(format!("qshelf-win-probe-{}", std::process::id()));
    std::fs::write(&probe, "x").unwrap();
    vault
        .run(["put", &probe.to_string_lossy(), "--reason", "x"])
        .assert_refused("not-in-tmp");
    assert!(probe.exists());
    let _ = std::fs::remove_file(&probe);
}

#[test]
fn a_windows_legal_hostile_name_round_trips_and_quotes_in_powershell() {
    let vault = TestVault::new("win-hostile-legal");
    let target = vault.write("danger's file #1.txt", "x");
    vault
        .run(["put", "danger's file #1.txt", "--reason", "x"])
        .assert_ok();
    let item = vault.only_item("inbox");
    let manifest = vault.manifest("inbox", &item);
    assert!(
        manifest.contains("danger''s file #1.txt"),
        "the PowerShell restore line must double the apostrophe:\n{manifest}"
    );
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "x");
}

fn icacls(path: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("icacls")
        .arg(path)
        .args(args)
        .status()
        .expect("running icacls (test-only DACL tool)");
    assert!(
        status.success(),
        "icacls {args:?} failed on {}",
        path.display()
    );
}

/// Windows equivalent of q2 (`q2_an_unreadable_payload_also_refuses_the_deletion`):
/// a payload the owner cannot read cannot be shown to be what was approved,
/// so deletion is refused entirely. Deny Everyone read+traverse on the
/// payload directory; WRITE_DAC stays with the owner so the fixture can be
/// restored before asserting on the payload.
#[test]
fn a_dacl_denied_payload_refuses_deletion_entirely() {
    let vault = TestVault::new("win-q2-denied");
    vault.write("a.txt", "the approved bytes");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    let payload = vault.item_dir("inbox", &item).join("payload");
    icacls(&payload, &["/deny", "*S-1-1-0:(RX)"]);

    let out = vault.run([
        "close",
        &item,
        "--outcome",
        "deleted",
        "--approved",
        "Michel approved this on 2026-08-15",
    ]);
    icacls(&payload, &["/remove:d", "*S-1-1-0"]);

    assert_ne!(
        out.code, 0,
        "an unreadable payload must refuse: {}",
        out.stdout
    );
    assert_eq!(
        std::fs::read_to_string(payload.join("a.txt")).unwrap(),
        "the approved bytes",
        "NOTHING may be deleted"
    );
    assert_eq!(vault.only_item("inbox"), item, "the item did not move");
}

/// Windows equivalent of r3: the forced cross-volume copy verifies and
/// publishes, then removing the source fails. Both halves of the delete
/// check are denied: DELETE on the source file AND FILE_DELETE_CHILD on
/// its parent — either alone can be bypassed by the other, because
/// DeleteFileW by path is authorized by file DELETE *or* parent
/// FILE_DELETE_CHILD. MANIFEST.md must survive alongside the published
/// payload — provenance never dies before its payload.
#[test]
fn a_denied_source_removal_never_loses_the_manifest() {
    let vault = TestVault::new("win-r3-denied");

    let source = vault.work.join("precious.txt");
    std::fs::write(&source, "precious and published").unwrap();
    icacls(&source, &["/deny", "*S-1-1-0:(D)"]);
    icacls(&vault.work, &["/deny", "*S-1-1-0:(DC)"]);

    let out = vault
        .qshelf()
        .env("QSHELF_FORCE_EXDEV", "1")
        .args([
            "put",
            source.to_str().unwrap(),
            "--reason",
            "the source cannot be removed",
        ])
        .output()
        .unwrap();
    icacls(&vault.work, &["/remove:d", "*S-1-1-0"]);
    icacls(&source, &["/remove:d", "*S-1-1-0"]);

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_ne!(
        out.status.code(),
        Some(0),
        "the source removal should have failed: {stderr}"
    );

    let items = vault.items("inbox");
    assert_eq!(items.len(), 1, "the item must survive: {items:?}");
    let item = &items[0];
    assert!(
        vault.item_dir("inbox", item).join("MANIFEST.md").exists(),
        "MANIFEST.md was deleted while a published payload existed:\n{stderr}"
    );
    assert!(
        vault.payload_path("inbox", item, "precious.txt").exists(),
        "the published copy should still be there"
    );

    let list = vault.run(["list"]);
    list.assert_ok();
    assert!(
        !list.stdout.contains("manifest is unreadable"),
        "the item is an orphan:\n{}",
        list.stdout
    );

    // The Published state is source AND payload: the original must still
    // be there (a removal that deleted it yet errored would otherwise
    // pass), and the message must say what exists where.
    assert!(
        source.exists(),
        "the source must survive the failed removal"
    );
    assert!(
        stderr.contains("THE COPY ALREADY HAPPENED"),
        "the failure must name the true state:\n{stderr}"
    );
    assert!(
        stderr.to_lowercase().contains("manifest"),
        "the failure must say the record survives:\n{stderr}"
    );
}
