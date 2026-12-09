//! The warning channel: what it says, where it goes, and what it never does.

mod common;

use common::TestVault;

/// Quarantine one file and return its item name — the newest in the inbox,
/// since these tests deliberately accumulate several.
fn quarantine(vault: &TestVault, name: &str, contents: &str, reason: &str) -> String {
    vault.write(name, contents);
    vault
        .run(["put", name, "--reason", reason, "--task", "warn-test"])
        .assert_ok();
    vault.items("inbox").pop().expect("the put created an item")
}

#[test]
fn put_restore_and_approved_deletion_each_announce_themselves() {
    let vault = TestVault::new("warn-events");
    let secret = "PASSWORD=hunter2";
    let item = quarantine(&vault, ".env", secret, "provenance is doubtful");

    // put
    vault.write("second.txt", "x");
    let put = vault.run([
        "put",
        "second.txt",
        "--reason",
        "the second one",
        "--task",
        "warn-test",
    ]);
    put.assert_ok().assert_never_leaks(secret);
    let line = warn_line(&put.stderr, "qshelf put:");
    assert!(line.contains("second.txt"), "{line}");
    assert!(line.contains("by test-lane"), "{line}");
    assert!(line.contains("reason: the second one"), "{line}");
    assert!(line.contains("sha256:"), "{line}");

    // restore
    let restore = vault.run(["restore", &item]);
    restore.assert_ok().assert_never_leaks(secret);
    let line = warn_line(&restore.stderr, "qshelf restore:");
    assert!(line.contains(&item), "{line}");
    assert!(line.contains("restored to"), "{line}");

    // approved deletion — the loudest one
    let doomed = quarantine(&vault, "doomed.txt", "goodbye", "to be deleted");
    let close = vault.run([
        "close",
        &doomed,
        "--outcome",
        "deleted",
        "--approved",
        "Michel approved this on 2026-08-15",
    ]);
    close.assert_ok().assert_never_leaks("goodbye");
    let line = warn_line(&close.stderr, "qshelf close --outcome deleted:");
    assert!(line.contains("PAYLOAD DELETED"), "{line}");
    assert!(line.contains("Michel approved this"), "{line}");
}

#[test]
fn a_warning_carries_metadata_and_never_contents() {
    let vault = TestVault::new("warn-hygiene");
    let secret = "AWS_SECRET_ACCESS_KEY=fake-canary-value-not-a-real-key";
    vault.write("creds.env", secret);
    let out = vault.run([
        "put",
        "creds.env",
        "--reason",
        "unclear whether still live",
        "--task",
        "hygiene",
    ]);
    out.assert_ok().assert_never_leaks(secret);
    out.assert_never_leaks("wJalrXUtnFEMI");

    let line = warn_line(&out.stderr, "qshelf put:");
    assert!(!line.contains('\n'), "a warning is one line");
    // Name, path, size, short hash, reason, who — and nothing else.
    assert!(line.contains("creds.env"));
    assert!(
        line.contains(" B ·") || line.contains("B ·"),
        "size: {line}"
    );
    assert!(line.contains("by test-lane"));
    // The hash is shortened, so even a full-hash grep of the payload fails.
    let short = line
        .split("sha256:")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .unwrap();
    assert_eq!(short.len(), 12, "hash is shortened to 12 chars: {short}");
}

#[test]
fn hold_does_not_announce_because_nothing_left_the_vault() {
    let vault = TestVault::new("warn-hold");
    let item = quarantine(&vault, "a.txt", "x", "still deciding");
    let out = vault.run(["hold", &item]);
    out.assert_ok();
    assert!(
        !out.stderr.contains("qshelf hold:"),
        "hold is an internal state change, not an event worth paging about: {}",
        out.stderr
    );
}

#[test]
#[cfg(unix)]
fn a_configured_backend_receives_the_message_on_stdin() {
    // A stand-in for the telefox CLI: `sh -c 'cat >> <file>'` proves the
    // message really reaches the child's stdin, which is how a CLI without a
    // {message} placeholder would receive it.
    let vault = TestVault::new("warn-backend");
    let sink = vault.work.join("delivered.txt");
    std::fs::write(
        vault.root.join("config.toml"),
        format!(
            "[warn]\nbackend = \"telefox\"\n\n[warn.telefox]\ncommand = \"sh\"\ntarget = \"dm:michel\"\nargs = [\"-c\", \"cat >> {}\"]\n",
            sink.display()
        ),
    )
    .unwrap();

    vault.write("a.txt", "payload contents that must not travel");
    vault
        .run([
            "put",
            "a.txt",
            "--reason",
            "delivery test",
            "--task",
            "warn",
        ])
        .assert_ok();

    let delivered = std::fs::read_to_string(&sink).expect("the backend was invoked");
    assert!(delivered.contains("qshelf put:"), "{delivered}");
    assert!(delivered.contains("delivery test"), "{delivered}");
    assert!(
        !delivered.contains("payload contents that must not travel"),
        "the channel must never carry contents: {delivered}"
    );
}

#[test]
#[cfg(unix)]
fn a_target_placeholder_is_substituted_into_the_argument_template() {
    let vault = TestVault::new("warn-target");
    let sink = vault.work.join("args.txt");
    // `sh -c 'printf "%s\n" "$0" >> file' <target>` records the expanded target.
    std::fs::write(
        vault.root.join("config.toml"),
        format!(
            "[warn]\nbackend = \"telefox\"\n\n[warn.telefox]\ncommand = \"sh\"\ntarget = \"chat-4242\"\nargs = [\"-c\", \"printf '%s' \\\"$0\\\" >> {}\", \"{{target}}\"]\n",
            sink.display()
        ),
    )
    .unwrap();

    vault.write("a.txt", "x");
    vault
        .run(["put", "a.txt", "--reason", "target test", "--task", "warn"])
        .assert_ok();

    assert_eq!(
        std::fs::read_to_string(&sink).expect("the backend was invoked"),
        "chat-4242"
    );
}

#[test]
fn a_failing_warning_never_fails_the_quarantine() {
    let vault = TestVault::new("warn-failure");
    std::fs::write(
        vault.root.join("config.toml"),
        "[warn]\nbackend = \"telefox\"\n\n[warn.telefox]\ncommand = \"qshelf-no-such-binary\"\ntarget = \"x\"\nargs = [\"--send\"]\n",
    )
    .unwrap();

    vault.write("a.txt", "precious");
    let out = vault.run(["put", "a.txt", "--reason", "the channel is broken"]);

    // The quarantine SUCCEEDED, and says so, despite the channel failing.
    out.assert_ok();
    assert!(
        out.stderr.contains("THE QUARANTINE ITSELF SUCCEEDED"),
        "the failure must be loud and unambiguous: {}",
        out.stderr
    );
    let item = vault.only_item("inbox");
    assert!(vault.payload_path("inbox", &item, "a.txt").exists());
    // And the file really moved.
    assert!(!vault.work.join("a.txt").exists());
}

#[test]
fn a_telefox_backend_without_a_template_says_so_and_refuses_to_guess() {
    let vault = TestVault::new("warn-noargs");
    std::fs::write(
        vault.root.join("config.toml"),
        "[warn]\nbackend = \"telefox\"\n",
    )
    .unwrap();

    let status = vault.run(["status"]);
    status.assert_ok();
    assert!(
        status.stderr.contains("inert"),
        "the config warning must appear: {}",
        status.stderr
    );
    assert!(
        status.stdout.contains("DISABLED"),
        "status must name the disabled channel: {}",
        status.stdout
    );

    // And an actual put still works, announcing on stderr as always.
    vault.write("a.txt", "x");
    let out = vault.run(["put", "a.txt", "--reason", "still works"]);
    out.assert_ok();
    assert!(out.stderr.contains("qshelf put:"));
    assert!(out.stderr.contains("will not guess"), "{}", out.stderr);
}

#[test]
fn status_names_the_warning_channel_without_nagging_per_operation() {
    let vault = TestVault::new("warn-status");

    let status = vault.run(["status"]);
    status.assert_ok();
    assert!(
        status.stdout.contains("warn: stderr only"),
        "{}",
        status.stdout
    );

    std::fs::write(
        vault.root.join("config.toml"),
        "[warn]\nbackend = \"telefox\"\n\n[warn.telefox]\ncommand = \"true\"\ntarget = \"dm:michel\"\nargs = [\"--send\"]\n",
    )
    .unwrap();
    let status = vault.run(["status"]);
    status.assert_ok();
    assert!(
        status.stdout.contains("telefox → dm:michel"),
        "{}",
        status.stdout
    );

    // The per-operation output does NOT repeat the channel configuration.
    vault.write("a.txt", "x");
    let out = vault.run(["put", "a.txt", "--reason", "no nagging"]);
    out.assert_ok();
    assert!(
        !out.stdout.contains("telefox → dm:michel"),
        "the channel must not be re-announced per operation: {}",
        out.stdout
    );
}

#[test]
fn a_config_the_parser_does_not_understand_degrades_instead_of_blocking() {
    // v0.2.0 aborted every verb — including `restore` — when config.toml did
    // not parse. A file whose only job is choosing where warning lines go
    // could lock an operator out of their own vault at 3am, and the tool that
    // would have explained the problem was the one refusing to run.
    let vault = TestVault::new("warn-badconfig");
    std::fs::write(vault.root.join("config.toml"), "[warn]\nbackend = stderr\n").unwrap();

    // Every verb still works.
    for args in [vec!["status"], vec!["list"], vec!["laws"]] {
        let out = vault.run(args.clone());
        out.assert_ok();
    }

    // And the problem is stated loudly, with its line number.
    let out = vault.run(["status"]);
    out.assert_ok();
    assert!(out.stderr.contains("line 2"), "{}", out.stderr);
    assert!(out.stderr.contains("quoted string"), "{}", out.stderr);
    assert!(
        out.stderr.contains("every verb still works"),
        "the degradation must be explicit: {}",
        out.stderr
    );
    assert!(
        out.stdout.contains("warn: stderr only"),
        "it degrades to the default channel: {}",
        out.stdout
    );

    // Most importantly: a file can still be set aside, and recovered.
    vault.write("precious.txt", "must remain recoverable");
    vault
        .run([
            "put",
            "precious.txt",
            "--reason",
            "config is broken, work is not",
        ])
        .assert_ok();
    let item = vault.only_item("inbox");
    vault.run(["restore", &item]).assert_ok();
    assert_eq!(
        std::fs::read_to_string(vault.work.join("precious.txt")).unwrap(),
        "must remain recoverable"
    );
}

#[test]
fn a_duplicate_key_or_unknown_table_is_rejected_rather_than_merged() {
    let vault = TestVault::new("warn-dupes");

    for (config, expected) in [
        (
            "[warn]\nbackend = \"stderr\"\nbackend = \"telefox\"\n",
            "set twice",
        ),
        ("[warn]\nbackend = \"stderr\"\n\n[warn]\n", "appears twice"),
        // `[warning]` used to be ignored in full, silently disabling the
        // channel the operator thought they had configured.
        ("[warning]\nbackend = \"telefox\"\n", "is not a table"),
    ] {
        std::fs::write(vault.root.join("config.toml"), config).unwrap();
        let out = vault.run(["status"]);
        // Rejected — but degraded, never fatal.
        out.assert_ok();
        assert!(
            out.stderr.contains(expected),
            "{config:?} gave {}",
            out.stderr
        );
        assert!(out.stdout.contains("warn: stderr only"), "{}", out.stdout);
    }
}

#[test]
fn a_template_asking_for_the_message_in_argv_is_a_config_error() {
    // argv is readable by every process on the machine through `ps`, and a
    // warning line carries paths and the operator's reason.
    let vault = TestVault::new("warn-argv");
    std::fs::write(
        vault.root.join("config.toml"),
        "[warn]\nbackend = \"telefox\"\n\n[warn.telefox]\ncommand = \"true\"\ntarget = \"x\"\nargs = [\"--text\", \"{message}\"]\n",
    )
    .unwrap();

    let out = vault.run(["status"]);
    out.assert_ok();
    assert!(
        out.stderr.contains("must not contain `{message}`"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr.contains("ps"),
        "the reason must be given: {}",
        out.stderr
    );
    assert!(out.stdout.contains("warn: stderr only"));
}

#[track_caller]
fn warn_line<'a>(stderr: &'a str, prefix: &str) -> &'a str {
    stderr
        .lines()
        .find(|l| l.starts_with(prefix))
        .unwrap_or_else(|| panic!("no `{prefix}` warning in:\n{stderr}"))
}
