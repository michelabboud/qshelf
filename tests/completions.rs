//! `qshelf completions <SHELL>` — generated from the clap tree, so the
//! script cannot drift from the CLI it completes.

mod common;

use common::TestVault;

#[test]
fn completions_print_a_script_for_each_shell() {
    let vault = TestVault::new("completions");

    let bash = vault.run(["completions", "bash"]);
    bash.assert_ok();
    assert!(bash.stdout.contains("qshelf"), "{}", bash.stdout);
    assert!(bash.stdout.contains("put"), "{}", bash.stdout);
    assert!(bash.stdout.contains("restore"), "{}", bash.stdout);

    let zsh = vault.run(["completions", "zsh"]);
    zsh.assert_ok();
    assert!(zsh.stdout.starts_with("#compdef"), "{}", zsh.stdout);

    let fish = vault.run(["completions", "fish"]);
    fish.assert_ok();
    assert!(fish.stdout.contains("complete"), "{}", fish.stdout);
}

#[test]
fn completions_rejects_an_unknown_shell() {
    let vault = TestVault::new("completions-bad");
    let out = vault.run(["completions", "tcsh"]);
    assert_eq!(out.code, 2, "stderr: {}", out.stderr);
}
