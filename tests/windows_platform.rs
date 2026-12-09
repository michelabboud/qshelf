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
}

#[test]
fn put_and_restore_round_trip_with_a_powershell_restore_line() {
    let vault = TestVault::new("win-round-trip");
    let target = vault.write("hello.txt", "windows bytes");
    vault
        .run(["put", "hello.txt", "--reason", "win test", "--task", "win"])
        .assert_ok();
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
    // NTFS strips a trailing dot, so the file on disk and the name in the
    // manifest would disagree — the exact silent-rename the UTF-8 law
    // exists to refuse, in Windows spelling.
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
