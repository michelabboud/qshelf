//! `qshelf status` — the whole vault on one screen.
//!
//! Read-only, always. This is the verb that gets run against the real vault to
//! check the tool is alive, so it must be incapable of changing anything beyond
//! the layout assertion every invocation performs.

use crate::cmd::{Ctx, json_string};
use crate::error::Result;
use crate::hash;
use crate::index;
use crate::manifest::Manifest;
use crate::timefmt;
use crate::vault::State;

/// The derived index, summarised for both renderers.
enum IndexState {
    InStep(i64),
    Stale(i64),
    Unreadable(String),
    Absent,
}

impl IndexState {
    fn as_str(&self) -> &'static str {
        match self {
            IndexState::InStep(_) => "in-step",
            IndexState::Stale(_) => "stale",
            IndexState::Unreadable(_) => "unreadable",
            IndexState::Absent => "absent",
        }
    }
    fn rows(&self) -> Option<i64> {
        match self {
            IndexState::InStep(n) | IndexState::Stale(n) => Some(*n),
            IndexState::Unreadable(_) | IndexState::Absent => None,
        }
    }
}

pub fn run(ctx: &Ctx, json: bool) -> Result<()> {
    let style = &ctx.style;
    let now = timefmt::now_unix();

    // ---- Collect once, render either way ----------------------------------
    let mut per_state: Vec<(State, usize, u64)> = Vec::new();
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
        per_state.push((state, items.len(), bytes));
    }

    let oldest_reason = match &oldest {
        Some((name, _)) => ctx
            .vault
            .find_item(name)
            .ok()
            .and_then(|item| Manifest::load(&item.manifest_path()).ok())
            .map(|m| m.reason)
            .unwrap_or_default(),
        None => String::new(),
    };

    let ledger_rows = index::rows(&ctx.vault)?.len();

    let db_path = ctx.vault.root().join(crate::ledger::FILE_NAME);
    let index_state = if db_path.exists() {
        match crate::ledger::Ledger::open(ctx.vault.root()).and_then(|l| l.count()) {
            Ok(indexed) if indexed as usize == total_items => IndexState::InStep(indexed),
            Ok(indexed) => IndexState::Stale(indexed),
            Err(e) => IndexState::Unreadable(e.to_string()),
        }
    } else {
        IndexState::Absent
    };

    if json {
        return print_json(
            ctx,
            &per_state,
            total_items,
            total_bytes,
            &oldest,
            &oldest_reason,
            ledger_rows,
            &index_state,
        );
    }

    // ---- The human page -----------------------------------------------------
    println!(
        "{}",
        style.banner(
            &format!("qshelf {} — quarantine vault", env!("CARGO_PKG_VERSION")),
            &ctx.vault.root().display().to_string(),
        )
    );

    println!("  {}", style.dim("state     items        on disk"));

    for (state, count_items, bytes) in &per_state {
        let count = format!(
            "{:>3} item{}",
            count_items,
            if *count_items == 1 { " " } else { "s" }
        );
        let line = format!(
            "  {:<8} {count}   {:>10}",
            state.dir_name(),
            timefmt::fmt_size(*bytes)
        );
        // Colour carries emphasis, never information: an inbox with items is
        // the one state that wants attention at a glance.
        if *state == State::Inbox && *count_items > 0 {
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
            println!(
                "\n  {} {name} ({} old)",
                style.dim("oldest in inbox:"),
                timefmt::fmt_age(*age)
            );
            if !oldest_reason.is_empty() {
                println!("  {} {oldest_reason}", style.dim("                "));
            }
        }
        None => println!("\n  {}", style.dim("inbox is clear")),
    }

    println!(
        "  {} {ledger_rows} row{} · {}",
        style.dim("ledger:"),
        if ledger_rows == 1 { "" } else { "s" },
        ctx.vault.index_path().display()
    );

    // The derived index: present or absent, and whether it agrees with the
    // filesystem. Disagreement is not an error — it is a `reindex` away — but
    // it must be visible rather than quietly wrong.
    match &index_state {
        IndexState::InStep(indexed) => println!(
            "  {} {indexed} row{} · in step with the manifests · {}",
            style.dim("index:"),
            if *indexed == 1 { "" } else { "s" },
            db_path.display()
        ),
        IndexState::Stale(indexed) => println!(
            "  {} {}",
            style.dim("index:"),
            style.yellow(&format!(
                "{indexed} rows for {total_items} items on disk — STALE; run `qshelf reindex`"
            ))
        ),
        IndexState::Unreadable(e) => println!(
            "  {} {}",
            style.dim("index:"),
            style.yellow(&format!("unreadable ({e}) — run `qshelf reindex --drop`"))
        ),
        IndexState::Absent => println!(
            "  {} none yet · the manifests are the record; `qshelf reindex` builds one",
            style.dim("index:")
        ),
    }

    // The warning channel names itself here, once — never per operation.
    println!("  {} {}", style.dim("warn:"), ctx.warner.describe());

    if total_items == 0 {
        println!("\n{}", style.green("nothing is set aside."));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn print_json(
    ctx: &Ctx,
    per_state: &[(State, usize, u64)],
    total_items: usize,
    total_bytes: u64,
    oldest: &Option<(String, i64)>,
    oldest_reason: &str,
    ledger_rows: usize,
    index_state: &IndexState,
) -> Result<()> {
    let mut states = String::new();
    for (i, (state, count, bytes)) in per_state.iter().enumerate() {
        if i > 0 {
            states.push(',');
        }
        states.push_str(&format!(
            "{}:{{\"items\":{count},\"bytes\":{bytes}}}",
            json_string(state.dir_name()),
            count = count,
            bytes = bytes,
        ));
    }
    let oldest_json = match oldest {
        Some((name, age)) => format!(
            "{{\"item\":{},\"age_seconds\":{age},\"reason\":{}}}",
            json_string(name),
            json_string(oldest_reason),
        ),
        None => "null".to_string(),
    };
    let index_error = match index_state {
        IndexState::Unreadable(e) => json_string(e),
        _ => "null".to_string(),
    };
    let index_rows = match index_state.rows() {
        Some(n) => n.to_string(),
        None => "null".to_string(),
    };
    println!(
        "{{\"version\":{},\"root\":{},\"states\":{{{states}}},\"total_items\":{total_items},\"total_bytes\":{total_bytes},\"oldest_inbox\":{oldest_json},\"ledger_rows\":{ledger_rows},\"index\":{{\"state\":{},\"rows\":{index_rows},\"error\":{index_error}}},\"warn\":{}}}",
        json_string(env!("CARGO_PKG_VERSION")),
        json_string(&ctx.vault.root().display().to_string()),
        json_string(index_state.as_str()),
        json_string(&ctx.warner.describe()),
    );
    Ok(())
}
