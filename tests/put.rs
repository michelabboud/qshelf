//! `qshelf put` — the happy paths and every refusal.

mod common;

use common::TestVault;

#[test]
fn a_file_is_moved_recorded_and_never_printed() {
    let vault = TestVault::new("put-file");
    let secret = "TOKEN=super-secret-value";
    let target = vault.write(".env", secret);

    let out = vault.run([
        "put",
        ".env",
        "--reason",
        "the Jest message referred to a different file; the mtime contradicts the cleanup story",
        "--task",
        "gate10",
        "--system",
        "visual-forge-mcp",
    ]);
    out.assert_ok().assert_never_leaks(secret);

    // The original is gone from the workspace and present in the vault.
    assert!(!target.exists(), "the original must have moved");
    let item = vault.only_item("inbox");
    // `YYYY-MM-DD_<system>_<task>_<NN>`, with today's date whatever today is.
    assert!(
        item.ends_with("_visual-forge-mcp_gate10_01"),
        "unexpected item name: {item}"
    );
    assert_eq!(
        item.len(),
        "YYYY-MM-DD".len() + "_visual-forge-mcp_gate10_01".len()
    );
    let payload = vault.payload_path("inbox", &item, ".env");
    assert_eq!(std::fs::read_to_string(&payload).unwrap(), secret);

    // The manifest carries QUARANTINE.md's canonical fields.
    let manifest = vault.manifest("inbox", &item);
    for field in [
        "- when: ",
        "- by: test-lane",
        "- original path: ",
        "- sha256: ",
        "- reason: the Jest message referred",
        if cfg!(windows) {
            "- restore: Move-Item -LiteralPath "
        } else {
            "- restore: mv "
        },
        "- notified: ",
        "- outcome: ",
    ] {
        assert!(
            manifest.contains(field),
            "manifest missing `{field}`:\n{manifest}"
        );
    }
    assert!(
        !manifest.contains(secret),
        "the manifest must not carry contents"
    );
    assert!(
        manifest.contains(&target.display().to_string()),
        "the manifest must record where it came from"
    );

    // The ledger got exactly one row, in its documented format.
    let rows = vault.index_rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        rows[0].contains(&item) && rows[0].ends_with("· inbox"),
        "{}",
        rows[0]
    );

    // The last stdout line is how to undo it.
    assert_eq!(out.last_stdout_line(), format!("qshelf restore {item}"));
}

#[test]
#[cfg(unix)]
fn the_vault_is_created_with_owner_only_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let vault = TestVault::new("put-perms");
    vault.write("a.txt", "x");
    vault
        .run(["put", "a.txt", "--reason", "checking modes"])
        .assert_ok();

    for dir in ["", "inbox", "held", "closed", "db"] {
        let path = vault.root.join(dir);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{} is {mode:04o}, not 0700", path.display());
    }
}

#[test]
fn a_directory_needs_the_dir_flag_and_then_moves_whole() {
    let vault = TestVault::new("put-dir");
    vault.write("tree/a.txt", "aaa");
    vault.write("tree/nested/b.txt", "bbb");

    vault
        .run(["put", "tree", "--reason", "a whole tree"])
        .assert_refused("dir-needs-flag");
    assert!(
        vault.work.join("tree").exists(),
        "a refusal must not move anything"
    );
    assert!(
        vault.items("inbox").is_empty(),
        "a refusal must not create an item"
    );

    vault
        .run(["put", "tree", "--reason", "a whole tree", "--dir"])
        .assert_ok();
    let item = vault.only_item("inbox");
    assert!(!vault.work.join("tree").exists());
    assert_eq!(
        std::fs::read_to_string(
            vault
                .payload_path("inbox", &item, "tree")
                .join("nested/b.txt")
        )
        .unwrap(),
        "bbb"
    );

    // Every file in the tree is hashed individually in the manifest.
    let manifest = vault.manifest("inbox", &item);
    assert!(manifest.contains("| tree/a.txt | file | 3 |"), "{manifest}");
    assert!(
        manifest.contains("| tree/nested/b.txt | file | 3 |"),
        "{manifest}"
    );
}

#[test]
fn a_symlink_is_refused_rather_than_followed() {
    let vault = TestVault::new("put-symlink");
    let real = vault.write("real.txt", "the actual bytes");
    common::make_symlink(&real, vault.work.join("link.txt"));

    vault
        .run(["put", "link.txt", "--reason", "x"])
        .assert_refused("no-symlinks");
    assert!(
        real.exists(),
        "the link's target must not have been touched"
    );
    assert!(vault.work.join("link.txt").exists());
}

#[test]
fn a_missing_target_is_refused_before_anything_is_created() {
    let vault = TestVault::new("put-missing");
    vault
        .run(["put", "nope.txt", "--reason", "x"])
        .assert_refused("target-must-exist");
    assert!(vault.items("inbox").is_empty());
    assert!(vault.index_rows().is_empty());
}

#[test]
fn tmp_is_refused_because_reboots_eat_it() {
    let vault = TestVault::new("put-tmp");
    let probe = common::temp_root().join(format!("qshelf-probe-{}", std::process::id()));
    std::fs::write(&probe, "x").unwrap();

    vault
        .run(["put", probe.to_str().unwrap(), "--reason", "x"])
        .assert_refused("not-in-tmp");

    assert!(probe.exists(), "the refused file must still be there");
    std::fs::remove_file(&probe).unwrap();
}

#[test]
fn the_vault_refuses_to_eat_itself() {
    let vault = TestVault::new("put-vault");
    vault
        .run([
            "put",
            vault.root.join("INDEX.md").to_str().unwrap(),
            "--reason",
            "x",
        ])
        .assert_refused("not-in-vault");
    vault
        .run([
            "put",
            vault.root.to_str().unwrap(),
            "--reason",
            "x",
            "--dir",
        ])
        .assert_refused("not-vault-root");
    assert!(vault.root.join("INDEX.md").exists());
}

#[test]
fn git_internals_are_refused() {
    let vault = TestVault::new("put-git");
    vault.write("repo/.git/config", "[core]\n");
    vault
        .run(["put", "repo/.git/config", "--reason", "x"])
        .assert_refused("not-in-git-dir");
    assert!(vault.work.join("repo/.git/config").exists());
}

#[test]
fn an_operator_denylist_adds_to_the_laws_without_replacing_them() {
    let vault = TestVault::new("put-deny");
    vault.write("protected/keep.txt", "x");

    let out = vault
        .qshelf()
        .env("QSHELF_DENY_PREFIXES", vault.work.join("protected"))
        .args(["put", "protected/keep.txt", "--reason", "x"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("law: denied-prefix"));

    // A built-in law still fires with the denylist set — it is additive.
    let out = vault
        .qshelf()
        .env("QSHELF_DENY_PREFIXES", vault.work.join("protected"))
        .args(["put", "nope.txt", "--reason", "x"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("law: target-must-exist"));
}

#[test]
fn sequence_numbers_advance_and_are_never_reused() {
    let vault = TestVault::new("put-seq");
    for n in 0..3 {
        vault.write(&format!("f{n}.txt"), "x");
        vault
            .run([
                "put",
                &format!("f{n}.txt"),
                "--reason",
                "one of several",
                "--task",
                "same-task",
                "--system",
                "same-system",
            ])
            .assert_ok();
    }
    let items = vault.items("inbox");
    assert_eq!(items.len(), 3);
    assert!(items[0].ends_with("_01") && items[1].ends_with("_02") && items[2].ends_with("_03"));

    // Move one out of inbox: its sequence must still not be handed out again.
    vault.run(["hold", &items[1]]).assert_ok();
    vault.write("f4.txt", "x");
    vault
        .run([
            "put",
            "f4.txt",
            "--reason",
            "after a hold",
            "--task",
            "same-task",
            "--system",
            "same-system",
        ])
        .assert_ok();
    let mut all = vault.items("inbox");
    all.extend(vault.items("held"));
    all.sort();
    assert_eq!(all.len(), 4);
    assert!(all.iter().any(|i| i.ends_with("_04")), "{all:?}");
    assert_eq!(
        all.iter().filter(|i| i.ends_with("_02")).count(),
        1,
        "a held item's sequence must not be reused: {all:?}"
    );
}

#[test]
fn slugs_are_sanitised_into_the_item_name() {
    let vault = TestVault::new("put-slug");
    vault.write("a.txt", "x");
    vault
        .run([
            "put",
            "a.txt",
            "--reason",
            "x",
            "--task",
            "Gate 10/../review",
            "--system",
            "My System!",
        ])
        .assert_ok();
    let item = vault.only_item("inbox");
    assert!(item.contains("my-system"), "{item}");
    assert!(item.contains("gate-10-review"), "{item}");
    assert!(!item.contains(".."), "{item}");
}

#[test]
fn git_check_ignore_is_recorded_as_evidence_not_as_permission() {
    let vault = TestVault::new("put-ignore");
    // A real repository, with the target ignored — the exact shape of the
    // .env incident.
    let repo = vault.work.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .expect("git must be available for this test")
            .success()
    );
    std::fs::write(repo.join(".gitignore"), ".env\n").unwrap();
    std::fs::write(repo.join(".env"), "TOKEN=x").unwrap();

    vault
        .run([
            "put",
            "repo/.env",
            "--reason",
            "ignored, which proves nothing",
        ])
        .assert_ok();

    let item = vault.only_item("inbox");
    let manifest = vault.manifest("inbox", &item);
    assert!(manifest.contains("IGNORED by"), "{manifest}");
    assert!(
        manifest.contains("never authorization"),
        "the manifest must say what git evidence is NOT: {manifest}"
    );
    // Being ignored did not change the outcome: it was still quarantined, not
    // deleted, and it is still restorable.
    assert!(vault.payload_path("inbox", &item, ".env").exists());
}

#[test]
#[cfg(unix)]
fn a_file_whose_name_contains_a_newline_can_be_quarantined_and_restored() {
    // Found by hand-testing v0.1.0: a raw newline in a file name split the
    // manifest field and the payload table row, so the file quarantined
    // cleanly and could then never be restored by the tool that took it.
    let vault = TestVault::new("put-newline");
    let hostile = "danger\nname|with\ttabs.txt";
    let target = vault.write(hostile, "hostile but precious");

    vault
        .run([
            "put",
            hostile,
            "--reason",
            "a name designed to break records",
        ])
        .assert_ok();
    let item = vault.only_item("inbox");
    assert!(!target.exists());

    // The manifest's canonical head and its table each stayed on one line.
    let manifest = vault.manifest("inbox", &item);
    let head_lines = manifest.lines().take(9).count();
    assert_eq!(head_lines, 9, "the canonical head must still be 9 lines");
    assert!(
        manifest.contains(r"danger\nname\x7cwith\ttabs.txt"),
        "{manifest}"
    );
    // And the ledger row did not become two rows.
    assert_eq!(vault.index_rows().len(), 1);

    // The round trip is what actually matters.
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "hostile but precious"
    );
}

#[test]
fn a_payload_whose_mode_changed_since_quarantine_is_restored_with_its_recorded_mode() {
    // F3 (review 2026-12-10): this test used to assert the opposite — that a
    // chmodded payload fails integrity (exit 3). That locked in the defect:
    // `chmod -R go-rwx` on the vault is housekeeping, and it made every
    // restore fail. The integrity gate is content, kind and size; the mode
    // recorded at put time is metadata, put back on landing with a warning
    // that names the drift.
    let vault = TestVault::new("mode-tamper");
    let target = vault.write("a.txt", "mode matters");
    let original = qshelf::platform::portable_mode_of(&std::fs::symlink_metadata(&target).unwrap());
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");
    let payload = vault.payload_path("inbox", &item, "a.txt");
    let flipped = qshelf::platform::PortableMode {
        bits: 0o400,
        readonly: true,
    };
    qshelf::platform::restore_mode_path(&payload, &flipped).unwrap();
    let out = vault.run(["restore", &item]);
    out.assert_ok();
    assert!(
        out.stderr.contains("mode") && out.stderr.contains("a.txt"),
        "the drift is named in a warning:\n{}",
        out.stderr
    );
    let restored = qshelf::platform::portable_mode_of(&std::fs::symlink_metadata(&target).unwrap());
    assert_eq!(restored.readonly, original.readonly);
    if cfg!(unix) {
        assert_eq!(
            restored.bits, original.bits,
            "the recorded mode is re-applied"
        );
    }
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "mode matters");
}
