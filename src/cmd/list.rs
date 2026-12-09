//! `qshelf list` — what is currently set aside.
//!
//! Reads manifests rather than the ledger, because the manifests are the truth.
//! A manifest that cannot be parsed is *shown*, not skipped: an item nobody can
//! explain must still be visible, or it becomes the thing everybody forgets.

use crate::cmd::{Ctx, json_string};
use crate::error::Result;
use crate::hash;
use crate::manifest::Manifest;
use crate::timefmt;
use crate::vault::State;

/// One item, collected once and rendered either way. JSON readers get the
/// same facts the human page shows — counts and bytes as numbers, ages in
/// seconds — never a scrape of the aligned columns.
struct Row {
    name: String,
    age_seconds: Option<i64>,
    payload_bytes: u64,
    from: Option<String>,
    reason: Option<String>,
    outcome: Option<String>,
    manifest_error: Option<String>,
}

pub fn run(ctx: &Ctx, state: State, json: bool) -> Result<()> {
    let style = &ctx.style;
    // The filesystem is always the source. The derived index may answer faster,
    // but it is only ever consulted to CONFIRM what the walk already found —
    // never to decide what exists (ADR 0004).
    let items = ctx.vault.items_in(state)?;
    let indexed = index_rows_for(ctx, state);
    let stale = matches!(indexed, Some(n) if n != items.len());

    let now = timefmt::now_unix();
    let rows: Vec<Row> = items
        .iter()
        .map(|item| {
            let age_seconds = std::fs::metadata(&item.dir)
                .and_then(|m| m.modified())
                .map(|t| now - timefmt::to_unix(t))
                .ok();
            let payload_bytes = hash::disk_size(&item.payload_dir());
            match Manifest::load(&item.manifest_path()) {
                Ok(manifest) => Row {
                    name: item.name.clone(),
                    age_seconds,
                    payload_bytes,
                    from: Some(manifest.original_path),
                    reason: Some(first_line(&manifest.reason).to_string()),
                    outcome: (!manifest.outcome.trim().is_empty())
                        .then(|| manifest.outcome.clone()),
                    manifest_error: None,
                },
                Err(e) => Row {
                    name: item.name.clone(),
                    age_seconds,
                    payload_bytes,
                    from: None,
                    reason: None,
                    outcome: None,
                    manifest_error: Some(e.to_string()),
                },
            }
        })
        .collect();

    if json {
        return print_json(state, &rows, indexed, stale);
    }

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

    for row in &rows {
        let age = row
            .age_seconds
            .map(timefmt::fmt_age)
            .unwrap_or_else(|| "?".to_string());
        let size = timefmt::fmt_size(row.payload_bytes);
        println!("\n{}", style.cyan(&row.name));
        match &row.manifest_error {
            None => {
                println!("  from   {}", row.from.as_deref().unwrap_or_default());
                println!("  age    {age}  ·  payload {size}");
                println!("  reason {}", row.reason.as_deref().unwrap_or_default());
                if let Some(outcome) = &row.outcome {
                    println!("  outcome {outcome}");
                }
            }
            Some(e) => {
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

/// One compact JSON object on one line. Compact rather than pretty: this is
/// for agents and scripts, which parse either, and a single line cannot be
/// mistaken for the human page by anything downstream.
fn print_json(state: State, rows: &[Row], indexed: Option<usize>, stale: bool) -> Result<()> {
    let opt_str = |v: &Option<String>| match v {
        Some(s) => json_string(s),
        None => "null".to_string(),
    };
    let opt_num = |v: Option<i64>| match v {
        Some(n) => n.to_string(),
        None => "null".to_string(),
    };
    let mut out = format!("{{\"state\":{},\"items\":[", json_string(state.dir_name()));
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"item\":{},\"from\":{},\"age_seconds\":{},\"payload_bytes\":{},\"reason\":{},\"outcome\":{},\"manifest\":{},\"error\":{}}}",
            json_string(&row.name),
            opt_str(&row.from),
            opt_num(row.age_seconds),
            row.payload_bytes,
            opt_str(&row.reason),
            opt_str(&row.outcome),
            json_string(if row.manifest_error.is_none() {
                "ok"
            } else {
                "unreadable"
            }),
            opt_str(&row.manifest_error),
        ));
    }
    out.push_str(&format!(
        "],\"index_rows\":{},\"index_stale\":{}}}",
        opt_num(indexed.map(|n| n as i64)),
        stale,
    ));
    println!("{out}");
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
