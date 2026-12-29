//! Exercise age-based close through the real CLI in an isolated test vault.

mod common;

use common::{Out, TestVault};
use qshelf::timefmt::{fmt_datetime_utc, to_unix};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

const APPROVAL: &str = "Michel approved the reviewed test batch";
const CONTENT: &str = "private fixture bytes";

fn hours_ago(hours: u64) -> SystemTime {
    SystemTime::now() - Duration::from_secs(hours * 3600)
}

fn stamp(path: &Path, time: SystemTime) {
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        // SetFileTime requires attribute access, including on directories.
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .unwrap()
    };
    #[cfg(not(windows))]
    let file = fs::File::open(path).unwrap();
    file.set_modified(time).unwrap();
}

fn stamp_tree(path: &Path, time: SystemTime) {
    if path.is_dir() {
        for child in fs::read_dir(path).unwrap() {
            stamp_tree(&child.unwrap().path(), time);
        }
    }
    stamp(path, time);
}

// Age the authoritative item on disk. A stale derived index must not influence
// eligibility. Each task gets its own name even if put reuses a sequence.
fn old_item(vault: &TestVault, name: &str) -> String {
    let before = vault.items("inbox");
    vault.write(name, CONTENT);
    vault
        .run(["put", name, "--reason", "retention test", "--task", name])
        .assert_ok();
    let new = vault
        .items("inbox")
        .into_iter()
        .find(|item| !before.contains(item))
        .unwrap();
    let time = hours_ago(73);
    let when = fmt_datetime_utc(to_unix(time));
    let old = format!("{}{}", &when[..10], &new[10..]);
    let manifest = vault.manifest("inbox", &new);
    let line = manifest
        .lines()
        .find(|s| s.starts_with("- when: "))
        .unwrap();
    let aged = manifest
        .replacen(line, &format!("- when: {when}"), 1)
        .replace(&new, &old);
    let dir = vault.item_dir("inbox", &old);
    fs::rename(vault.item_dir("inbox", &new), &dir).unwrap();
    fs::write(dir.join("MANIFEST.md"), aged).unwrap();
    stamp_tree(&dir, time);
    old
}

fn preview(vault: &TestVault, expected: &[&str]) -> String {
    let out = vault.run(["close", "--keep-days", "3"]);
    out.assert_ok().assert_never_leaks(CONTENT);
    let mut actual: Vec<_> = out
        .stdout
        .lines()
        .filter_map(|s| s.strip_prefix("eligible "))
        .collect();
    actual.sort_unstable();
    let mut want: Vec<_> = expected
        .iter()
        .map(|item| format!("{item} {}", CONTENT.len()))
        .collect();
    want.sort_unstable();
    assert_eq!(actual, want, "{}", out.stdout);
    let plan = out
        .stdout
        .lines()
        .find_map(|s| s.strip_prefix("plan "))
        .expect("preview plan");
    assert_eq!(plan.len(), 64);
    assert!(plan.bytes().all(|b| b.is_ascii_hexdigit()));
    plan.to_owned()
}

fn apply(vault: &TestVault, plan: &str, days: &str) -> Out {
    vault.run([
        "close",
        "--keep-days",
        days,
        "--plan",
        plan,
        "--outcome",
        "deleted",
        "--approved",
        APPROVAL,
    ])
}

#[test]
fn preview_is_read_only_and_apply_keeps_recent_bytes_and_the_audit_trail() {
    let vault = TestVault::new("retention-batch");
    let first = old_item(&vault, "one.txt");
    let second = old_item(&vault, "two.txt");
    let recent = old_item(&vault, "recent.txt");
    let recent_path = vault.payload_path("inbox", &recent, "recent.txt");
    stamp(&recent_path, hours_ago(71));
    let before = vault.manifest("inbox", &first);
    let plan = preview(&vault, &[&first, &second]);
    assert_eq!(vault.manifest("inbox", &first), before);
    assert_eq!(vault.items("inbox").len(), 3);
    apply(&vault, &plan, "3")
        .assert_ok()
        .assert_never_leaks(CONTENT);
    assert_eq!(vault.only_item("inbox"), recent);
    assert_eq!(fs::read_to_string(recent_path).unwrap(), CONTENT);
    for item in [&first, &second] {
        let record = vault.manifest("closed", item);
        assert!(record.contains(APPROVAL));
        assert!(record.contains("- outcome: deleted"));
        assert!(!vault.item_dir("closed", item).join("payload").exists());
    }
}

#[test]
fn old_mtimes_alone_never_authorize_deletion() {
    let vault = TestVault::new("retention-guards");
    let good = old_item(&vault, "good.txt");
    let held = old_item(&vault, "held.txt");
    vault.run(["hold", &held]).assert_ok();
    stamp_tree(&vault.item_dir("held", &held), hours_ago(73));
    let bad = old_item(&vault, "bad.txt");
    fs::write(vault.payload_path("inbox", &bad, "bad.txt"), "other bytes").unwrap();
    stamp_tree(&vault.item_dir("inbox", &bad), hours_ago(73));
    old_item(&vault, "sessions.json");
    old_item(&vault, "store.db");
    let duplicate = old_item(&vault, "duplicate.txt");
    fs::create_dir(vault.item_dir("held", &duplicate)).unwrap();
    let invalid = old_item(&vault, "invalid.txt");
    let record = vault.manifest("inbox", &invalid);
    let timestamp = record.lines().find(|s| s.starts_with("- when: ")).unwrap();
    fs::write(
        vault.item_dir("inbox", &invalid).join("MANIFEST.md"),
        record.replacen(timestamp, "- when: 2020-02-31T00:00:00Z", 1),
    )
    .unwrap();
    vault.write("fresh.txt", CONTENT);
    vault
        .run(["put", "fresh.txt", "--reason", "new"])
        .assert_ok();
    stamp_tree(&vault.state_dir("inbox"), hours_ago(73));
    preview(&vault, &[&good]);
}

#[test]
fn a_manifest_edit_invalidates_the_plan_even_when_the_same_item_is_eligible() {
    let vault = TestVault::new("retention-record");
    let item = old_item(&vault, "one.txt");
    let plan = preview(&vault, &[&item]);
    let record = vault
        .manifest("inbox", &item)
        .replace("retention test", "new reason");
    let dir = vault.item_dir("inbox", &item);
    fs::write(dir.join("MANIFEST.md"), &record).unwrap();
    stamp_tree(&dir, hours_ago(73));
    assert_ne!(plan, preview(&vault, &[&item]));
    assert_ne!(apply(&vault, &plan, "3").code, 0);
    assert_eq!(vault.manifest("inbox", &item), record);
    assert!(vault.payload_path("inbox", &item, "one.txt").exists());
}

#[test]
fn invalid_or_incomplete_requests_and_changed_scope_leave_the_batch_intact() {
    let vault = TestVault::new("retention-refuse");
    let item = old_item(&vault, "one.txt");
    let plan = preview(&vault, &[&item]);
    for args in [
        vec!["--keep-days", "0"],
        vec!["--keep-days", "-1"],
        vec![&item, "--keep-days", "3"],
        vec![
            "--keep-days",
            "3",
            "--outcome",
            "deleted",
            "--approved",
            APPROVAL,
        ],
        vec!["--keep-days", "3", "--plan", &plan, "--outcome", "deleted"],
    ] {
        let out = vault.run(std::iter::once("close").chain(args));
        assert_ne!(out.code, 0, "{}", out.stdout);
    }
    assert_ne!(apply(&vault, &plan, "2").code, 0);
    let extra = old_item(&vault, "two.txt");
    assert_ne!(apply(&vault, &plan, "3").code, 0);
    let updated = preview(&vault, &[&item, &extra]);
    let changed = vault.payload_path("inbox", &extra, "two.txt");
    stamp(&changed, SystemTime::now());
    assert_ne!(apply(&vault, &updated, "3").code, 0);
    assert_eq!(fs::read_to_string(changed).unwrap(), CONTENT);
    assert_eq!(
        fs::read_to_string(vault.payload_path("inbox", &item, "one.txt")).unwrap(),
        CONTENT
    );
    assert!(vault.items("closed").is_empty());
}

#[test]
fn an_exclusion_cannot_be_dropped_between_preview_and_apply() {
    let vault = TestVault::new("retention-exclude");
    let keep = old_item(&vault, "keep.txt");
    let delete = old_item(&vault, "delete.txt");
    let args = ["close", "--keep-days", "3", "--exclude", &keep];
    let preview = vault.run(args);
    preview.assert_ok();
    let plan = preview
        .stdout
        .lines()
        .find_map(|s| s.strip_prefix("plan "))
        .unwrap();
    assert_ne!(apply(&vault, plan, "3").code, 0);
    vault
        .run(args.into_iter().chain([
            "--plan",
            plan,
            "--outcome",
            "deleted",
            "--approved",
            APPROVAL,
        ]))
        .assert_ok();
    assert_eq!(vault.only_item("inbox"), keep);
    assert_eq!(vault.only_item("closed"), delete);
}

#[test]
fn exact_names_are_required_for_payloads_and_exclusions() {
    let vault = TestVault::new("retention-names");
    let item = old_item(&vault, "one.txt");
    let plan = preview(&vault, &[&item]);
    let typo = vault.run(["close", "--keep-days", "3", "--exclude", "missing"]);
    assert_ne!(typo.code, 0);
    let original = vault.payload_path("inbox", &item, "one.txt");
    let renamed = original.with_file_name("renamed.txt");
    fs::rename(&original, &renamed).unwrap();
    stamp(original.parent().unwrap(), hours_ago(73));
    preview(&vault, &[]);
    assert_ne!(apply(&vault, &plan, "3").code, 0);
    assert_eq!(fs::read_to_string(renamed).unwrap(), CONTENT);
}
