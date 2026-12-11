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
fn help_is_a_grouped_long_page_with_the_guide_first() {
    let vault = TestVault::new("help-layout");
    for form in [["--help"], ["help"]] {
        let out = vault.run(form);
        out.assert_ok();
        let page = visible(&out.stdout);
        // The banner opens help, as it opens the front door.
        assert!(page.contains('█'), "help lost its banner:\n{page}");
        assert!(
            page.contains(&format!("qshelf v{}", env!("CARGO_PKG_VERSION"))),
            "help must name the tool and its version:\n{page}"
        );
        let guide = page.find("qshelf --llm-guide").expect("guide line");
        let groups = page.find("SET ASIDE").expect("verb groups");
        assert!(
            guide < groups,
            "the guide must come before the verbs:\n{page}"
        );
        for needle in [
            "FOR AGENTS (LLMs)",
            "WHAT IT DOES",
            "LOOK",
            "VAULT CARE",
            "GLOBAL OPTIONS",
            "EXAMPLES",
            "EXIT CODES",
            "qshelf put",
            "qshelf doctor",
            "qshelf close",
        ] {
            assert!(page.contains(needle), "missing `{needle}`:\n{page}");
        }
        // One page, one width: no line runs past 80 columns. The vault
        // path is user data printed verbatim, so its line is exempt.
        for line in page.lines() {
            if line.trim_start().starts_with("vault") {
                continue;
            }
            assert!(
                line.chars().count() <= 80,
                "help line over 80 columns ({}): {line:?}",
                line.chars().count()
            );
        }
    }
}

#[test]
fn short_help_is_the_front_door_not_the_long_page() {
    let vault = TestVault::new("help-short");
    let out = vault.run(["-h"]);
    out.assert_ok();
    let page = visible(&out.stdout);
    let guide = page.find("qshelf --llm-guide").expect("guide line");
    let came_for = page.find("THE ONE YOU CAME FOR").expect("put section");
    assert!(guide < came_for, "the guide must come first:\n{page}");
    // The long page's extra sections belong to --help only.
    assert!(
        !page.contains("EXIT CODES"),
        "short help grew long:\n{page}"
    );
    assert!(
        !page.contains("GLOBAL OPTIONS"),
        "short help grew long:\n{page}"
    );
    for line in page.lines() {
        if line.trim_start().starts_with("vault") {
            continue;
        }
        assert!(
            line.chars().count() <= 80,
            "help line over 80 columns ({}): {line:?}",
            line.chars().count()
        );
    }
}
