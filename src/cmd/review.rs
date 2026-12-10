//! `qshelf review` — walk shelved items at close-out, one at a time.
//! Default walk: the inbox. `--state held` walks the held backlog instead
//! (restore/leave only — holding again would be theatre).
//!
//! The procedure's review step done by hand is three separate commands per
//! item (`list` to see it, then `restore` or `hold`, repeat) — which is why
//! it gets skipped. This verb puts the item, its provenance, and the choice
//! on one screen: restore it back, hold it deliberately, or leave it for
//! the next pass. `q` stops; EOF on stdin stops the same way, so a piped
//! answer script and a human at a terminal drive identical code.
//!
//! Deliberately absent: any way to delete. Review decides what is still
//! doubted; destruction keeps its own awkward, attested verb (`close
//! --outcome deleted`) and never becomes a mid-walk keystroke.

use std::io::{BufRead, Write};

use crate::cmd::size;
use crate::cmd::{Ctx, detail};
use crate::error::{Error, Result};
use crate::manifest::Manifest;
use crate::timefmt;
use crate::vault::State;

#[derive(Default)]
struct Tally {
    restored: usize,
    held: usize,
    left: usize,
    failed: usize,
    stopped_early: bool,
}

enum Answer {
    Restore,
    Hold,
    Leave,
    Quit,
}

pub fn run(ctx: &Ctx, state: State) -> Result<()> {
    let style = &ctx.style;
    let items = ctx.vault.items_in(state)?;
    if items.is_empty() {
        println!(
            "{} {}",
            style.bold(&format!("{} is empty", state.dir_name())),
            style.dim("— nothing to review"),
        );
        return Ok(());
    }

    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let now = timefmt::now_unix();
    let mut tally = Tally::default();

    for (index, item) in items.iter().enumerate() {
        let age = std::fs::metadata(&item.dir)
            .and_then(|m| m.modified())
            .map(|t| timefmt::fmt_age(now - timefmt::to_unix(t)))
            .unwrap_or_else(|_| "?".to_string());
        let usage = size::usage(&item.payload_dir());
        let size = format!(
            "{}{}",
            timefmt::fmt_size(usage.bytes),
            size::unreadable_note(&usage)
        );
        let manifest = Manifest::load(&item.manifest_path());

        println!("\n{}", style.cyan(&item.name));
        match &manifest {
            Ok(m) => {
                detail(style, "from", &m.original_path);
                detail(style, "age", &format!("{age}  ·  payload {size}"));
                detail(
                    style,
                    "reason",
                    m.reason.lines().next().unwrap_or("").trim(),
                );
                detail(style, "undo", &format!("qshelf restore {}", item.name));
            }
            Err(e) => {
                // No provenance, no restore/hold offer: the only honest
                // choices are leave it (loudly) or stop.
                detail(style, "age", &format!("{age}  ·  payload {size}"));
                println!(
                    "  {} its manifest is unreadable ({e}) — it can only be left for hand repair",
                    style.red("!")
                );
            }
        }

        let readable = manifest.is_ok();
        // Holding is an inbox action; a held item is already held, so its
        // walk offers restore/leave/quit only.
        let can_hold = readable && state == State::Inbox;
        let answer = loop {
            let prompt = if !readable {
                "[l]eave (Enter)  [q]uit — manifest unreadable"
            } else if can_hold {
                "[r]estore  [h]old  [l]eave (Enter)  [q]uit"
            } else {
                "[r]estore  [l]eave (Enter)  [q]uit"
            };
            print!("  {prompt} > ");
            std::io::stdout()
                .flush()
                .map_err(|e| Error::io("flushing the review prompt", e))?;
            let mut line = String::new();
            let read = input
                .read_line(&mut line)
                .map_err(|e| Error::io("reading your review answer", e))?;
            if read == 0 {
                // EOF: a piped script ran out, or a terminal closed. Stop
                // walking; everything not yet shown stays where it is.
                break Answer::Quit;
            }
            match parse_answer(line.trim(), readable, can_hold) {
                Some(answer) => break answer,
                None => {
                    println!(
                        "  {}",
                        style.yellow(if !readable {
                            "? — answer l or q"
                        } else if can_hold {
                            "? — answer r, h, l, or q"
                        } else {
                            "? — answer r, l, or q"
                        })
                    );
                }
            }
        };

        match answer {
            Answer::Quit => {
                tally.left += items.len() - index;
                tally.stopped_early = true;
                break;
            }
            Answer::Leave => tally.left += 1,
            Answer::Restore => {
                match super::restore::run(
                    ctx,
                    super::restore::Args {
                        item: item.name.clone(),
                        to: None,
                        dry_run: false,
                    },
                ) {
                    Ok(()) => tally.restored += 1,
                    Err(e) => {
                        // The verb already printed its refusal context; say
                        // which item it belonged to and keep walking.
                        tally.failed += 1;
                        eprintln!("  {} {e}", style.red("review: restore failed —"));
                    }
                }
            }
            Answer::Hold => match super::close::hold(ctx, &item.name) {
                Ok(()) => tally.held += 1,
                Err(e) => {
                    tally.failed += 1;
                    eprintln!("  {} {e}", style.red("review: hold failed —"));
                }
            },
        }
    }

    println!("\n{}", style.bold("review complete"));
    detail(style, "restored", &tally.restored.to_string());
    detail(style, "held", &tally.held.to_string());
    detail(style, "left", &tally.left.to_string());
    if tally.failed > 0 {
        detail(style, "failed", &tally.failed.to_string());
    }
    if tally.stopped_early {
        println!(
            "  {}",
            style.dim(&format!(
                "stopped early — the rest of {} was not reviewed",
                state.dir_name()
            ))
        );
    }
    // A walk in which an action failed did not do what was asked: say so
    // in the exit status too, so a piped answer script cannot read a
    // refused restore as success (M7). Every other item was still walked.
    if tally.failed > 0 {
        return Err(Error::env(format!(
            "review finished, but {} action{} failed — see the errors above; those items were not moved",
            tally.failed,
            if tally.failed == 1 { "" } else { "s" }
        )));
    }
    Ok(())
}

fn parse_answer(text: &str, can_restore: bool, can_hold: bool) -> Option<Answer> {
    match text.to_lowercase().as_str() {
        "q" | "quit" => Some(Answer::Quit),
        "l" | "leave" | "" => Some(Answer::Leave),
        "r" | "restore" if can_restore => Some(Answer::Restore),
        "h" | "hold" if can_hold => Some(Answer::Hold),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_parse_and_unreadable_items_cannot_be_acted_on() {
        assert!(matches!(
            parse_answer("r", true, true),
            Some(Answer::Restore)
        ));
        assert!(matches!(
            parse_answer("HOLD", true, true),
            Some(Answer::Hold)
        ));
        assert!(matches!(parse_answer("", true, true), Some(Answer::Leave)));
        assert!(matches!(
            parse_answer("q", false, false),
            Some(Answer::Quit)
        ));
        assert!(parse_answer("r", false, false).is_none());
        assert!(parse_answer("h", false, false).is_none());
        // Held walk: restore offered, hold not (already held).
        assert!(matches!(
            parse_answer("r", true, false),
            Some(Answer::Restore)
        ));
        assert!(parse_answer("h", true, false).is_none());
        assert!(parse_answer("delete", true, true).is_none());
        assert!(parse_answer("x", true, true).is_none());
    }
}
