//! `qshelf --llm-guide` — the embedded agent guide, intercepted before
//! clap like troll's and genie's: it must print before any vault exists
//! and only in its exact forms.

mod common;

use common::TestVault;

#[test]
fn llm_guide_prints_the_agent_guide_without_a_vault() {
    let vault = TestVault::new("llm-guide");
    let out = vault.run(["--llm-guide"]);
    out.assert_ok();
    for needle in [
        "qshelf for agents",
        "qshelf put",
        "qshelf restore",
        "qshelf close",
        "qshelf doctor",
        "Exit codes",
        "payload-integrity",
        "vault-filesystem-unsupported",
        "QSHELF_ROOT",
    ] {
        assert!(
            out.stdout.contains(needle),
            "missing `{needle}`:\n{}",
            out.stdout
        );
    }
    // The version line names the running binary.
    assert!(
        out.stdout
            .contains(&format!("qshelf {} — LLM guide", env!("CARGO_PKG_VERSION"))),
        "{}",
        &out.stdout[..120]
    );
}

#[test]
fn llm_guide_json_wraps_the_same_text() {
    let vault = TestVault::new("llm-guide-json");
    let out = vault.run(["--llm-guide", "--json"]);
    out.assert_ok();
    assert!(out.stdout.contains("\"version\":\""), "{}", out.stdout);
    assert!(out.stdout.contains("# qshelf for agents"), "{}", out.stdout);
    // --json first is the same exact form.
    let out = vault.run(["--json", "--llm-guide"]);
    out.assert_ok();
    assert!(out.stdout.contains("\"guide\":\""), "{}", out.stdout);
}

#[test]
fn llm_guide_other_forms_fall_through_to_clap_errors() {
    let vault = TestVault::new("llm-guide-forms");
    // Unknown companions are not silently swallowed.
    let out = vault.run(["--llm-guide", "--full"]);
    assert_eq!(out.code, 2, "stderr:\n{}", out.stderr);
    let out = vault.run(["put", "--llm-guide"]);
    assert_eq!(out.code, 2, "stderr:\n{}", out.stderr);
    // Beside --no-color it still prints.
    let out = vault.run(["--no-color", "--llm-guide"]);
    out.assert_ok();
    assert!(out.stdout.contains("qshelf for agents"), "{}", out.stdout);
}

/// What the terminal actually shows, with any SGR sequences removed.
fn visible(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for c in chars.by_ref() {
                if c == 'm' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[test]
fn help_is_a_compact_reference_page_with_the_guide_first() {
    let vault = TestVault::new("help-layout");
    let out = vault.run(["--help"]);
    out.assert_ok();
    let page = visible(&out.stdout);
    // No block art in help: the banner belongs to the bare front door.
    assert!(!page.contains('█'), "help carries the banner:\n{page}");
    assert!(
        page.starts_with(&format!("qshelf v{}", env!("CARGO_PKG_VERSION"))),
        "help must open with the tool and its version:\n{page}"
    );
    let guide = page.find("qshelf --llm-guide").expect("guide line");
    let usage = page.find("Usage:").expect("usage line");
    assert!(guide < usage, "the guide must come before Usage:\n{page}");
    for needle in ["Examples:", "Exit codes:", "qshelf put", "qshelf doctor"] {
        assert!(page.contains(needle), "missing `{needle}`:\n{page}");
    }
    // One screen, one width: no line runs past the reference page width.
    for line in page.lines() {
        assert!(
            line.chars().count() <= 80,
            "help line over 80 columns ({}): {line:?}",
            line.chars().count()
        );
    }
}

#[test]
fn short_help_keeps_the_guide_first_without_the_long_text() {
    let vault = TestVault::new("help-short");
    let out = vault.run(["-h"]);
    out.assert_ok();
    let page = visible(&out.stdout);
    let guide = page.find("qshelf --llm-guide").expect("guide line");
    let usage = page.find("Usage:").expect("usage line");
    assert!(guide < usage, "the guide must come before Usage:\n{page}");
    // The long paragraphs and Examples belong to --help only.
    assert!(!page.contains("Examples:"), "short help grew long:\n{page}");
    assert!(
        !page.contains("AGENTS (LLMs)"),
        "short help grew long:\n{page}"
    );
    for line in page.lines() {
        assert!(
            line.chars().count() <= 80,
            "help line over 80 columns ({}): {line:?}",
            line.chars().count()
        );
    }
}
