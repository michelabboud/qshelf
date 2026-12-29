//! The `EXDEV` fallback: a vault on a different filesystem from the target.
//!
//! Two ways in, both exercised:
//!
//! * **Really**, by putting the workspace on the repo's filesystem and the
//!   vault on `/dev/shm` (tmpfs). `rename(2)` between them genuinely fails with
//!   `EXDEV`, so the kernel — not a flag — selects the copy path.
//! * **Forced**, via `QSHELF_FORCE_EXDEV=1`, which is deterministic and runs on
//!   any machine including one with a single filesystem.
//!
//! If the real variant cannot run, it says so loudly rather than passing
//! quietly: a skipped safety test that looks green is worse than a red one.
//! That loudness is Linux-shaped: macOS CI offers the harness one filesystem
//! (temp and repo), so `cross_device` returns `None` there by construction
//! and the panic below would fire on every run — measured on the 0.3.3 CI
//! runner. The real-device variant is therefore Linux-only; the forced
//! variant below covers the identical copy path on every platform.

mod common;

use common::TestVault;

#[cfg(target_os = "linux")]
#[test]
fn a_real_cross_filesystem_put_copies_verifies_and_removes() {
    let Some(vault) = TestVault::cross_device("exdev-real") else {
        panic!(
            "SKIPPED-AS-FAILURE: this machine gave the harness only one filesystem, so a real \
             cross-device rename could not be provoked. The forced-EXDEV test still covers the \
             copy path; re-run where /dev/shm and the repo are on different devices."
        );
    };

    let contents = "cross-device payload";
    let target = vault.write("payload.txt", contents);
    let out = vault.run([
        "put",
        "payload.txt",
        "--reason",
        "crossing a filesystem boundary",
    ]);
    out.assert_ok().assert_never_leaks(contents);

    // The kernel chose the fallback, and the tool said so.
    assert!(
        out.stdout.contains("EXDEV fallback"),
        "expected the copy path to be reported:\n{}",
        out.stdout
    );

    let item = vault.only_item("inbox");
    assert!(
        !target.exists(),
        "the original is removed only after verification"
    );
    assert_eq!(
        std::fs::read_to_string(vault.payload_path("inbox", &item, "payload.txt")).unwrap(),
        contents
    );
    assert!(vault.manifest("inbox", &item).contains("EXDEV fallback"));

    // And it can come back across the same boundary.
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), contents);
}

#[test]
fn the_forced_fallback_preserves_a_whole_tree_with_its_modes() {
    let vault = TestVault::new("exdev-forced");
    vault.write("tree/a.txt", "aaa");
    vault.write("tree/nested/b.txt", "bbb");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            vault.work.join("tree/a.txt"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
    }
    common::make_symlink("a.txt", vault.work.join("tree/link"));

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
    assert!(String::from_utf8_lossy(&out.stdout).contains("EXDEV fallback"));

    let item = vault.only_item("inbox");
    let payload = vault.payload_path("inbox", &item, "tree");
    assert_eq!(
        std::fs::read_to_string(payload.join("nested/b.txt")).unwrap(),
        "bbb"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(payload.join("a.txt"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "modes must survive a copy"
        );
    }
    assert!(
        std::fs::symlink_metadata(payload.join("link"))
            .unwrap()
            .file_type()
            .is_symlink(),
        "symlinks must be recreated, not dereferenced"
    );
    assert!(
        !vault.work.join("tree").exists(),
        "the original tree is gone"
    );
}

#[test]
fn a_forced_fallback_restore_also_verifies_on_the_way_back() {
    let vault = TestVault::new("exdev-restore");
    vault.write("a.txt", "there and back again");
    vault
        .qshelf()
        .env("QSHELF_FORCE_EXDEV", "1")
        .args(["put", "a.txt", "--reason", "forced"])
        .output()
        .unwrap();
    let item = vault.only_item("inbox");

    let out = vault
        .qshelf()
        .env("QSHELF_FORCE_EXDEV", "1")
        .args(["restore", &item])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(vault.work.join("a.txt")).unwrap(),
        "there and back again"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_copy_reports_and_records_the_acl_without_following_links() {
    let vault = TestVault::new("exdev-apple-acl");
    let source = vault.write("acl.txt", "fixture");
    let link = vault.work.join("link");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    let status = std::process::Command::new("/bin/chmod")
        .args(["+a", "everyone allow read"])
        .arg(&source)
        .status()
        .unwrap();
    assert!(status.success(), "could not set a macOS ACL on the fixture");
    assert!(qshelf::platform::extras_of(&source).unwrap().acl);
    assert!(!qshelf::platform::extras_of(&link).unwrap().acl);
    let out = vault.run_env(
        &[("QSHELF_FORCE_EXDEV", "1")],
        ["put", "acl.txt", "--reason", "copy with macOS ACL"],
    );
    out.assert_ok();
    assert!(out.stderr.contains("macOS ACL"), "{}", out.stderr);
    let item = vault.only_item("inbox");
    let manifest =
        qshelf::manifest::Manifest::load(&vault.item_dir("inbox", &item).join("MANIFEST.md"))
            .unwrap();
    assert!(
        manifest
            .entry_meta
            .iter()
            .any(|e| e.rel == "acl.txt" && e.extras.acl)
    );
}
