//! `qshelf skill <DIR>` — generated harness adapters. The procedure is
//! harness-agnostic; these files are the per-CLI loading surfaces,
//! generated from the binary like `man` pages so they cannot drift.

mod common;

use common::TestVault;

#[test]
fn skill_writes_generic_and_per_harness_adapters() {
    let vault = TestVault::new("skill-gen");
    let dir = vault.work.join("skills");
    let out = vault.run(["skill", dir.to_str().unwrap()]);
    out.assert_ok();

    for relative in [
        "SKILL.md",
        "claude/SKILL.md",
        "codex/SKILL.md",
        "muse/SKILL.md",
        "AGENTS.md",
    ] {
        assert!(dir.join(relative).exists(), "missing adapter {relative}");
    }

    let generic = std::fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(generic.contains("qshelf put"), "{}", &generic[..200]);
    assert!(
        generic.contains("--approved"),
        "attestation rule must be in the body"
    );
    assert!(
        !generic.starts_with("---"),
        "the generic adapter carries no frontmatter"
    );

    let claude = std::fs::read_to_string(dir.join("claude/SKILL.md")).unwrap();
    assert!(
        claude.starts_with("---\nname: quarantine\n"),
        "{}",
        &claude[..120]
    );
    assert!(
        claude.contains("description:"),
        "frontmatter needs a trigger description"
    );
}

#[test]
fn skill_refuses_to_overwrite_without_force_and_regenerates_with_it() {
    let vault = TestVault::new("skill-force");
    let dir = vault.work.join("skills");
    vault.run(["skill", dir.to_str().unwrap()]).assert_ok();
    let before = std::fs::read(dir.join("SKILL.md")).unwrap();

    // Second run without --force: refuse the whole set, write nothing.
    let out = vault.run(["skill", dir.to_str().unwrap()]);
    assert_eq!(out.code, 1, "stderr:\n{}", out.stderr);
    assert!(out.stderr.contains("already exist"), "{}", out.stderr);
    assert_eq!(std::fs::read(dir.join("SKILL.md")).unwrap(), before);

    // With --force the set regenerates (same bytes: generation is pure).
    let out = vault.run(["skill", "--force", dir.to_str().unwrap()]);
    out.assert_ok();
    assert_eq!(std::fs::read(dir.join("SKILL.md")).unwrap(), before);
}
