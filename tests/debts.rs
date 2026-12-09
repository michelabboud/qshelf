//! The two debts recorded in v0.1.0's close-out, paid and pinned.
//!
//! (a) hostile file names must round-trip — quarantinable AND restorable;
//! (b) two lanes racing on one item must produce an explanation, not an ENOENT.

mod common;

use common::TestVault;
use std::process::Child;

/// (a) A file whose name starts with `-` looks like a flag to every tool in the
/// chain: to clap, to the `mv` in the manifest's fallback line, and to whatever
/// the operator pastes it into.
#[test]
fn a_leading_dash_in_a_name_survives_the_whole_round_trip() {
    let vault = TestVault::new("debt-dash");
    let hostile = "-rf --force .env";
    let target = vault.write(hostile, "MUST_SURVIVE=1");

    // `--` is what stops clap reading the name as flags; the path is otherwise
    // an ordinary argument.
    let out = vault.run([
        "put",
        "--reason",
        "a name that reads like an argument",
        "--task",
        "dash",
        "--",
        hostile,
    ]);
    out.assert_ok().assert_never_leaks("MUST_SURVIVE=1");
    assert!(!target.exists(), "the original moved");

    let item = vault.only_item("inbox");
    assert!(vault.payload_path("inbox", &item, hostile).exists());

    // The fallback command in the manifest quotes it, so a paste is safe.
    let manifest = vault.manifest("inbox", &item);
    let restore_line = manifest
        .lines()
        .find(|l| l.starts_with("- restore: "))
        .expect("a restore line");
    // The whole path is quoted, not just the name — which is stronger: a
    // quoted absolute path cannot be read as a flag at all.
    assert!(
        restore_line.contains(&format!("{hostile}'")),
        "the fallback must quote a dash-leading name: {restore_line}"
    );
    assert_eq!(
        restore_line.matches('\'').count(),
        4,
        "both arguments are quoted: {restore_line}"
    );

    // And the round trip actually works.
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "MUST_SURVIVE=1",
        "byte-identical after the round trip"
    );
}

/// (a) The original debt: a newline in a name once made a file quarantinable
/// but never restorable. Tabs and pipes broke the manifest's table the same
/// way. All three, together, in one name.
#[test]
fn newlines_tabs_and_pipes_together_still_round_trip() {
    let vault = TestVault::new("debt-newline");
    // Windows-legal hostiles: an apostrophe (manifest + shell quoting),
    // a hash and spaces survive the whole round trip there; newline, tab
    // and pipe are refused by the filesystem, not round-tripped.
    let hostile = if cfg!(windows) {
        "danger's name with #spaces .env"
    } else {
        "danger\nname|with\ttabs and spaces .env"
    };
    let target = vault.write(hostile, "SECRET=preserved");

    vault
        .run([
            "put",
            "--reason",
            "every hostile character at once",
            "--",
            hostile,
        ])
        .assert_ok()
        .assert_never_leaks("SECRET=preserved");

    let item = vault.only_item("inbox");
    // The canonical head is still nine lines and the table still parses —
    // which is only observable through a successful restore.
    let manifest = vault.manifest("inbox", &item);
    assert_eq!(manifest.lines().take(9).count(), 9);
    assert_eq!(vault.index_rows().len(), 1, "one row, not two");

    vault.run(["restore", &item]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "SECRET=preserved"
    );
}

/// (a) Non-UTF-8 bytes in a name are representable on Linux, and qshelf
/// refuses them rather than recording them lossily — a documented, deliberate
/// limit rather than a silent rename. The refusal must point at the way out.
///
/// Linux-only, deliberately: macOS filesystems cannot even CREATE such a
/// name (`fs::write` fails with EILSEQ, code 92, measured on the macOS CI
/// runner in report 0006's wake), so the refusal is unreachable there — a
/// name the filesystem rejects needs no law. Same shape as the 0.3.0
/// per-platform assertion: the behaviour is asserted wherever it can occur.
#[cfg(target_os = "linux")]
#[test]
fn a_non_utf8_name_is_refused_with_the_hand_procedure_named() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let vault = TestVault::new("debt-utf8");
    let name = OsStr::from_bytes(b"latin\xE9.env");
    let path = vault.work.join(name);
    std::fs::write(&path, "still here").unwrap();

    let out = vault
        .qshelf()
        .args([
            OsStr::new("put"),
            OsStr::new("--reason"),
            OsStr::new("x"),
            OsStr::new("--"),
            path.as_os_str(),
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("law: name-must-be-utf8"), "{stderr}");
    assert!(
        stderr.contains("QUARANTINE.md §2"),
        "the refusal must name the hand procedure that still works: {stderr}"
    );
    assert!(path.exists(), "the file is untouched");
    assert!(vault.items("inbox").is_empty());
}

/// (b) Several lanes acting on one item at once. Exactly one wins; every loser
/// must be told what happened in words, not handed a bare ENOENT.
#[test]
fn racing_lanes_on_one_item_each_get_an_explanation_not_an_enoent() {
    const LANES: usize = 6;

    let vault = TestVault::new("debt-race");
    vault.write("contested.txt", "one item, many lanes");
    vault
        .run(["put", "contested.txt", "--reason", "about to be raced"])
        .assert_ok();
    let item = vault.only_item("inbox");

    let children: Vec<Child> = (0..LANES)
        .map(|_| {
            vault
                .qshelf()
                .args(["hold", &item])
                .stdout(std::process::Stdio::null())
                // Piped, not inherited: an inherited stderr goes to the test
                // harness and `wait_with_output` captures nothing.
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("spawning a lane")
        })
        .collect();

    let mut winners = 0;
    let mut losers = Vec::new();
    for child in children {
        let out = child.wait_with_output().unwrap();
        if out.status.success() {
            winners += 1;
        } else {
            losers.push(String::from_utf8_lossy(&out.stderr).into_owned());
        }
    }

    assert_eq!(winners, 1, "exactly one lane may win the move");
    assert_eq!(losers.len(), LANES - 1);

    for stderr in &losers {
        // Whichever way a loser lost — the item was already held, it was gone
        // from where it looked, or it vanished mid-rename — it must be told in
        // words that name the cause.
        // "vanished from" is the third explain_vanished shape: a lane that
        // looked during the cross-directory rename gap on Windows (the
        // source entry is unlinked before the destination links) finds
        // the item in no state at all, and is told exactly that.
        let explained = stderr.contains("another actor")
            || stderr.contains("vanished from")
            || stderr.contains("law: item-state")
            || stderr.contains("law: item-must-exist");
        assert!(explained, "a loser was not told what happened:\n{stderr}");
        assert!(
            !stderr.trim_end().ends_with("No such file or directory"),
            "a bare ENOENT reads like a bug in the tool:\n{stderr}"
        );
    }

    // The item is intact, in exactly one place, with its payload.
    assert_eq!(vault.only_item("held"), item);
    assert!(vault.items("inbox").is_empty());
    assert!(vault.payload_path("held", &item, "contested.txt").exists());
}

/// (b) The explanation says WHERE the item went when it can find out — which is
/// the difference between "something went wrong" and "another lane held it".
#[test]
fn the_explanation_names_the_state_the_item_moved_to() {
    let vault = TestVault::new("debt-race-where");
    vault.write("moved.txt", "x");
    vault.run(["put", "moved.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    // Simulate the other lane having already won: move the directory by hand,
    // exactly as a concurrent `hold` would have.
    std::fs::rename(
        vault.item_dir("inbox", &item),
        vault.item_dir("held", &item),
    )
    .unwrap();

    // A restore that had already resolved the item now finds it elsewhere.
    let out = vault.run(["restore", &item]);
    out.assert_ok();

    // And a hold of an already-held item explains itself rather than failing
    // obscurely.
    vault.write("second.txt", "x");
    vault
        .run(["put", "second.txt", "--reason", "x"])
        .assert_ok();
    let second = vault.only_item("inbox");
    vault.run(["hold", &second]).assert_ok();
    let out = vault.run(["hold", &second]);
    out.assert_refused("item-state");
    assert!(out.stderr.contains("already held"), "{}", out.stderr);
}
