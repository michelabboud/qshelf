//! The vault filesystem law, end to end (review 2026-12-10, F2 and the
//! RAM-backed rule).
//!
//! The law refuses to CREATE a vault on a FAT-family or RAM-backed
//! filesystem. An existing vault there gets a loud warning and keeps
//! working — v0.5.0 enforced the law on every open, which locked a vault a
//! 0.4.x qshelf had filled out of every verb, restore included.
//!
//! No FAT stick or tmpfs is needed: `QSHELF_TEST_FILESYSTEM` reports a
//! filesystem type for the vault root, and is honoured only for types the
//! law refuses or warns about, so it can never make qshelf trust more.

mod common;

use common::TestVault;

const FS_ENV: &str = "QSHELF_TEST_FILESYSTEM";
const ATTESTATION: &str = "Michel approved deleting this test payload";

// The forced filesystem cannot relax a real refusal. The existing fixture
// shares the fresh root's volume, so ask the real binary about it first.
fn existing_volume_warns(vault: &TestVault) -> bool {
    let baseline = vault.run(["status"]);
    baseline.assert_ok();
    baseline.stderr.contains("THIS VAULT LIVES ON")
}

/// A vault root that does not exist yet, beside the harness's own.
fn fresh_root(vault: &TestVault) -> String {
    vault
        .work
        .parent()
        .expect("the harness workspace has a parent")
        .join("fresh-vault")
        .display()
        .to_string()
}

#[test]
fn creating_a_vault_on_fat_ram_or_opaque_local_volumes_is_refused() {
    let vault = TestVault::new("fslaw-create");
    vault.write("a.txt", "x");
    let root = fresh_root(&vault);
    let real_hazard = existing_volume_warns(&vault);
    for fs_name in [
        "vfat",
        "exfat",
        "tmpfs",
        "ramfs",
        "fuseblk",
        "fuseblk.ntfs",
        "fuseblk.exfat",
        "drvfs",
    ] {
        let out = vault.run_env(
            &[(FS_ENV, fs_name), ("QSHELF_ROOT", &root)],
            ["put", "a.txt", "--reason", "x"],
        );
        out.assert_refused("vault-filesystem-unsupported");
        if !real_hazard {
            assert!(out.stderr.contains(fs_name), "{fs_name}: {}", out.stderr);
        }
        assert!(
            !std::path::Path::new(&root).exists(),
            "{fs_name}: the refusal created nothing"
        );
    }
    assert!(vault.work.join("a.txt").exists(), "the source never moved");
}

#[test]
fn an_existing_vault_on_an_unsafe_volume_warns_and_every_verb_still_works() {
    for fs_name in ["exfat", "tmpfs", "fuseblk", "fuseblk.ntfs", "drvfs"] {
        let vault = TestVault::new(&format!("fslaw-existing-{fs_name}"));
        // Shelve three items while the filesystem is "fine", as a 0.4.x
        // qshelf would have.
        for name in ["r.txt", "h.txt", "c.txt"] {
            vault.write(name, name);
            vault.run(["put", name, "--reason", "x"]).assert_ok();
        }
        let items = vault.items("inbox");
        assert_eq!(items.len(), 3);
        let env = [(FS_ENV, fs_name)];

        let listed = vault.run_env(&env, ["list"]);
        listed.assert_ok();
        assert!(
            listed.stderr.contains("THIS VAULT LIVES ON"),
            "{fs_name}: the warning is loud:\n{}",
            listed.stderr
        );
        vault.run_env(&env, ["status"]).assert_ok();

        // Which item holds which file is not part of the contract; map them
        // by manifest now, before any of them changes state.
        let owners: Vec<(String, String)> = items
            .iter()
            .map(|i| (i.clone(), vault.manifest("inbox", i)))
            .collect();
        let item_for = |file: &str| {
            owners
                .iter()
                .find(|(_, manifest)| manifest.contains(file))
                .map(|(item, _)| item.clone())
                .unwrap()
        };
        vault
            .run_env(&env, ["restore", &item_for("r.txt")])
            .assert_ok();
        assert_eq!(
            std::fs::read_to_string(vault.work.join("r.txt")).unwrap(),
            "r.txt"
        );
        vault
            .run_env(&env, ["hold", &item_for("h.txt")])
            .assert_ok();
        vault
            .run_env(
                &env,
                [
                    "close",
                    &item_for("c.txt"),
                    "--outcome",
                    "deleted",
                    "--approved",
                    ATTESTATION,
                ],
            )
            .assert_ok();
    }
}

#[test]
fn a_network_mount_is_named_when_a_vault_is_created_there() {
    let vault = TestVault::new("fslaw-cifs");
    vault.write("a.txt", "x");
    let root = fresh_root(&vault);
    let out = vault.run_env(
        &[(FS_ENV, "cifs"), ("QSHELF_ROOT", &root)],
        ["put", "a.txt", "--reason", "x"],
    );
    if existing_volume_warns(&vault) {
        out.assert_refused("vault-filesystem-unsupported");
        assert!(vault.work.join("a.txt").exists());
        assert!(!std::path::Path::new(&root).exists());
        return;
    }
    out.assert_ok();
    assert!(
        out.stderr.contains("cifs") && out.stderr.contains("cannot see"),
        "{}",
        out.stderr
    );
}

#[test]
fn the_test_hook_cannot_vouch_for_a_filesystem() {
    // "ext4" is not a type the law refuses or warns about, so the hook
    // ignores it and the real filesystem is asked instead. Proven by the
    // same warning decision as the unmodified probe on this volume.
    let vault = TestVault::new("fslaw-hook-bound");
    let out = vault.run_env(&[(FS_ENV, "ext4")], ["status"]);
    out.assert_ok();
    assert_eq!(
        out.stderr.contains("THIS VAULT LIVES ON"),
        existing_volume_warns(&vault),
        "{}",
        out.stderr
    );
}
