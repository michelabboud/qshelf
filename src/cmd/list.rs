//! `qshelf list` — what is currently set aside.
//!
//! Reads manifests rather than the ledger, because the manifests are the truth.
//! A manifest that cannot be parsed is *shown*, not skipped: an item nobody can
//! explain must still be visible, or it becomes the thing everybody forgets.

use crate::cmd::Ctx;
use crate::error::Result;
use crate::hash;
use crate::manifest::Manifest;
use crate::timefmt;
use crate::vault::State;

pub fn run(ctx: &Ctx, state: State) -> Result<()> {
    let style = &ctx.style;
    // The filesystem is always the source. The derived index may answer faster,
    // but it is only ever consulted to CONFIRM what the walk already found —
    // never to decide what exists (ADR 0004).
    let items = ctx.vault.items_in(state)?;
    let indexed = index_rows_for(ctx, state);

    if items.is_empty() {
        println!(
            "{} is empty ({})",
            style.bold(state.dir_name()),
            ctx.vault.state_dir(state).display()
        );
        return Ok(());
    }

    println!(
        "{} — {} item{}{}",
        style.bold(state.dir_name()),
        items.len(),
        if items.len() == 1 { "" } else { "s" },
        match indexed {
            Some(n) if n == items.len() => String::new(),
            Some(n) => format!(
                " {}",
                style.yellow(&format!(
                    "(the derived index says {n} — it is stale; `qshelf reindex`)"
                ))
            ),
            None => format!(" {}", style.dim("(no derived index; read from disk)")),
        }
    );

    let now = timefmt::now_unix();
    for item in &items {
        let age = std::fs::metadata(&item.dir)
            .and_then(|m| m.modified())
            .map(|t| timefmt::fmt_age(now - timefmt::to_unix(t)))
            .unwrap_or_else(|_| "?".to_string());
        let size = timefmt::fmt_size(hash::disk_size(&item.payload_dir()));

        println!("\n{}", style.cyan(&item.name));
        match Manifest::load(&item.manifest_path()) {
            Ok(manifest) => {
                println!("  from   {}", manifest.original_path);
                println!("  age    {age}  ·  payload {size}");
                println!("  reason {}", first_line(&manifest.reason));
                if !manifest.outcome.trim().is_empty() {
                    println!("  outcome {}", manifest.outcome);
                }
            }
            Err(e) => {
                // Deliberately loud, deliberately not fatal.
                println!("  age    {age}  ·  payload {size}");
                println!(
                    "  {} its manifest is unreadable ({e}) — the payload is still here and still restorable by hand",
                    style.red("!")
                );
            }
        }
    }
    Ok(())
}

/// How many rows the derived index holds for this state, if it is readable.
/// `None` means "no usable index", which the caller states plainly rather than
/// hiding.
fn index_rows_for(ctx: &Ctx, state: State) -> Option<usize> {
    if !ctx.vault.root().join(crate::ledger::FILE_NAME).exists() {
        return None;
    }
    let ledger = crate::ledger::Ledger::open(ctx.vault.root()).ok()?;
    let counts = ledger.counts_by_state().ok()?;
    Some(
        counts
            .iter()
            .find(|(name, _, _)| name == state.dir_name())
            .map(|(_, count, _)| *count as usize)
            .unwrap_or(0),
    )
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("").trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_line_of_a_reason_is_listed() {
        assert_eq!(first_line("  why\nmore detail\n"), "why");
        assert_eq!(first_line(""), "");
    }
}
