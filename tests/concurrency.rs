//! Concurrent lanes.
//!
//! Several agents work on this machine at once. Two of them quarantining
//! something in the same second must produce two items and two intact ledger
//! rows — never one mangled line, never two items with the same name.
//!
//! These tests spawn real processes rather than threads, because the lock being
//! tested is `flock`, which is held per open file description and therefore
//! means nothing between threads of one process.

mod common;

use common::TestVault;
use std::process::Child;

/// How many lanes race. High enough to interleave reliably, low enough that
/// the suite stays fast on a loaded machine.
const LANES: usize = 8;

#[test]
fn concurrent_puts_produce_distinct_items_and_intact_ledger_rows() {
    let vault = TestVault::new("concurrent-put");

    let children: Vec<Child> = (0..LANES)
        .map(|n| {
            let name = format!("file{n}.txt");
            vault.write(&name, &format!("contents of lane {n}"));
            vault
                .qshelf()
                .args([
                    "put",
                    &name,
                    "--reason",
                    "racing lanes must not interleave",
                    "--task",
                    "race",
                    "--system",
                    "same",
                ])
                .stdout(std::process::Stdio::null())
                // Piped, not inherited: the assertion below prints stderr, and
                // an unpiped child's stderr never reaches it. On macOS this
                // discarded exactly the refusal line names the law (report
                // 0006), leaving "lane 0 failed:" with nothing after it.
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("spawning a lane")
        })
        .collect();

    for (n, child) in children.into_iter().enumerate() {
        let out = child.wait_with_output().expect("waiting for a lane");
        assert!(
            out.status.success(),
            "lane {n} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Every lane got its own item directory.
    let items = vault.items("inbox");
    assert_eq!(items.len(), LANES, "expected {LANES} items, got {items:?}");
    let unique: std::collections::HashSet<&String> = items.iter().collect();
    assert_eq!(unique.len(), LANES, "item names collided: {items:?}");

    // Every ledger row is complete and well-formed — no torn writes, no two
    // rows sharing a line.
    let rows = vault.index_rows();
    assert_eq!(
        rows.len(),
        LANES,
        "expected {LANES} ledger rows:\n{rows:#?}"
    );
    for row in &rows {
        let fields: Vec<&str> = row.split(" · ").collect();
        assert_eq!(fields.len(), 5, "malformed ledger row: {row}");
        assert_eq!(fields[0].len(), 10, "row does not start with a date: {row}");
        assert!(
            items.contains(&fields[1].to_string()),
            "unknown item in row: {row}"
        );
        assert_eq!(fields[4], "inbox", "wrong status in row: {row}");
    }

    // And the ledger's own header survived the traffic.
    assert!(vault.index().starts_with("# Quarantine ledger"));
}

#[test]
fn concurrent_status_updates_do_not_lose_rows() {
    let vault = TestVault::new("concurrent-hold");

    // Quarantine serially, then race the status updates — the read-modify-write
    // path, which is the one a lock can actually save.
    let mut items = Vec::new();
    for n in 0..LANES {
        let name = format!("file{n}.txt");
        vault.write(&name, "x");
        vault
            .run(["put", &name, "--reason", "one of many", "--task", "race2"])
            .assert_ok();
        items.push(vault.items("inbox").last().unwrap().clone());
    }

    let children: Vec<Child> = items
        .iter()
        .map(|item| {
            vault
                .qshelf()
                .args(["hold", item])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("spawning a lane")
        })
        .collect();
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "hold lane failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let rows = vault.index_rows();
    assert_eq!(
        rows.len(),
        LANES,
        "rows were lost in the rewrite race:\n{rows:#?}"
    );
    for row in &rows {
        assert!(row.ends_with("· held"), "row not updated: {row}");
    }
    assert_eq!(vault.items("held").len(), LANES);
    assert!(vault.items("inbox").is_empty());
}
