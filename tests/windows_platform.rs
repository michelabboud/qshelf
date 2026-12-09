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
