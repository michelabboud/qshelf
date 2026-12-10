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
