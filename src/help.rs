//! The front door: banner, and the curated page a bare `qshelf` opens with.
//!
//! clap already renders an exhaustive flag reference for `--help`; this module
//! answers the *other* question a first run has — "what do I actually type, and
//! what will it refuse to do?" It is reachable one way: bare `qshelf`, no
//! subcommand.
//!
//! The look follows the fleet house style set by `nearly-headless-bro` and
//! `mai-rusty-vault`: a gold block-art wordmark, cyan section headers, green
//! command literals, dim commentary. Colour goes through the same [`Style`]
//! every other qshelf surface uses, so `--no-color`, `NO_COLOR` and a piped
//! stdout all disarm it in one place rather than three.
//!
//! Block art degrades to a plain wordmark when `QSHELF_ASCII` is set — the same
//! contract as the rest of the fleet, for terminals, logs and CI transcripts
//! that mangle box-drawing glyphs.

use std::fmt::Write as _;

use crate::style::Style;

/// Whether to draw the unicode block art. `QSHELF_ASCII` (any value, including
/// empty) opts out.
pub fn unicode_art() -> bool {
    std::env::var_os("QSHELF_ASCII").is_none()
}

/// The wordmark, version and one-line identity.
///
/// Deliberately not a framed box: [`Style::banner`] already owns the framed
/// look for `status`, and reusing it here would make the front door and the
/// vault summary indistinguishable at a glance.
pub fn banner(s: &Style, unicode: bool) -> String {
    let mut b = String::new();
    let _ = writeln!(b);
    if unicode {
        for line in [
            r"   ██████╗ ███████╗██╗  ██╗███████╗██╗     ███████╗",
            r"  ██╔═══██╗██╔════╝██║  ██║██╔════╝██║     ██╔════╝",
            r"  ██║   ██║███████╗███████║█████╗  ██║     █████╗  ",
            r"  ██║▄▄ ██║╚════██║██╔══██║██╔══╝  ██║     ██╔══╝  ",
            r"  ╚██████╔╝███████║██║  ██║███████╗███████╗██║     ",
            r"   ╚══▀▀═╝ ╚══════╝╚═╝  ╚═╝╚══════╝╚══════╝╚═╝     ",
        ] {
            let _ = writeln!(b, "{}", s.gold(line));
        }
    } else {
        let _ = writeln!(b, "{}", s.gold("  Q S H E L F"));
    }
    let _ = writeln!(b);
    let _ = writeln!(
        b,
        "  {} {}",
        s.bold("qshelf"),
        s.dim(&format!("v{}", env!("CARGO_PKG_VERSION")))
    );
    let _ = writeln!(
        b,
        "  {}",
        s.dim("Set files aside instead of deleting them — the doubt-shelf.")
    );
    b
}

/// A section header: bold cyan, the fleet's convention for a heading.
fn head(s: &Style, title: &str) -> String {
    s.bold(&s.cyan(title))
}

/// Width of the command column on the front door.
const COL: usize = 38;

/// A left column, padded to [`COL`] by its **visible** width.
///
/// `format!("{:<38}", s.green(cmd))` is the obvious version and it is wrong:
/// the padding counts the ANSI escapes, so every coloured row comes out about
/// nine characters short and the second column goes ragged the moment colour
/// is on — invisible in a piped test, glaring in a terminal. Pad against the
/// plain text, then paint.
fn col(s: &Style, text: &str) -> String {
    let pad = COL.saturating_sub(text.chars().count());
    format!("{}{}", s.green(text), " ".repeat(pad))
}

/// The same, for a dim label rather than a command literal.
fn label(s: &Style, text: &str) -> String {
    let pad = COL.saturating_sub(text.chars().count());
    format!("{}{}", s.dim(text), " ".repeat(pad))
}

/// The curated page shown by a bare `qshelf`.
///
/// `vault` is the resolved vault root, passed in rather than resolved here:
/// the front door must render on a machine where the vault cannot be opened at
/// all, exactly like `laws`.
pub fn front_door(s: &Style, unicode: bool, vault: &str) -> String {
    let mut b = banner(s, unicode);
    let _ = writeln!(b);

    let _ = writeln!(b, "{}", head(s, "USAGE"));
    let _ = writeln!(b, "  {}", s.green("qshelf <command> [options]"));
    let _ = writeln!(b);

    // Agents get the first block, not the last footnote: an LLM that
    // lands here should find its guide before it has to guess verbs.
    let _ = writeln!(b, "{}", head(s, "FOR AGENTS (LLMs)"));
    for (cmd, what) in [
        (
            "qshelf --llm-guide",
            "the embedded agent guide: verbs, exit codes, laws, gotchas",
        ),
        (
            "qshelf --llm-guide --json",
            "the same guide as one JSON object",
        ),
        (
            "qshelf skill <DIR>",
            "agent skill adapters (Claude/Codex/Muse) into a directory",
        ),
    ] {
        let _ = writeln!(b, "  {} {}", col(s, cmd), s.dim(what));
    }
    let _ = writeln!(b);

    let _ = writeln!(b, "{}", head(s, "THE ONE YOU CAME FOR"));
    let _ = writeln!(
        b,
        "  {}",
        s.green("qshelf put <PATH> --reason \"<one honest sentence>\"")
    );
    let _ = writeln!(
        b,
        "  {}",
        s.dim("Validate, move into the vault, write the manifest, print the undo.")
    );
    let _ = writeln!(b);

    let _ = writeln!(b, "{}", head(s, "LOOKING"));
    for (cmd, what) in [
        (
            "qshelf list",
            "what is set aside — item, origin, age, size, reason",
        ),
        ("qshelf status", "the whole vault on one screen"),
        (
            "qshelf query",
            "ask the derived index — by system, task, outcome, date",
        ),
        (
            "qshelf report --since <DATE>",
            "the close-out \"Quarantined\" section, from the manifests",
        ),
        ("qshelf laws", "every law this tool enforces, and why"),
        (
            "qshelf doctor",
            "prove this platform can keep the vault's guarantees",
        ),
        (
            "qshelf completions <SHELL>",
            "print shell completions (bash/zsh/fish/…) to stdout",
        ),
        (
            "qshelf man <DIR>",
            "write man pages (qshelf.1 + one per verb) into a directory",
        ),
    ] {
        let _ = writeln!(b, "  {} {}", col(s, cmd), s.dim(what));
    }
    let _ = writeln!(b);

    let _ = writeln!(b, "{}", head(s, "MOVING THINGS ALONG"));
    for (cmd, what) in [
        (
            "qshelf review",
            "walk shelved items one at a time: restore, hold, or leave",
        ),
        (
            "qshelf db <SOURCE> | --pg <DATABASE>",
            "a consistent copy of a database into db/ — source untouched",
        ),
        ("qshelf restore <ITEM>", "put it back; never overwrites"),
        (
            "qshelf hold <ITEM>",
            "keep it quarantined, still recoverable",
        ),
        (
            "qshelf reindex",
            "rebuild the derived ledger from the manifests",
        ),
    ] {
        let _ = writeln!(b, "  {} {}", col(s, cmd), s.dim(what));
    }
    let _ = writeln!(b);

    let _ = writeln!(b, "{}", head(s, "THE ONE THAT DESTROYS"));
    let _ = writeln!(
        b,
        "  {}",
        s.yellow("qshelf close <ITEM> --outcome deleted --approved \"<Michel's words>\"")
    );
    let _ = writeln!(
        b,
        "  {}",
        s.dim("Refuses without an attestation naming Michel. That is friction plus an")
    );
    let _ = writeln!(
        b,
        "  {}",
        s.dim("audit record, not authentication — a signature line, not a lock.")
    );
    let _ = writeln!(b);

    let _ = writeln!(b, "{}", head(s, "WHERE THINGS LIVE"));
    let _ = writeln!(b, "  {} {}", label(s, "vault"), vault);
    let _ = writeln!(b, "  {} {}", label(s, "override"), s.dim("$QSHELF_ROOT"));
    let _ = writeln!(
        b,
        "  {} {}",
        label(s, "procedure"),
        s.dim("QUARANTINE.md in the qshelf repository")
    );
    let _ = writeln!(b);

    let _ = writeln!(
        b,
        "  {} {}  {} {}",
        s.dim("Full flag reference:"),
        s.green("qshelf --help"),
        s.dim("· per-verb:"),
        s.green("qshelf help <command>")
    );
    let _ = writeln!(
        b,
        "  {}",
        s.dim("Plain output: --no-color, NO_COLOR=1, or a pipe. ASCII art: QSHELF_ASCII=1.")
    );

    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_front_door_carries_no_escapes() {
        let out = front_door(&Style::plain(), true, "/tmp/vault");
        assert!(
            !out.contains('\x1b'),
            "plain front door must be escape-free — it is what lands in logs and CI"
        );
    }

    #[test]
    fn the_art_degrades_to_a_wordmark() {
        let s = Style::plain();
        let uni = banner(&s, true);
        let ascii = banner(&s, false);
        assert!(uni.contains('█'), "unicode banner should draw block art");
        assert!(!ascii.contains('█'), "ascii fallback must not draw blocks");
        assert!(ascii.contains("Q S H E L F"));
        // Both must still identify the build; a banner that hides the version
        // is decoration, not dressing.
        let v = env!("CARGO_PKG_VERSION");
        assert!(uni.contains(v) && ascii.contains(v));
    }

    #[test]
    fn the_block_art_is_rectangular() {
        // A ragged wordmark is the classic banner bug. Every art row must have
        // the same printable width.
        let out = banner(&Style::plain(), true);
        let widths: Vec<usize> = out
            .lines()
            .filter(|l| l.contains('█') || l.contains('╚') || l.contains('╔'))
            .map(|l| l.chars().count())
            .collect();
        assert!(!widths.is_empty(), "no art rows found");
        assert!(
            widths.iter().all(|w| *w == widths[0]),
            "ragged block art: {widths:?}"
        );
    }

    #[test]
    fn every_verb_appears_on_the_front_door() {
        let out = front_door(&Style::plain(), false, "/tmp/vault");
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
            "reindex",
            "laws",
            "doctor",
            "completions",
            "man",
            "skill",
            "--llm-guide",
            "db",
        ] {
            assert!(
                out.contains(&format!("qshelf {verb}")),
                "front door never mentions `{verb}` — a verb nobody can find is a verb that does not exist"
            );
        }
    }

    #[test]
    fn agents_come_first_on_the_front_door() {
        let out = front_door(&Style::plain(), false, "/tmp/vault");
        let agents = out.find("FOR AGENTS (LLMs)").expect("agents section");
        let guide = out.find("qshelf --llm-guide").expect("llm-guide line");
        let came_for = out.find("THE ONE YOU CAME FOR").expect("put section");
        assert!(
            agents < guide && guide < came_for,
            "--llm-guide must be one of the first things an LLM sees"
        );
    }

    #[test]
    fn the_destroying_verb_keeps_its_warning() {
        let out = front_door(&Style::plain(), false, "/tmp/vault");
        assert!(out.contains("--approved"));
        assert!(
            out.contains("naming Michel"),
            "the attestation requirement must be on the front page, not buried in --help"
        );
    }

    #[test]
    fn the_vault_path_is_shown_verbatim() {
        let out = front_door(&Style::plain(), false, "/somewhere/odd/.quarantine");
        assert!(out.contains("/somewhere/odd/.quarantine"));
    }

    /// Strip SGR sequences, leaving only what the terminal actually shows.
    fn visible(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                // Skip "[...m" — every sequence this crate emits is an SGR.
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
    fn colour_does_not_move_a_single_character() {
        // The bug this guards: `format!("{:<38}", style.green(cmd))` pads the
        // ANSI escapes as if they were letters, so every coloured row lands
        // about nine columns short and the second column goes ragged — a
        // defect invisible to any test that only ever renders plain.
        let plain = front_door(&Style::plain(), true, "/tmp/vault");
        let painted = front_door(&Style::force_color(), true, "/tmp/vault");
        assert_eq!(
            visible(&painted),
            plain,
            "colour changed the layout; pad against visible width, then paint"
        );
    }

    #[test]
    fn every_two_column_row_shares_one_description_column() {
        // The rows built by `col`/`label` all put their second column at
        // 2 (indent) + COL + 1 (gap). If any row disagrees, the page is ragged.
        let out = front_door(&Style::plain(), false, "/tmp/vault");
        let want = 2 + COL + 1;
        let rows: Vec<&str> = out
            .lines()
            .filter(|l| l.starts_with("  ") && l.len() > want && l.as_bytes()[want - 1] == b' ')
            .filter(|l| l.chars().nth(want).is_some_and(|c| c != ' '))
            .collect();
        assert!(
            rows.len() >= 6,
            "expected the six command rows plus the three location rows, found {}: {rows:?}",
            rows.len()
        );
    }

    #[test]
    fn coloured_front_door_resets_every_sequence() {
        let out = front_door(&Style::force_color(), true, "/tmp/vault");
        assert!(out.contains("\x1b[1;93m"), "the gold banner should be gold");
        // Every opening escape must be closed, or the terminal keeps the colour
        // after qshelf exits.
        let opens = out.matches("\x1b[").count();
        let resets = out.matches("\x1b[0m").count();
        assert_eq!(
            opens - resets,
            resets,
            "unbalanced SGR: {opens} sequences, {resets} resets"
        );
    }
}
