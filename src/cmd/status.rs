//! `qshelf status` — the whole vault on one screen.
//!
//! Read-only, always. This is the verb that gets run against the real vault to
//! check the tool is alive, so it must be incapable of changing anything beyond
//! the layout assertion every invocation performs.

use crate::cmd::Ctx;
use crate::error::Result;
use crate::hash;
use crate::index;
use crate::manifest::Manifest;
use crate::timefmt;
use crate::vault::State;

pub fn run(ctx: &Ctx) -> Result<()> {
    let style = &ctx.style;
    println!(
        "{}",
        style.banner(
            &format!("qshelf {} — quarantine vault", env!("CARGO_PKG_VERSION")),
            &ctx.vault.root().display().to_string(),
        )
    );

    println!("  {}", style.dim("state     items        on disk"));

    let now = timefmt::now_unix();
    let mut total_items = 0_usize;
    let mut total_bytes = 0_u64;
    let mut oldest: Option<(String, i64)> = None;

    for state in State::ALL {
        let items = ctx.vault.items_in(state)?;
        let bytes: u64 = items.iter().map(|i| hash::disk_size(&i.dir)).sum();
        total_items += items.len();
        total_bytes += bytes;

        if state == State::Inbox {
            for item in &items {
                let age = std::fs::metadata(&item.dir)
                    .and_then(|m| m.modified())
                    .map(|t| now - timefmt::to_unix(t))
                    .unwrap_or(0);
                if oldest.as_ref().is_none_or(|(_, best)| age > *best) {
                    oldest = Some((item.name.clone(), age));
                }
            }
        }

        let count = format!(
            "{:>3} item{}",
            items.len(),
            if items.len() == 1 { " " } else { "s" }
        );
        let line = format!(
            "  {:<8} {count}   {:>10}",
            state.dir_name(),
            timefmt::fmt_size(bytes)
        );
        // Colour carries emphasis, never information: an inbox with items is
        // the one state that wants attention at a glance.
        if state == State::Inbox && !items.is_empty() {
            println!("{}", style.yellow(&line));
        } else {
            println!("{line}");
        }
    }

    // Padded before styling, so the column survives colour.
    println!(
        "{}",
        style.bold(&format!(
            "  {:<8} {:>3} item{}   {:>10}",
            "total",
            total_items,
            if total_items == 1 { " " } else { "s" },
            timefmt::fmt_size(total_bytes)
        ))
    );

    match &oldest {
        Some((name, age)) => {
            let reason = ctx
                .vault
                .find_item(name)
                .ok()
                .and_then(|item| Manifest::load(&item.manifest_path()).ok())
                .map(|m| m.reason)
                .unwrap_or_default();
            println!(
                "\n  {} {name} ({} old)",
                style.dim("oldest in inbox:"),
                timefmt::fmt_age(*age)
            );
            if !reason.is_empty() {
                println!("  {} {reason}", style.dim("                "));
            }
        }
        None => println!("\n  {}", style.dim("inbox is clear")),
    }

    let rows = index::rows(&ctx.vault)?.len();
    println!(
        "  {} {rows} row{} · {}",
        style.dim("ledger:"),
        if rows == 1 { "" } else { "s" },
        ctx.vault.index_path().display()
    );

    // The derived index: present or absent, and whether it agrees with the
    // filesystem. Disagreement is not an error — it is a `reindex` away — but
    // it must be visible rather than quietly wrong.
    let db_path = ctx.vault.root().join(crate::ledger::FILE_NAME);
    if db_path.exists() {
        match crate::ledger::Ledger::open(ctx.vault.root()).and_then(|l| l.count()) {
            Ok(indexed) if indexed as usize == total_items => println!(
                "  {} {indexed} row{} · in step with the manifests · {}",
                style.dim("index:"),
                if indexed == 1 { "" } else { "s" },
                db_path.display()
            ),
            Ok(indexed) => println!(
                "  {} {}",
                style.dim("index:"),
                style.yellow(&format!(
                    "{indexed} rows for {total_items} items on disk — STALE; run `qshelf reindex`"
                ))
            ),
            Err(e) => println!(
                "  {} {}",
                style.dim("index:"),
                style.yellow(&format!("unreadable ({e}) — run `qshelf reindex --drop`"))
            ),
        }
    } else {
        println!(
            "  {} none yet · the manifests are the record; `qshelf reindex` builds one",
            style.dim("index:")
        );
    }

    // The warning channel names itself here, once — never per operation.
    println!("  {} {}", style.dim("warn:"), ctx.warner.describe());

    if total_items == 0 {
        println!("\n{}", style.green("nothing is set aside."));
    }
    Ok(())
}
