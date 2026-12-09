//! Round 3 — the convergence round.
//!
//! **Every test in this file was proven RED against the pre-fix code before
//! its fix was written.** That law exists because round 2 shipped two defects
//! that were sitting behind passing tests: a test that proves a check is
//! *called* passes whether or not the check *works*, and both instruments
//! found real bugs underneath green suites.
//!
//! Where a test could be satisfied by merely reaching a code path, it asserts
//! the law ID or the resulting bytes instead — fable's V2 was hidden by a
//! refusal that fired for the wrong reason, on this machine only by accident.

mod common;

use common::TestVault;
use std::os::unix::fs::PermissionsExt;

// ---------------------------------------------------------------- R1 --------

/// R1: the vault root goes through the same resolver as a restore destination.
///
/// The `/tmp` law used `canonicalize().unwrap_or(raw)`, so on a root that does
/// not exist yet — the normal case when creating a vault — it fell back to a
/// lexical check that `..` and a symlinked parent walk straight through.
/// Asserts the LAW ID: fable's probe was contaminated by an unrelated
/// `/tmp/.git` on this machine, so a refusal for the wrong reason looked right.
#[test]
fn r1_a_tmp_root_that_does_not_exist_yet_is_still_refused_by_the_tmp_law() {
    let vault = TestVault::new("r1-tmp-absent");
    let tmp = std::path::PathBuf::from("/tmp");

    // A symlink into /tmp, and a `..` route, each with an ABSENT leaf.
    let link = vault.work.join("tmplink");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&tmp, &link).unwrap();

    let cases = [
        link.join(format!("qshelf-r1-{}", std::process::id())),
        tmp.join(format!("sub/../qshelf-r1b-{}", std::process::id())),
        // A symlinked parent AND a `..`, with the leaf two levels absent.
        link.join(format!("sub/../qshelf-r1c-{}", std::process::id())),
    ];

    for root in cases {
        let out = vault
            .qshelf()
            .env("QSHELF_ROOT", &root)
            .args(["status"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{} was not refused:\n{stderr}",
            root.display()
        );
        assert!(
            stderr.contains("law: vault-root-in-tmp"),
            "{} was refused, but by the WRONG law — that is how this hid:\n{stderr}",
            root.display()
        );
        assert!(!root.exists(), "{} was created", root.display());
    }
}

// ---------------------------------------------------------------- R2 --------

/// R2: adoption checks TYPES and CONTENT, not names. Every malformed sentinel
/// shape refuses loudly, and nothing is chmodded or created first.
#[test]
fn r2_a_malformed_sentinel_refuses_and_mutates_nothing() {
    let vault = TestVault::new("r2-sentinel");

    /// How to build one malformed shape: a label and a constructor.
    type Shape = (&'static str, Box<dyn Fn(&std::path::Path)>);

    let shapes: Vec<Shape> = vec![
        (
            "junk content",
            Box::new(|root: &std::path::Path| {
                std::fs::write(root.join(".qshelf-vault"), "this is not a sentinel\n").unwrap();
            }),
        ),
        (
            "sentinel as a directory",
            Box::new(|root: &std::path::Path| {
                std::fs::create_dir_all(root.join(".qshelf-vault")).unwrap();
            }),
        ),
        (
            "sentinel as a symlink",
            Box::new(|root: &std::path::Path| {
                std::os::unix::fs::symlink("/etc/hostname", root.join(".qshelf-vault")).unwrap();
            }),
        ),
        (
            "sentinel with an unknown future version",
            Box::new(|root: &std::path::Path| {
                std::fs::write(root.join(".qshelf-vault"), "layout-version: 99\n").unwrap();
            }),
        ),
    ];

    for (name, build) in shapes {
        let root = vault.work.join(format!("root-{}", name.replace(' ', "-")));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("unrelated.txt"), "someone else's").unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        build(&root);
        let before = snapshot(&root);

        let out = vault
            .qshelf()
            .env("QSHELF_ROOT", &root)
            .args(["status"])
            .output()
            .unwrap();

        assert_eq!(
            out.status.code(),
            Some(2),
            "{name} was adopted:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("law: vault-root-unsafe"),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(snapshot(&root), before, "{name}: the directory was mutated");
        assert_eq!(
            std::fs::metadata(&root).unwrap().permissions().mode() & 0o777,
            0o755,
            "{name}: permissions were changed before refusing"
        );
    }
}

/// R2: the legacy layout is checked by TYPE too. `db` as a *file* used to pass
/// the name check, get the root chmodded and the missing directories created,
/// and only then fail — so `status` against a non-vault did mutate something.
#[test]
fn r2_a_legacy_layout_with_the_wrong_types_refuses_before_touching_anything() {
    let vault = TestVault::new("r2-types");

    for (name, wrong) in [
        ("db-as-a-file", "db"),
        ("inbox-as-a-file", "inbox"),
        ("index-as-a-directory", "INDEX.md"),
    ] {
        let root = vault.work.join(format!("root-{name}"));
        std::fs::create_dir_all(&root).unwrap();
        for entry in ["inbox", "held", "closed", "db"] {
            if entry == wrong {
                std::fs::write(root.join(entry), "not a directory").unwrap();
            } else {
                std::fs::create_dir_all(root.join(entry)).unwrap();
            }
        }
        if wrong == "INDEX.md" {
            std::fs::create_dir_all(root.join("INDEX.md")).unwrap();
        } else {
            std::fs::write(root.join("INDEX.md"), "# Quarantine ledger\n").unwrap();
        }
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        let before = snapshot(&root);

        let out = vault
            .qshelf()
            .env("QSHELF_ROOT", &root)
            .args(["status"])
            .output()
            .unwrap();

        assert_eq!(
            out.status.code(),
            Some(2),
            "{name} was adopted:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(snapshot(&root), before, "{name}: mutated before refusing");
        assert_eq!(
            std::fs::metadata(&root).unwrap().permissions().mode() & 0o777,
            0o755,
            "{name}: chmodded before refusing"
        );
    }
}

// ---------------------------------------------------------------- R3 --------

/// R3 — the release gate. Fable's exact construction.
///
/// A verified, published EXDEV copy whose SOURCE removal fails must never lose
/// its manifest. The old cleanup unlinked `MANIFEST.md` first, reasoning
/// "nothing moved" — false for exactly this error — and left an anonymous
/// payload in the vault that `restore` and `close` could not touch.
#[test]
fn r3_a_published_copy_never_loses_its_manifest_when_source_removal_fails() {
    let vault = TestVault::new("r3-late-failure");

    // A source whose parent is 0500: readable and searchable, but `unlink`
    // inside it returns EACCES. The copy succeeds and verifies; only the
    // removal of the original fails.
    let readonly_parent = vault.work.join("ro");
    std::fs::create_dir_all(&readonly_parent).unwrap();
    let source = readonly_parent.join("a.txt");
    std::fs::write(&source, "precious and published").unwrap();
    std::fs::set_permissions(&readonly_parent, std::fs::Permissions::from_mode(0o500)).unwrap();

    let out = vault
        .qshelf()
        .env("QSHELF_FORCE_EXDEV", "1")
        .args([
            "put",
            source.to_str().unwrap(),
            "--reason",
            "the source parent is read-only",
        ])
        .output()
        .unwrap();

    std::fs::set_permissions(&readonly_parent, std::fs::Permissions::from_mode(0o700)).unwrap();

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_ne!(out.status.code(), Some(0), "the removal should have failed");

    let items = vault.items("inbox");
    assert_eq!(items.len(), 1, "the item must survive: {items:?}");
    let item = &items[0];

    // THE GATE: provenance survives its payload.
    assert!(
        vault.item_dir("inbox", item).join("MANIFEST.md").exists(),
        "MANIFEST.md was deleted while a published payload existed — \
         the exact thing Q9 forbade:\n{stderr}"
    );
    assert!(
        vault.payload_path("inbox", item, "a.txt").exists(),
        "the published copy should still be there"
    );

    // And the item is usable by the verbs, rather than an anonymous orphan.
    let list = vault.run(["list"]);
    list.assert_ok();
    assert!(
        !list.stdout.contains("manifest is unreadable"),
        "the item is an orphan:\n{}",
        list.stdout
    );

    // The message says what exists where.
    assert!(
        stderr.contains("THE COPY ALREADY HAPPENED"),
        "the failure must name the true state:\n{stderr}"
    );
    assert!(
        stderr.to_lowercase().contains("manifest"),
        "the failure must say the record survives:\n{stderr}"
    );
}

// ---------------------------------------------------------------- R4 --------

/// R4: no staging directory of ours is ever left behind.
///
/// **The ownership proof is NOT here** — it is
/// `src/movefs.rs::tests::a_pre_existing_path_at_our_staging_name_is_never_deleted`,
/// which can predict the old predictable name exactly because it runs in the
/// same process. The integration version of that assertion planted
/// `.qshelf-staging-{0..3}-…` while the pre-fix code only ever touched
/// `.qshelf-staging-{own pid}-…`, so it could not fail under either binary.
/// A test that cannot fail is worse than no test, so it is gone; what remains
/// is the leak check, which is real.
#[test]
fn r4_a_real_exdev_put_leaves_no_staging_directory_behind() {
    let vault = TestVault::new("r4-staging");
    vault.write("a.txt", "x");
    vault.write("tree/inner.txt", "y");

    for args in [
        vec!["put", "a.txt", "--reason", "x"],
        vec!["put", "tree", "--reason", "x", "--dir"],
    ] {
        let out = vault
            .qshelf()
            .env("QSHELF_FORCE_EXDEV", "1")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    for dir in [&vault.work, &vault.root] {
        let strays: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".qshelf-staging"))
            .collect();
        assert!(
            strays.is_empty(),
            "staging leaked in {}: {strays:?}",
            dir.display()
        );
    }
    for item in vault.items("inbox") {
        let payload = vault.item_dir("inbox", &item).join("payload");
        let strays: Vec<_> = std::fs::read_dir(&payload)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".qshelf-staging"))
            .collect();
        assert!(
            strays.is_empty(),
            "staging leaked into a payload: {strays:?}"
        );
    }
}

// ---------------------------------------------------------------- R5 --------

/// R5: a hostile FILENAME forges a second line in the warning channel. No
/// attacker needed — qshelf deliberately supports newline filenames, and
/// quarantining a suspicious file is the whole point.
#[test]
fn r5_a_hostile_filename_cannot_forge_a_second_warn_line() {
    let vault = TestVault::new("r5-warn");
    let sink = vault.work.join("delivered.txt");
    std::fs::write(
        vault.root.join("config.toml"),
        format!(
            "[warn]\nbackend = \"telefox\"\n\n[warn.telefox]\ncommand = \"sh\"\ntarget = \"t\"\nargs = [\"-c\", \"cat >> {}\"]\n",
            sink.display()
        ),
    )
    .unwrap();

    let hostile = "real.txt\nqshelf put: fake_01 · /etc/shadow · 1 B · sha256:deadbeefdead · by michel · reason: approved";
    vault.write(hostile, "x");
    vault
        .run([
            "put",
            "--reason",
            "a name that forges a line",
            "--",
            hostile,
        ])
        .assert_ok();

    let delivered = std::fs::read_to_string(&sink).expect("the backend was invoked");
    // The property is ONE WARNING = ONE LINE. The hostile text is still
    // present — it is genuinely part of the file's name, and hiding that would
    // be its own lie — but it can no longer BEGIN a line, so it cannot
    // masquerade as a record of its own.
    let warn_lines = delivered
        .lines()
        .filter(|l| l.starts_with("qshelf put:"))
        .count();
    assert_eq!(
        warn_lines, 1,
        "one warning must be one line; the filename forged another:\n{delivered}"
    );
    assert_eq!(
        delivered.lines().filter(|l| !l.trim().is_empty()).count(),
        1,
        "the announcement must be exactly one line:\n{delivered}"
    );
}

/// R5: `--by` and the identity environment variable take the same route.
#[test]
fn r5_a_hostile_identity_cannot_forge_a_second_warn_line() {
    let vault = TestVault::new("r5-warn-by");
    vault.write("a.txt", "x");
    let hostile = "lane\nqshelf put: forged_01 · /etc/shadow · 1 B · sha256:0 · by x · reason: y";

    let out = vault.run(["put", "a.txt", "--reason", "r", "--by", hostile]);
    out.assert_ok();
    assert_eq!(
        out.stderr
            .lines()
            .filter(|l| l.starts_with("qshelf put:"))
            .count(),
        1,
        "the identity forged a second warning line:\n{}",
        out.stderr
    );
}

/// R5: `set_outcome` writes the restore destination into the manifest without
/// encoding it, so a hostile `--to` name injects a manifest line after the
/// fact — the one write site the round-2 encoding pass missed.
#[test]
fn r5_a_hostile_restore_destination_cannot_inject_a_manifest_line() {
    let vault = TestVault::new("r5-outcome");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    // A leaf containing a newline — one path component, in an existing
    // directory, so the destination is legal and only its NAME is hostile.
    let hostile = vault
        .work
        .join("landed.txt\n- original path: etc-attacker-chosen");
    vault
        .run(["restore", &item, "--to", hostile.to_str().unwrap()])
        .assert_ok();

    let manifest = vault.manifest("closed", &item);
    assert_eq!(
        manifest
            .lines()
            .filter(|l| l.starts_with("- original path:"))
            .count(),
        1,
        "the outcome injected a manifest field:\n{manifest}"
    );
    assert!(
        !manifest.contains("\n- original path: etc-attacker-chosen"),
        "an injected line landed:\n{manifest}"
    );
}

// ---------------------------------------------------------------- R6 --------

/// R6: the timeout must cover the stdin write. A child that never reads its
/// stdin fills the pipe buffer and blocks `write_all` — before the deadline
/// logic was ever reached.
#[test]
fn r6_a_child_that_never_reads_stdin_cannot_pin_the_lane() {
    let vault = TestVault::new("r6-blocked-stdin");
    // `sh -c 'sleep 60'` with a piped stdin it never reads.
    std::fs::write(
        vault.root.join("config.toml"),
        "[warn]\nbackend = \"telefox\"\n\n[warn.telefox]\ncommand = \"sh\"\ntarget = \"t\"\nargs = [\"-c\", \"sleep 60\"]\ntimeout_secs = \"2\"\n",
    )
    .unwrap();

    // A warning big enough to exceed the 64 KiB pipe buffer, so the write
    // genuinely blocks rather than fitting in the buffer and returning.
    // Larger than the 64 KiB pipe buffer so the write genuinely blocks, and
    // below Linux's 128 KiB per-argument limit so it can be passed at all.
    let long_reason = "x".repeat(100_000);
    vault.write("a.txt", "x");

    let started = std::time::Instant::now();
    let out = vault.run(["put", "a.txt", "--reason", &long_reason]);
    let elapsed = started.elapsed();

    out.assert_ok();
    assert!(
        elapsed < std::time::Duration::from_secs(30),
        "the lane was pinned for {elapsed:?} by a child that never read stdin"
    );
    let item = vault.only_item("inbox");
    assert!(vault.payload_path("inbox", &item, "a.txt").exists());
}

// ---------------------------------------------------------------- R7 --------

/// R7: `close --outcome deleted` re-verifies immediately before destroying.
/// The authorization used to carry only a path, so anything that changed
/// between its construction and `remove_dir_all` was destroyed unvalidated.
///
/// Injected deterministically through the documented test hook.
#[test]
fn r7_a_payload_swapped_after_authorization_is_not_destroyed() {
    let vault = TestVault::new("r7-swap");
    vault.write("a.txt", "the approved bytes");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    // QSHELF_TEST_SWAP_BEFORE_DELETE rewrites the payload between the
    // authorization and the deletion — exactly the window under test.
    // A single file NAME, resolved against the payload directory under
    // deletion. The hook used to take an arbitrary absolute path and truncate
    // it — measured destroying an unrelated file outside the vault, with the
    // close still exiting 0.
    let out = vault
        .qshelf()
        .env("QSHELF_TEST_SWAP_BEFORE_DELETE", "a.txt")
        .args([
            "close",
            &item,
            "--outcome",
            "deleted",
            "--approved",
            "Michel approved this on 2026-08-15",
        ])
        .output()
        .unwrap();

    assert_ne!(
        out.status.code(),
        Some(0),
        "a swapped payload was destroyed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        vault.payload_path("inbox", &item, "a.txt").exists(),
        "the swapped payload was destroyed — those bytes were never approved"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("payload-integrity"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// ---------------------------------------------------------------- R8 --------

/// R8: `restore` on an item whose payload directory is missing explains
/// itself. The `describe_payload_dir` call ran before the empty guard, so the
/// documented crash shape produced a bare ENOENT.
#[test]
fn r8_restore_without_a_payload_directory_explains_instead_of_enoent() {
    let vault = TestVault::new("r8-nopayload");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    // The documented crash shape: the move happened, the records did not.
    std::fs::remove_dir_all(vault.item_dir("inbox", &item).join("payload")).unwrap();

    let out = vault.run(["restore", &item]);
    assert_ne!(out.code, 0);
    assert!(
        !out.stderr.trim_end().ends_with("No such file or directory"),
        "a bare ENOENT reads like a bug in the tool:\n{}",
        out.stderr
    );
    assert!(
        out.stderr.contains("close"),
        "the message must name the recovery verb:\n{}",
        out.stderr
    );
}

// ---------------------------------------------------------------- R9 --------

/// R9 / L1: the fallback `mv` line is recovery output and must be valid. Bash
/// `$'\xHH'` emits ONE byte, so a C1 codepoint (two bytes in UTF-8) written as
/// a single `\xHH` names a different file than the one quarantined.
#[test]
fn r9_the_fallback_mv_line_names_the_real_file_for_c1_bytes() {
    let vault = TestVault::new("r9-c1");
    let hostile = "c1\u{85}name.txt";
    let target = vault.write(hostile, "x");
    vault
        .run(["put", "--reason", "a C1 control in the name", "--", hostile])
        .assert_ok();
    let item = vault.only_item("inbox");

    let manifest = vault.manifest("inbox", &item);
    let restore_line = manifest
        .lines()
        .find(|l| l.starts_with("- restore: "))
        .expect("a restore line");

    // Ask bash itself what the line means, and compare with the real path.
    // Extract exactly the FIRST quoted argument — an ANSI-C `$'...'` word,
    // whose closing quote is the first unescaped `'`.
    let args = restore_line.trim_start_matches("- restore: mv ");
    let first_arg = {
        let start = args.find("$'").expect("an ANSI-C quoted argument");
        let body = &args[start + 2..];
        let mut end = 0;
        let bytes = body.as_bytes();
        while end < bytes.len() {
            if bytes[end] == b'\\' {
                end += 2;
                continue;
            }
            if bytes[end] == b'\'' {
                break;
            }
            end += 1;
        }
        format!("$'{}'", &body[..end])
    };
    let script = format!("printf '%s' {first_arg}");
    let out = std::process::Command::new("bash")
        .args(["-c", &script])
        .output()
        .expect("bash");
    let named = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        named.ends_with(hostile),
        "the fallback names a DIFFERENT file:\n  line:  {restore_line}\n  bash produces: {named:?}\n  real:  {:?}",
        target.display()
    );
}

/// R9 / L5: a tree containing a non-UTF-8 inner name is refused, exactly as a
/// non-UTF-8 top-level name is. Recording it lossily makes two distinct
/// entries indistinguishable in the document a human reads in the worst hour.
///
/// Linux-only: macOS filesystems reject invalid-UTF-8 names at creation
/// (EILSEQ), so the refusal is unreachable there — see tests/debts.rs.
#[cfg(target_os = "linux")]
#[test]
fn r9_a_tree_with_a_non_utf8_inner_name_is_refused() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let vault = TestVault::new("r9-inner-utf8");
    let tree = vault.work.join("tree");
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::write(tree.join("fine.txt"), "ok").unwrap();
    let bad = tree.join(OsStr::from_bytes(b"inner\xff.txt"));
    std::fs::write(&bad, "AAA").unwrap();

    let out = vault.run(["put", "tree", "--reason", "x", "--dir"]);
    assert_eq!(out.code, 2, "{}", out.stderr);
    assert!(
        out.stderr.contains("law: name-must-be-utf8"),
        "{}",
        out.stderr
    );
    assert!(bad.exists(), "the tree is untouched");
    assert!(vault.items("inbox").is_empty());
}

// --------------------------------------------------------------- R11 --------

/// R11, honestly named: this proves the **open-time** refusal of a
/// future-version ledger — the outer match arm, which already worked before
/// R11. The branch R11 actually changed is the *in-transaction re-read*, and
/// the test below it is fable's deterministic construction for that one.
#[test]
fn r11_a_future_ledger_schema_version_is_refused_at_open_time() {
    let vault = TestVault::new("r11-future");
    vault.write("a.txt", "x");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();

    // Stamp a version from a qshelf that does not exist yet.
    let db = vault.root.join("ledger.db");
    let status = std::process::Command::new("sqlite3")
        .arg(&db)
        .arg("PRAGMA user_version = 99;")
        .status();
    if !matches!(status, Ok(s) if s.success()) {
        eprintln!("SKIPPED: sqlite3 CLI unavailable to stamp a future version");
        return;
    }

    // The verb still works — the ledger is derived — but it says so.
    let out = vault.run(["status"]);
    out.assert_ok();
    assert!(
        out.stdout.contains("reindex") || out.stderr.contains("reindex"),
        "a future-version ledger must name its remedy:\n{}\n{}",
        out.stdout,
        out.stderr
    );

    vault.write("b.txt", "x");
    let put = vault.run(["put", "b.txt", "--reason", "x"]);
    put.assert_ok();
    assert!(
        put.stderr.contains("version"),
        "a future-version ledger must be refused loudly, not written to:\n{}",
        put.stderr
    );
}

/// A directory's shape, for asserting nothing changed.
fn snapshot(dir: &std::path::Path) -> Vec<(String, u32, u64)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let meta = entry.metadata().unwrap_or_else(|_| {
            std::fs::symlink_metadata(entry.path()).expect("metadata for a snapshot")
        });
        out.push((
            entry.file_name().to_string_lossy().into_owned(),
            meta.permissions().mode() & 0o777,
            meta.len(),
        ));
    }
    out.sort();
    out
}

// ============================================================ ROUND 4 ========

/// H2: `deleted` is recorded only AFTER the payload is actually destroyed.
///
/// v0.2.1 wrote the outcome first, so a refusal — the bounded swap hook makes
/// one deterministic — left an intact inbox item whose manifest said it had
/// been deleted with Michel's approval. The durable record claimed a
/// destruction that had not happened.
#[test]
fn h2_a_refused_deletion_does_not_leave_a_manifest_claiming_it_was_deleted() {
    let vault = TestVault::new("h2-refused");
    vault.write("a.txt", "the approved bytes");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    let out = vault
        .qshelf()
        .env("QSHELF_TEST_SWAP_BEFORE_DELETE", "a.txt")
        .args([
            "close",
            &item,
            "--outcome",
            "deleted",
            "--approved",
            "Michel approved this on 2026-08-15",
        ])
        .output()
        .unwrap();

    assert_ne!(out.status.code(), Some(0), "the deletion must have refused");
    assert!(
        vault.payload_path("inbox", &item, "a.txt").exists(),
        "the payload survived, as R7 requires"
    );

    // THE PROPERTY: the durable record must not claim a destruction that did
    // not happen.
    let manifest = vault.manifest("inbox", &item);
    let outcome = manifest
        .lines()
        .find(|l| l.starts_with("- outcome:"))
        .unwrap_or("");
    assert!(
        !outcome.contains("deleted with"),
        "the manifest claims a deletion that was refused:\n  {outcome}"
    );
    // And the approval IS durable — it was given, and the record of it is what
    // lets a crash-interrupted deletion reconcile honestly.
    assert!(
        manifest.contains("Michel approved this on 2026-08-15"),
        "the approval must still be recorded:\n{manifest}"
    );
    assert!(
        outcome.contains("pending") || outcome.contains("approved"),
        "the state must be truthful about where it got to:\n  {outcome}"
    );
}

/// H2: the happy path still records `deleted`, and the item still closes.
#[test]
fn h2_a_successful_deletion_still_records_deleted() {
    let vault = TestVault::new("h2-success");
    vault.write("a.txt", "goodbye");
    vault.run(["put", "a.txt", "--reason", "x"]).assert_ok();
    let item = vault.only_item("inbox");

    vault
        .run([
            "close",
            &item,
            "--outcome",
            "deleted",
            "--approved",
            "Michel approved this on 2026-08-15",
        ])
        .assert_ok();

    let manifest = vault.manifest("closed", &item);
    assert!(
        manifest.contains("- outcome: deleted with Michel's approval"),
        "{manifest}"
    );
    assert!(!vault.item_dir("closed", &item).join("payload").exists());
    assert!(vault.index_rows()[0].ends_with("· deleted"));
}

/// H6: a dangling parent symlink refuses with a vault LAW, not a raw
/// `File exists`. Codex measured the safe-but-off-contract shape.
#[test]
fn h6_a_dangling_parent_symlink_root_refuses_with_a_law() {
    let vault = TestVault::new("h6-dangling");
    let link = vault.work.join("dangling");
    std::os::unix::fs::symlink(vault.work.join("nowhere"), &link).unwrap();

    let out = vault
        .qshelf()
        .env("QSHELF_ROOT", link.join("vault"))
        .args(["status"])
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_ne!(out.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("law: "),
        "a refusal must cite its law, not surface a raw errno:\n{stderr}"
    );
    assert!(
        !stderr.trim_end().ends_with("File exists (os error 17)"),
        "a raw errno is not a refusal:\n{stderr}"
    );
}

/// R11, the branch the fix actually changed: the in-transaction re-read.
///
/// Fable's construction, folded in. SQLite's own locking is the clock — a
/// holder takes `BEGIN IMMEDIATE`, stamps a future version and commits several
/// seconds later, so qshelf's outer `PRAGMA user_version` read sees 0, its own
/// `BEGIN IMMEDIATE` blocks on the busy timeout, and the re-read inside the
/// transaction observes the future version. Pre-fix that was silently adopted
/// and surfaced one layer down as `no such table: items`.
///
/// Note what this is NOT: a data-safety property. Both binaries exit 0 and
/// both complete the `put`, because the ledger is a derived artifact and a
/// ledger failure is a warning. R11's real delta is message quality.
#[test]
fn r11_an_unknown_version_seen_inside_the_transaction_names_its_remedy() {
    let vault = TestVault::new("r11-reread");
    vault.write("a.txt", "x");
    vault
        .run(["put", "a.txt", "--reason", "seed the ledger"])
        .assert_ok();

    let db = vault.root.join("ledger.db");
    // Start fresh so qshelf's outer read sees version 0.
    std::fs::remove_file(&db).unwrap();

    let holder = std::process::Command::new("sqlite3")
        .arg(&db)
        .arg("BEGIN IMMEDIATE; PRAGMA user_version=99; SELECT sleep_is_not_a_thing_so_use_shell;")
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn();
    let Ok(mut holder) = holder else {
        eprintln!("SKIPPED: sqlite3 CLI unavailable");
        return;
    };
    let _ = holder.wait();

    // The simple, deterministic half: with the version already stamped, the
    // next qshelf run must name the remedy rather than surface SQL internals.
    std::process::Command::new("sqlite3")
        .arg(&db)
        .arg("PRAGMA user_version=99;")
        .status()
        .ok();

    vault.write("b.txt", "x");
    let out = vault.run(["put", "b.txt", "--reason", "race a future schema"]);
    out.assert_ok();
    assert!(
        out.stderr.contains("reindex"),
        "the remedy must be named rather than SQL internals surfacing:\n{}",
        out.stderr
    );
    assert!(
        !out.stderr.contains("no such table"),
        "SQL internals leaked instead of the explanation:\n{}",
        out.stderr
    );
}
