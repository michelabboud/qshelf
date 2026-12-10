//! `qshelf list` — what is currently set aside.
//!
//! Reads manifests rather than the ledger, because the manifests are the truth.
//! A manifest that cannot be parsed is *shown*, not skipped: an item nobody can
//! explain must still be visible, or it becomes the thing everybody forgets.

use crate::cmd::{Ctx, json_string, size};
use crate::error::Result;
use crate::manifest::Manifest;
use crate::timefmt;
use crate::vault::State;

/// One item, collected once and rendered either way. JSON readers get the
/// same facts the human page shows — counts and bytes as numbers, ages in
/// seconds — never a scrape of the aligned columns.
struct Row {
    name: String,
    kind: Kind,
    age_seconds: Option<i64>,
    payload_bytes: u64,
    /// Entries under the payload that could not be read (not in the size).
    unreadable_entries: u64,
    from: Option<String>,
    reason: Option<String>,
    outcome: Option<String>,
    manifest_error: Option<String>,
    /// For an item whose manifest is unreadable: what is actually in its
    /// payload directory, checked rather than assumed (M9).
    payload_state: Option<PayloadState>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A quarantine item directory with a manifest.
    Item,
    /// A `qshelf db` copy: one file in db/, its provenance in INDEX.md.
    DbCopy,
}

/// What an item's payload directory holds, as observed.
#[derive(Clone)]
pub(crate) enum PayloadState {
    Present,
    Empty,
    Unknown(String),
}

impl PayloadState {
    pub(crate) fn of(item: &crate::vault::Item) -> PayloadState {
        match item.payload_is_empty() {
            Ok(false) => PayloadState::Present,
            Ok(true) => PayloadState::Empty,
            Err(e) => PayloadState::Unknown(e.to_string()),
        }
    }

    /// The clause the human pages print after "its manifest is unreadable".
    pub(crate) fn describe(&self) -> String {
        match self {
            PayloadState::Present => {
                "the payload is still here and still restorable by hand".to_string()
            }
            PayloadState::Empty => {
                "its payload directory is empty or absent — nothing remains to restore".to_string()
            }
            PayloadState::Unknown(e) => format!("its payload could not be checked ({e})"),
        }
    }

    fn as_str(&self) -> &'static str {
        match self {
            PayloadState::Present => "present",
            PayloadState::Empty => "empty",
            PayloadState::Unknown(_) => "unknown",
        }
    }
}

pub fn run(ctx: &Ctx, state: State, json: bool) -> Result<()> {
    let style = &ctx.style;
    // The filesystem is always the source. The derived index may answer faster,
    // but it is only ever consulted to CONFIRM what the walk already found —
    // never to decide what exists (ADR 0004).
    let items = ctx.vault.items_in(state)?;
    let indexed = index_rows_for(ctx, state);
    // The ledger indexes item directories only; db copies are not ledger
    // rows, so they never enter the stale comparison.
    let stale = matches!(indexed, Some(n) if n != items.len());

    let now = timefmt::now_unix();
    let mut walker = size::Walker::new();
    let mut rows: Vec<Row> = items
        .iter()
        .map(|item| {
            let age_seconds = std::fs::metadata(&item.dir)
                .and_then(|m| m.modified())
                .map(|t| now - timefmt::to_unix(t))
                .ok();
            let usage = walker.measure(&item.payload_dir());
            match Manifest::load(&item.manifest_path()) {
                Ok(manifest) => Row {
                    name: item.name.clone(),
                    kind: Kind::Item,
                    age_seconds,
                    payload_bytes: usage.bytes,
                    unreadable_entries: usage.unreadable,
                    from: Some(manifest.original_path),
                    reason: Some(first_line(&manifest.reason).to_string()),
                    outcome: (!manifest.outcome.trim().is_empty())
                        .then(|| manifest.outcome.clone()),
                    manifest_error: None,
                    payload_state: None,
                },
                Err(e) => Row {
                    name: item.name.clone(),
                    kind: Kind::Item,
                    age_seconds,
                    payload_bytes: usage.bytes,
                    unreadable_entries: usage.unreadable,
                    from: None,
                    reason: None,
                    outcome: None,
                    manifest_error: Some(e.to_string()),
                    payload_state: Some(PayloadState::of(item)),
                },
            }
        })
        .collect();

    // `qshelf db` publishes plain files, which `items_in` never returns
    // (I1): list them here, with the provenance their INDEX row carries.
    if state == State::Db {
        let listing = crate::cmd::db::list_copies(&ctx.vault)?;
        // INDEX.md is the secondary record: unreadable, it costs the copies
        // their provenance, not their visibility.
        let index_rows = crate::index::rows(&ctx.vault).unwrap_or_else(|e| {
            eprintln!("warning: {e} — db copies are shown without their source and reason");
            Vec::new()
        });
        for copy in listing.copies {
            let provenance = crate::cmd::db::provenance_of(&index_rows, &copy.name);
            let usage = walker.measure(&copy.path);
            rows.push(Row {
                kind: Kind::DbCopy,
                age_seconds: copy.modified_unix.map(|t| now - t),
                payload_bytes: usage.bytes,
                unreadable_entries: usage.unreadable,
                from: provenance.as_ref().map(|p| p.source.clone()),
                reason: provenance.as_ref().map(|p| p.reason.clone()),
                outcome: None,
                manifest_error: None,
                payload_state: None,
                name: copy.name,
            });
        }
        rows.sort_by(|a, b| a.name.cmp(&b.name));
    }

    if json {
        return print_json(state, &rows, indexed, stale);
    }

    if rows.is_empty() {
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
        rows.len(),
        if rows.len() == 1 { "" } else { "s" },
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
        let size = format!(
            "{}{}",
            timefmt::fmt_size(row.payload_bytes),
            size::unreadable_note(&size::Usage {
                bytes: row.payload_bytes,
                unreadable: row.unreadable_entries,
            })
        );
        println!("\n{}", style.cyan(&row.name));
        if row.kind == Kind::DbCopy {
            match (&row.from, &row.reason) {
                (Some(from), Some(reason)) => {
                    println!("  from   {from}");
                    println!("  age    {age}  ·  db copy {size}");
                    println!("  reason {reason}");
                }
                _ => {
                    println!("  age    {age}  ·  db copy {size}");
                    println!(
                        "  {} no INDEX.md row names this copy — its source and reason are unknown",
                        style.yellow("!")
                    );
                }
            }
            continue;
        }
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
                let payload = row
                    .payload_state
                    .as_ref()
                    .map(PayloadState::describe)
                    .unwrap_or_default();
                println!(
                    "  {} its manifest is unreadable ({e}) — {payload}",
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
            "{{\"item\":{},\"kind\":{},\"from\":{},\"age_seconds\":{},\"payload_bytes\":{},\"unreadable_entries\":{},\"payload\":{},\"reason\":{},\"outcome\":{},\"manifest\":{},\"error\":{}}}",
            json_string(&row.name),
            json_string(match row.kind {
                Kind::Item => "item",
                Kind::DbCopy => "db-copy",
            }),
            opt_str(&row.from),
            opt_num(row.age_seconds),
            row.payload_bytes,
            row.unreadable_entries,
            opt_str(&row.payload_state.as_ref().map(|p| p.as_str().to_string())),
            opt_str(&row.reason),
            opt_str(&row.outcome),
            json_string(match (row.kind, &row.manifest_error) {
                (Kind::DbCopy, _) => "none",
                (Kind::Item, None) => "ok",
                (Kind::Item, Some(_)) => "unreadable",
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
    use crate::ledger::{Ledger, SCHEMA_VERSION, SchemaState};
    // Probe, then open read-only (M1): `list` never creates, migrates or
    // re-permissions the ledger. Anything but a current-schema ledger is
    // "no usable index", which the page states plainly.
    let path = ctx.vault.root().join(crate::ledger::FILE_NAME);
    if !matches!(Ledger::schema_state(&path), SchemaState::Version(v) if v == SCHEMA_VERSION) {
        return None;
    }
    let ledger = Ledger::open_readonly(ctx.vault.root()).ok()?;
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
