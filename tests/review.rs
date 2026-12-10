//! `qshelf review` — the piped-answer walk. The same stdin path serves a
//! human at a terminal and a script, so these tests drive the real binary
//! with piped answers and assert on states, not on prompt cosmetics.

mod common;

use common::TestVault;

/// Put one file per task slug so inbox order is a, b, c, d by name.
fn seed(vault: &TestVault, tasks: &[&str]) -> Vec<String> {
    let mut items = Vec::new();
    for task in tasks {
        let name = format!("{task}.txt");
        vault.write(&name, &format!("bytes of {task}"));
        vault
            .run(["put", &name, "--reason", "for review", "--task", task])
            .assert_ok();
    }
    items.extend(vault.items("inbox"));
    items.sort();
    items
}

#[test]
fn review_walks_restore_hold_leave_and_quit() {
    let vault = TestVault::new("review-walk");
    let items = seed(&vault, &["aaa", "bbb", "ccc", "ddd"]);

    let out = vault.run_with_input(["review"], "r\nh\n\nq\n");
    out.assert_ok();

    // a restored home, b held, c left by Enter, d never reached (quit).
    assert_eq!(
        std::fs::read_to_string(vault.work.join("aaa.txt")).unwrap(),
        "bytes of aaa"
    );
    assert_eq!(vault.items("held"), vec![items[1].clone()]);
    assert_eq!(
        vault.items("inbox"),
        vec![items[2].clone(), items[3].clone()]
    );
    assert_eq!(vault.items("closed"), vec![items[0].clone()]);
    assert!(out.stdout.contains("review complete"), "{}", out.stdout);
}

#[test]
fn review_eof_stops_the_walk_and_leaves_the_rest() {
    let vault = TestVault::new("review-eof");
    let items = seed(&vault, &["aaa", "bbb"]);

    let out = vault.run_with_input(["review"], "h\n");
    out.assert_ok();
    assert_eq!(vault.items("held"), vec![items[0].clone()]);
    assert_eq!(vault.items("inbox"), vec![items[1].clone()]);
    assert!(
        out.stdout.contains("stopped early"),
        "EOF must say the walk stopped:\n{}",
        out.stdout
    );
}

#[test]
fn review_reprompts_on_an_unknown_answer() {
    let vault = TestVault::new("review-reprompt");
    let items = seed(&vault, &["aaa"]);

    let out = vault.run_with_input(["review"], "delete\nl\n");
    out.assert_ok();
    assert!(
        out.stdout.contains("answer r, h, l, or q"),
        "{}",
        out.stdout
    );
    assert_eq!(vault.items("inbox"), vec![items[0].clone()]);
    assert!(
        vault.items("closed").is_empty(),
        "review must never offer destruction"
    );
}

#[test]
fn review_offers_only_leave_for_an_unreadable_manifest() {
    let vault = TestVault::new("review-unreadable");
    let items = seed(&vault, &["aaa"]);
    std::fs::write(
        vault.item_dir("inbox", &items[0]).join("MANIFEST.md"),
        "not a manifest\n",
    )
    .unwrap();

    let out = vault.run_with_input(["review"], "r\nl\n");
    out.assert_ok();
    assert!(
        out.stdout.contains("manifest is unreadable"),
        "{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("answer l or q"),
        "r must be refused an answer here:\n{}",
        out.stdout
    );
    assert_eq!(vault.items("inbox"), vec![items[0].clone()]);
}

#[test]
fn review_counts_a_refusal_and_keeps_walking() {
    let vault = TestVault::new("review-refusal");
    let items = seed(&vault, &["aaa", "bbb"]);
    // Tamper with the first payload: its restore must refuse integrity,
    // and the walk must continue to the second item.
    std::fs::write(
        vault.payload_path("inbox", &items[0], "aaa.txt"),
        "tampered",
    )
    .unwrap();

    let out = vault.run_with_input(["review"], "r\nl\n");
    assert_eq!(
        out.code, 1,
        "a walk with a failed action must not exit 0:\nstdout:\n{}\nstderr:\n{}",
        out.stdout, out.stderr
    );
    assert!(
        out.stderr.contains("1 action failed"),
        "the failure count is in the error:\n{}",
        out.stderr
    );
    assert!(
        out.stderr.contains("restore failed"),
        "the refusal is reported, not hidden:\n{}",
        out.stderr
    );
    assert_eq!(vault.items("inbox").len(), 2, "nothing moved");
    assert!(out.stdout.contains("failed"), "{}", out.stdout);
}

#[test]
fn review_held_walk_restores_and_never_offers_hold() {
    let vault = TestVault::new("review-held");
    let items = seed(&vault, &["aaa", "bbb"]);
    for item in &items {
        vault.run(["hold", item]).assert_ok();
    }

    let out = vault.run_with_input(["review", "--state", "held"], "h\nr\nl\n");
    out.assert_ok();
    // First item: 'h' is refused an answer (already held), then 'r' restores.
    assert!(out.stdout.contains("answer r, l, or q"), "{}", out.stdout);
    assert_eq!(
        std::fs::read_to_string(vault.work.join("aaa.txt")).unwrap(),
        "bytes of aaa"
    );
    assert_eq!(vault.items("held"), vec![items[1].clone()]);
    assert_eq!(vault.items("closed"), vec![items[0].clone()]);
}

#[test]
fn review_on_an_empty_inbox_says_so() {
    let vault = TestVault::new("review-empty");
    let out = vault.run_with_input(["review"], "");
    out.assert_ok();
    assert!(out.stdout.contains("nothing to review"), "{}", out.stdout);
}

#[test]
fn review_held_walk_stopped_early_names_held_not_the_inbox() {
    let vault = TestVault::new("review-held-quit");
    let items = seed(&vault, &["aaa", "bbb"]);
    for item in &items {
        vault.run(["hold", item]).assert_ok();
    }
    let out = vault.run_with_input(["review", "--state", "held"], "q\n");
    out.assert_ok();
    assert!(
        out.stdout.contains("the rest of held was not reviewed"),
        "{}",
        out.stdout
    );
    assert!(!out.stdout.contains("inbox"), "{}", out.stdout);
}
