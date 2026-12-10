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
    assert!(
        out.stderr.contains("--force"),
        "the refusal names the way out:\n{}",
        out.stderr
    );
    assert_eq!(std::fs::read(&page).unwrap(), before);
}

fn dir_names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn man_refuses_before_writing_anything_when_one_page_exists() {
    let vault = TestVault::new("man-partial");
    let dir = vault.work.join("man1");
    std::fs::create_dir_all(&dir).unwrap();
    // One page from somewhere else, late in the set.
    std::fs::write(dir.join("qshelf-reindex.1"), "not ours").unwrap();
    let out = vault.run(["man", dir.to_str().unwrap()]);
    assert_eq!(out.code, 1, "stderr:\n{}", out.stderr);
    assert_eq!(
        dir_names(&dir),
        vec!["qshelf-reindex.1".to_string()],
        "a refused run must not leave a partial set (or a staging directory) behind"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("qshelf-reindex.1")).unwrap(),
        "not ours"
    );
}

#[test]
fn man_force_regenerates_the_whole_set_without_leftovers() {
    let vault = TestVault::new("man-force");
    let dir = vault.work.join("man1");
    vault.run(["man", dir.to_str().unwrap()]).assert_ok();
    let pages = dir_names(&dir);
    let fresh = std::fs::read(dir.join("qshelf.1")).unwrap();
    std::fs::write(dir.join("qshelf.1"), "stale page from an old release").unwrap();

    let out = vault.run(["man", "--force", dir.to_str().unwrap()]);
    out.assert_ok();
    assert_eq!(std::fs::read(dir.join("qshelf.1")).unwrap(), fresh);
    assert_eq!(
        dir_names(&dir),
        pages,
        "the same set, and no staging directory left"
    );
}

#[test]
#[cfg(unix)]
fn man_force_replaces_a_symlinked_page_without_following_it() {
    let vault = TestVault::new("man-force-link");
    let dir = vault.work.join("man1");
    std::fs::create_dir_all(&dir).unwrap();
    let victim = vault.write("victim.txt", "must survive");
    common::make_symlink(&victim, dir.join("qshelf.1"));
    vault
        .run(["man", "--force", dir.to_str().unwrap()])
        .assert_ok();
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "must survive");
    let meta = std::fs::symlink_metadata(dir.join("qshelf.1")).unwrap();
    assert!(meta.is_file(), "the page replaced the link itself");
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
