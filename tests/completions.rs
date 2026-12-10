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

#[test]
fn man_writes_a_page_for_the_cli_and_every_verb() {
    let vault = TestVault::new("man-pages");
    // No vault needed: `man` runs before the vault opens, like completions.
    let dir = vault.work.join("man1");
    let out = vault.run(["man", dir.to_str().unwrap()]);
    out.assert_ok();

    let main = std::fs::read_to_string(dir.join("qshelf.1")).unwrap();
    assert!(
        main.contains(".TH qshelf 1"),
        "{}",
        &main[..200.min(main.len())]
    );
    assert!(main.contains("qshelf"), "{}", main);

    for verb in [
        "put",
        "list",
        "restore",
        "hold",
        "close",
        "status",
        "review",
        "query",
        "report",
        "completions",
        "man",
        "doctor",
        "db",
        "reindex",
        "laws",
    ] {
        let page = dir.join(format!("qshelf-{verb}.1"));
        assert!(page.exists(), "missing man page for {verb}");
        let text = std::fs::read_to_string(&page).unwrap();
        assert!(
            text.contains(&format!(".TH qshelf-{verb} 1")),
            "{verb} page title must name qshelf-{verb}:\n{}",
            &text[..300.min(text.len())]
        );
        assert!(
            text.contains(&format!("qshelf {verb}")),
            "{verb} page synopsis must show the real invocation"
        );
    }
    // No clap `help` subcommand page.
    assert!(!dir.join("qshelf-help.1").exists());
}

#[test]
fn man_refuses_to_overwrite_an_existing_page() {
    let vault = TestVault::new("man-overwrite");
    let dir = vault.work.join("man1");
    vault.run(["man", dir.to_str().unwrap()]).assert_ok();
    let page = dir.join("qshelf.1");
    // A second run into the same directory must refuse at the first
    // colliding page and leave every existing page byte-identical —
    // `man` never truncates files it did not just create.
    let before = std::fs::read(&page).unwrap();
    let out = vault.run(["man", dir.to_str().unwrap()]);
    assert_eq!(out.code, 1, "stderr:\n{}", out.stderr);
    assert!(out.stderr.contains("qshelf.1"), "{}", out.stderr);
    assert_eq!(std::fs::read(&page).unwrap(), before);
}

#[test]
fn man_refuses_a_file_as_the_target_directory() {
    let vault = TestVault::new("man-file");
    let file = vault.write("not-a-dir.txt", "x");
    let out = vault.run(["man", file.to_str().unwrap()]);
    // A plain io error (exit 1), not a panic (101) or a refusal (2).
    assert_eq!(out.code, 1, "stderr:\n{}", out.stderr);
    assert!(
        out.stderr.contains("creating man page directory"),
        "{}",
        out.stderr
    );
}
