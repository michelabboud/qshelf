//! The dressing, asserted against the real binary.
//!
//! These run the built executable rather than calling `help::` directly,
//! because the thing being tested is what an operator actually sees: the
//! compact header is attached to clap's command in `main`, so a unit test
//! of the `help` module cannot prove it reaches `--help` at all. The
//! block-art banner belongs to the bare front door, not to help.

use std::process::Command;

fn qshelf() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_qshelf"));
    // Never let a test touch the operator's real vault, even for a help screen.
    c.env(
        "QSHELF_ROOT",
        std::env::temp_dir().join("qshelf-it-dressing-never-created"),
    );
    c
}

fn stdout_of(cmd: &mut Command) -> String {
    let out = cmd.output().expect("failed to run qshelf");
    assert!(
        out.status.success(),
        "exit {:?}, stderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("stdout was not utf-8")
}

#[test]
fn help_opens_with_a_compact_header_not_the_banner() {
    let out = stdout_of(qshelf().arg("--help"));
    assert!(
        !out.contains('█'),
        "--help must not carry the block-art banner; it belongs to the front door"
    );
    assert!(
        out.starts_with(&format!("qshelf v{}", env!("CARGO_PKG_VERSION"))),
        "--help must open with the tool and its version:\n{out}"
    );
    assert!(out.contains("qshelf --llm-guide"));
    // And it is still a help screen, not just decoration.
    assert!(out.contains("Commands:"));
    assert!(out.contains("--no-color"));
}

#[test]
fn the_front_door_carries_the_banner_and_ascii_drops_the_art() {
    let out = stdout_of(&mut qshelf());
    assert!(out.contains('█'), "the front door lost its banner");
    let out = stdout_of(qshelf().env("QSHELF_ASCII", "1"));
    assert!(!out.contains('█'), "QSHELF_ASCII must drop the block art");
    assert!(out.contains("Q S H E L F"), "the wordmark must survive");
    assert!(out.contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn a_bare_invocation_opens_the_front_door_not_a_flag_dump() {
    let out = stdout_of(&mut qshelf());
    assert!(out.contains("THE ONE YOU CAME FOR"));
    assert!(out.contains("THE ONE THAT DESTROYS"));
    // The attestation requirement belongs on the front page.
    assert!(out.contains("naming Michel"));
    // Every verb must be findable from the front door.
    for verb in [
        "put", "list", "restore", "hold", "close", "status", "reindex", "laws",
    ] {
        assert!(out.contains(&format!("qshelf {verb}")), "missing `{verb}`");
    }
}

#[test]
fn the_front_door_names_the_vault_it_would_use() {
    let out = stdout_of(&mut qshelf());
    assert!(
        out.contains("qshelf-it-dressing-never-created"),
        "the front door must report the resolved root, honouring QSHELF_ROOT"
    );
}

#[test]
fn piped_output_is_never_coloured() {
    // Every one of these captures stdout through a pipe, so `Style::detect`
    // must disarm on its own — colour is never load-bearing, and a help screen
    // redirected into a file must stay readable.
    for args in [vec!["--help"], vec![], vec!["--no-color", "--help"]] {
        let out = stdout_of(qshelf().args(&args));
        assert!(
            !out.contains('\x1b'),
            "escapes leaked into piped output for args {args:?}"
        );
    }
}
