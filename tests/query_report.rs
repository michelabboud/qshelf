//! `qshelf query` and `qshelf report` — the index question and the
//! close-out section. Query reads the derived ledger and says so when it
//! disagrees with the disk; report reads the manifests and cannot drift
//! from the vault. Both are read-only.

mod common;

use common::TestVault;

fn two_systems(vault: &TestVault) -> (String, String) {
    vault.write("a.txt", "alpha bytes");
    vault
        .run([
            "put",
            "a.txt",
            "--reason",
            "from alpha",
            "--task",
            "t1",
            "--system",
            "alpha",
        ])
        .assert_ok();
    vault.write("b.txt", "beta bytes");
    vault
        .run([
            "put",
            "b.txt",
            "--reason",
            "from beta",
            "--task",
            "t2",
            "--system",
            "beta",
        ])
        .assert_ok();
    let mut items = vault.items("inbox");
    items.sort();
    (items[0].clone(), items[1].clone())
}

#[test]
fn query_filters_by_system_task_and_state() {
    let vault = TestVault::new("query-filters");
    let (alpha_item, _) = two_systems(&vault);

    let out = vault.run(["query", "--system", "alpha"]);
    out.assert_ok();
    assert!(out.stdout.contains(&alpha_item), "{}", out.stdout);
    assert!(
        !out.stdout.contains("_beta_"),
        "the other system must not match:\n{}",
        out.stdout
    );

    let out = vault.run(["query", "--task", "t2"]);
    out.assert_ok();
    assert!(out.stdout.contains("_beta_"), "{}", out.stdout);
    assert!(!out.stdout.contains(&alpha_item), "{}", out.stdout);

    let out = vault.run(["query", "--state", "held"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("nothing matches"),
        "nothing is held yet:\n{}",
        out.stdout
    );

    let out = vault.run(["query", "--since", "2999-01-01"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("nothing matches"),
        "the far future excludes everything:\n{}",
        out.stdout
    );
}

#[test]
fn query_finds_outcomes_and_emits_json() {
    let vault = TestVault::new("query-outcome");
    let (alpha_item, _) = two_systems(&vault);
    vault.run(["restore", &alpha_item]).assert_ok();

    let out = vault.run(["query", "--outcome", "restored"]);
    out.assert_ok();
    assert!(out.stdout.contains(&alpha_item), "{}", out.stdout);

    let out = vault.run(["query", "--outcome", "restored", "--json"]);
    out.assert_ok();
    assert_eq!(out.stdout.lines().count(), 1, "{}", out.stdout);
    assert!(
        out.stdout.contains(&format!("\"item\":\"{alpha_item}\"")),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("\"matched\":1"), "{}", out.stdout);
    assert!(
        out.stdout.contains("\"index_stale\":false"),
        "{}",
        out.stdout
    );
}

#[test]
fn query_without_an_index_says_to_build_one() {
    let vault = TestVault::new("query-noindex");
    let out = vault.run(["query", "--system", "alpha"]);
    assert_eq!(out.code, 1, "stderr: {}", out.stderr);
    assert!(out.stderr.contains("reindex"), "{}", out.stderr);
}

#[test]
fn report_lists_the_window_with_restore_commands() {
    let vault = TestVault::new("report-basic");
    let (alpha_item, _) = two_systems(&vault);

    let out = vault.run(["report", "--since", "2000-01-01"]);
    out.assert_ok();
    assert!(
        out.stdout.starts_with("## Quarantined since 2000-01-01"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains(&alpha_item), "{}", out.stdout);
    assert!(
        out.stdout
            .contains(&format!("restore: `qshelf restore {alpha_item}`")),
        "set-aside items carry their way back:\n{}",
        out.stdout
    );
    assert!(out.stdout.contains("from alpha"), "{}", out.stdout);

    let out = vault.run(["report", "--since", "2999-01-01"]);
    out.assert_ok();
    assert!(
        out.stdout
            .contains("Nothing was quarantined in that window."),
        "{}",
        out.stdout
    );
}

#[test]
fn report_reflects_a_restore_instead_of_forgetting_the_item() {
    let vault = TestVault::new("report-restored");
    let (alpha_item, _) = two_systems(&vault);
    vault.run(["restore", &alpha_item]).assert_ok();

    let out = vault.run(["report", "--since", "2000-01-01"]);
    out.assert_ok();
    assert!(out.stdout.contains(&alpha_item), "{}", out.stdout);
    assert!(
        out.stdout.contains("restored"),
        "the outcome must be stated:\n{}",
        out.stdout
    );
    assert!(
        !out.stdout
            .contains(&format!("restore: `qshelf restore {alpha_item}`")),
        "a closed item has nothing left to restore:\n{}",
        out.stdout
    );

    let out = vault.run(["report", "--since", "2000-01-01", "--json"]);
    out.assert_ok();
    assert!(out.stdout.contains("\"total\":2"), "{}", out.stdout);
    assert!(out.stdout.contains("\"closed\":1"), "{}", out.stdout);
    assert!(
        out.stdout.contains("\"restore_command\":null"),
        "the restored item carries no restore command:\n{}",
        out.stdout
    );
}

#[test]
fn report_lists_an_unreadable_manifest_instead_of_skipping_it() {
    let vault = TestVault::new("report-unreadable");
    let (alpha_item, _) = two_systems(&vault);
    let manifest = vault.item_dir("inbox", &alpha_item).join("MANIFEST.md");
    std::fs::write(&manifest, "not a manifest at all\n").unwrap();

    let out = vault.run(["report", "--since", "2000-01-01"]);
    out.assert_ok();
    assert!(out.stdout.contains(&alpha_item), "{}", out.stdout);
    assert!(
        out.stdout.contains("manifest unreadable"),
        "the problem must be named, not skipped:\n{}",
        out.stdout
    );
}

#[test]
fn malformed_date_bounds_are_named_not_silently_empty() {
    let vault = TestVault::new("report-bad-date");
    let out = vault.run(["report", "--since", "yesterday"]);
    assert_eq!(out.code, 1, "stderr: {}", out.stderr);
    assert!(out.stderr.contains("YYYY-MM-DD"), "{}", out.stderr);

    let out = vault.run(["report", "--since", "2999-01-01", "--until", "2000-01-01"]);
    assert_eq!(out.code, 1, "stderr: {}", out.stderr);
    assert!(out.stderr.contains("before"), "{}", out.stderr);
}

#[test]
fn report_retention_counts_ancient_open_items() {
    let vault = TestVault::new("report-retention");
    vault.write("old.txt", "old bytes");
    vault
        .run(["put", "old.txt", "--reason", "age me", "--task", "t"])
        .assert_ok();
    let item = vault.items("inbox")[0].clone();
    // Backdate the manifest's `when:` to 2020; report reads manifests, so
    // the item lands in the ancient retention bucket.
    let manifest = vault.item_dir("inbox", &item).join("MANIFEST.md");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut rewrite_landed = false;
    for line in &mut lines {
        if let Some(rest) = line.strip_prefix("- when: ") {
            rewrite_landed = true;
            let date = rest.split('T').next().unwrap_or(rest);
            *line = format!("- when: 2020{}T00:00:00Z", &date[4..]);
        }
    }
    assert!(rewrite_landed, "the when-line rewrite must land:\n{text}");
    std::fs::write(&manifest, lines.join("\n") + "\n").unwrap();

    let out = vault.run(["report", "--since", "2019-01-01", "--json"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("\"ancient_over_90\":1"),
        "retention must count the backdated open item:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("\"fresh\":0"),
        "nothing fresh remains:\n{}",
        out.stdout
    );
}
