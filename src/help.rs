//! The front door and the long help page: the two curated screens.
//!
//! Bare `qshelf` opens the short front door; `qshelf --help` (and
//! `qshelf help`) opens the long page below. Both answer the question a
//! first run has — "what do I actually type, and what will it refuse to
//! do?" — grouped the way people think about the work, with the agent
//! guide first. Per-verb flag reference stays with clap
//! (`qshelf help <verb>`), which wraps it to the terminal since the
//! `wrap_help` feature was adopted (report 0010).
//!
//! Every line on both pages stays within 80 columns, in colour and
//! plain; the tests in this module and in `tests/dressing.rs` hold
//! that line.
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
        ("qshelf --llm-guide", "agent guide: verbs, codes, laws"),
        ("qshelf --llm-guide --json", "same guide as one JSON object"),
        ("qshelf skill <DIR>", "skill adapters for your harness"),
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
        ("qshelf list", "what is set aside"),
        ("qshelf status", "the whole vault on one screen"),
        ("qshelf query", "ask the index: system, task, date"),
        (
            "qshelf report --since <DATE>",
            "the close-out Quarantined section",
        ),
        ("qshelf laws", "every law, and why"),
        ("qshelf doctor", "prove the platform guarantees"),
        ("qshelf completions <SHELL>", "shell completions to stdout"),
        ("qshelf man <DIR>", "man pages into a directory"),
    ] {
        let _ = writeln!(b, "  {} {}", col(s, cmd), s.dim(what));
    }
    let _ = writeln!(b);

    let _ = writeln!(b, "{}", head(s, "MOVING THINGS ALONG"));
    for (cmd, what) in [
        ("qshelf review", "walk items: restore, hold, leave"),
        (
            "qshelf db <SOURCE> | --pg <DATABASE>",
            "database copy; source untouched",
        ),
        ("qshelf restore <ITEM>", "put it back; never overwrites"),
        ("qshelf hold <ITEM>", "keep it, still recoverable"),
        ("qshelf reindex", "rebuild the derived ledger"),
    ] {
        let _ = writeln!(b, "  {} {}", col(s, cmd), s.dim(what));
    }
    let _ = writeln!(b);

    let _ = writeln!(
        b,
        "  qshelf close --keep-days 3    Preview inbox cleanup, keeping 72 hours"
    );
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

/// One two-column section of a curated page: a heading, then rows.
fn section(b: &mut String, s: &Style, title: &str, rows: &[(&str, &str)]) {
    let _ = writeln!(b, "{}", head(s, title));
    for (cmd, what) in rows {
        let _ = writeln!(b, "  {} {}", col(s, cmd), s.dim(what));
    }
    let _ = writeln!(b);
}

/// The long page shown by `qshelf --help` and `qshelf help`.
///
/// Same contract as the front door: curated and grouped, agent guide
/// first, every verb findable, every line within 80 columns. What it
/// adds over the front door is the whole map — global options,
/// examples, exit codes — in one screen of sections. Per-verb flags
/// stay one level down (`qshelf help <verb>`).
pub fn long_help(s: &Style, unicode: bool, vault: &str) -> String {
    let mut b = banner(s, unicode);
    let _ = writeln!(b);

    section(
        &mut b,
        s,
        "FOR AGENTS (LLMs)",
        &[
            ("qshelf --llm-guide", "agent guide: verbs, codes, laws"),
            ("qshelf --llm-guide --json", "same guide as one JSON object"),
            ("qshelf skill <DIR>", "skill adapters for your harness"),
        ],
    );

    let _ = writeln!(b, "{}", head(s, "WHAT IT DOES"));
    for line in [
        "Set files aside in ~/.quarantine instead of deleting them.",
        "Validation runs first and alone; the move is the only mutating",
        "step of its phase. Only close --outcome deleted destroys, and",
        "it refuses without a written attestation naming Michel.",
        "",
        "That attestation is friction plus an audit record, not",
        "authentication. Anyone can write one; the words are kept in",
        "the manifest for Michel to read afterwards.",
    ] {
        if line.is_empty() {
            let _ = writeln!(b);
        } else {
            let _ = writeln!(b, "  {line}");
        }
    }
    let _ = writeln!(b);

    section(
        &mut b,
        s,
        "SET ASIDE",
        &[
            (
                "qshelf put <PATH> --reason \"...\"",
                "validate, move, record",
            ),
            ("qshelf restore <ITEM>", "put it back; never overwrites"),
            ("qshelf hold <ITEM>", "keep it, still recoverable"),
            ("qshelf close <ITEM>", "finish; the only destroying verb"),
        ],
    );

    section(
        &mut b,
        s,
        "LOOK",
        &[
            ("qshelf list", "what is set aside"),
            ("qshelf status", "the whole vault on one screen"),
            ("qshelf review", "walk items: restore, hold, leave"),
            ("qshelf query", "ask the index: system, task, date"),
            (
                "qshelf report --since <DATE>",
                "the close-out Quarantined section",
            ),
        ],
    );

    section(
        &mut b,
        s,
        "VAULT CARE",
        &[
            ("qshelf doctor", "prove the platform guarantees"),
            ("qshelf reindex", "rebuild the derived ledger"),
            ("qshelf db <SOURCE>", "database copy; source untouched"),
            ("qshelf laws", "every law, and why"),
        ],
    );

    section(
        &mut b,
        s,
        "EXTRAS",
        &[
            ("qshelf completions <SHELL>", "shell completions to stdout"),
            ("qshelf man <DIR>", "man pages into a directory"),
        ],
    );

    let _ = writeln!(b, "{}", head(s, "GLOBAL OPTIONS"));
    for (flag, what) in [
        ("--no-color", "no colour (also NO_COLOR, pipes)"),
        ("-h", "the short front door (bare qshelf)"),
        ("--help", "this long page"),
        ("-V, --version", "print the version"),
        ("--llm-guide [--json]", "agent guide; needs no vault"),
    ] {
        let _ = writeln!(b, "  {} {}", col(s, flag), s.dim(what));
    }
    let _ = writeln!(b);

    let _ = writeln!(b, "{}", head(s, "EXAMPLES"));
    for line in [
        "qshelf put /abs/path --reason \"why\" --task t1",
        "qshelf restore <ITEM>",
        "qshelf report --since 2026-12-01",
        "qshelf doctor",
    ] {
        let _ = writeln!(b, "  {}", s.green(line));
    }
    let _ = writeln!(
        b,
        "  {}",
        s.yellow("qshelf close <ITEM> --outcome deleted --approved \"<Michel's words>\"")
    );
    let _ = writeln!(
        b,
        "  {}",
        s.dim("The destroying one; refuses without the attestation above.")
    );
    let _ = writeln!(b);

    let _ = writeln!(b, "{}", head(s, "EXIT CODES"));
    for (code, what) in [
        ("0", "done"),
        ("1", "I/O or environment failure"),
        ("2", "refused — the tool working; read its law"),
        ("3", "integrity failure — stop and report"),
    ] {
        let _ = writeln!(b, "  {:<2} {}", code, s.dim(what));
    }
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
        s.dim("Per verb:"),
        s.green("qshelf help <verb>"),
        s.dim("· full guide:"),
        s.green("qshelf --llm-guide")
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

    fn assert_within_80(page: &str, what: &str) {
        for line in page.lines() {
            assert!(
                line.chars().count() <= 80,
                "{what} line over 80 columns ({}): {line:?}",
                line.chars().count()
            );
        }
    }

    #[test]
    fn both_curated_pages_stay_within_80_columns() {
        assert_within_80(
            &front_door(&Style::plain(), true, "/tmp/vault"),
            "front door",
        );
        assert_within_80(&long_help(&Style::plain(), true, "/tmp/vault"), "long help");
        assert_within_80(
            &long_help(&Style::plain(), false, "/tmp/vault"),
            "long help ascii",
        );
    }

    #[test]
    fn long_help_is_grouped_with_agents_first_and_exit_codes() {
        let out = long_help(&Style::plain(), false, "/tmp/vault");
        assert!(out.contains("Q S H E L F"), "the banner opens the page");
        let agents = out.find("FOR AGENTS (LLMs)").expect("agents section");
        let guide = out.find("qshelf --llm-guide").expect("guide line");
        let groups = out.find("SET ASIDE").expect("first verb group");
        assert!(agents < guide && guide < groups, "agents must come first");
        for needle in [
            "LOOK",
            "VAULT CARE",
            "EXTRAS",
            "GLOBAL OPTIONS",
            "EXAMPLES",
            "EXIT CODES",
            "WHERE THINGS LIVE",
        ] {
            assert!(out.contains(needle), "long help lacks `{needle}`");
        }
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
            "db",
        ] {
            assert!(
                out.contains(&format!("qshelf {verb}")),
                "long help never mentions `{verb}`"
            );
        }
    }

    #[test]
    fn long_help_colour_does_not_move_a_single_character() {
        let plain = long_help(&Style::plain(), true, "/tmp/vault");
        let painted = long_help(&Style::force_color(), true, "/tmp/vault");
        assert_eq!(visible(&painted), plain, "colour changed the layout");
        let opens = painted.matches("\x1b[").count();
        let resets = painted.matches("\x1b[0m").count();
        assert_eq!(opens - resets, resets, "unbalanced SGR in long help");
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
