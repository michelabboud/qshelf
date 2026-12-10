//! `qshelf query` — ask the derived index questions.
//!
//! The ledger exists so this verb can: "what did we quarantine from that
//! system last month, and how did it end?" is a `WHERE` clause, not a
//! directory walk. Two honesty rules follow from ADR 0004. The index is
//! presented as the index — when it disagrees with the disk, the stale note
//! says so — and with no index at all the verb refuses and names the fix,
//! rather than silently walking manifests and pretending the question was
//! answered from the database. (`report` is the manifest-walking verb.)

use crate::cmd::{Ctx, check_date, detail, json_string};
use crate::error::{Error, Result};
use crate::ledger::{Ledger, SCHEMA_VERSION, SchemaState, SearchFilter};

pub struct Args {
    pub system: Option<String>,
    pub task: Option<String>,
    pub state: Option<String>,
    pub outcome: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub json: bool,
}

pub fn run(ctx: &Ctx, args: Args) -> Result<()> {
    let style = &ctx.style;
    if let Some(since) = &args.since {
        check_date(since, "--since")?;
    }
    if let Some(until) = &args.until {
        check_date(until, "--until")?;
    }
    if let (Some(since), Some(until)) = (&args.since, &args.until)
        && until.as_str() < since.as_str()
    {
        return Err(Error::env("--until is before --since"));
    }

    let db_path = ctx.vault.root().join(crate::ledger::FILE_NAME);
    // Probe, then open read-only (M1): a query never creates, migrates or
    // re-permissions the ledger. Each state that cannot answer names its
    // own fix — and a busy ledger is "retry", never a repair.
    match Ledger::schema_state(&db_path) {
        SchemaState::Missing => {
            return Err(Error::env(format!(
                "no derived index at {} — run `qshelf reindex` to build one from the manifests",
                db_path.display()
            )));
        }
        SchemaState::Busy(e) => {
            return Err(Error::env(format!(
                "the derived index is busy ({e}) — another qshelf process holds it; retry when it finishes"
            )));
        }
        SchemaState::Damaged(e) => {
            return Err(Error::env(format!(
                "{} is not readable as the derived index ({e}) — run `qshelf reindex`",
                db_path.display()
            )));
        }
        SchemaState::Unreadable(e) => {
            return Err(Error::env(format!(
                "{} cannot be read ({e}) — check its permissions and the disk; reindex will not replace it",
                db_path.display()
            )));
        }
        SchemaState::Version(v) if v != SCHEMA_VERSION => {
            return Err(Error::env(format!(
                "the derived index has schema version {v}, this qshelf speaks {SCHEMA_VERSION} — run `qshelf reindex`"
            )));
        }
        SchemaState::Version(_) => {}
    }
    let ledger = Ledger::open_readonly(ctx.vault.root())?;

    let filter = SearchFilter {
        system: args.system.clone(),
        task: args.task.clone(),
        state: args.state.clone(),
        outcome: args.outcome.clone(),
        since: args.since.clone(),
        until: args.until.clone(),
    };
    let rows = ledger.search(&filter)?;

    // Stale means the rows disagree with the manifests — names, states
    // or fingerprints — computed the same way `status` does it. A count
    // match alone would certify stale rows (state changed, row didn't),
    // and an error determining it is reported as stale, never as fresh:
    // unreadable manifests make this disagree forever; that is stated,
    // not hidden.
    let stale = !ledger.matches_disk(&ctx.vault).unwrap_or(false);

    if args.json {
        return print_json(&rows, stale);
    }

    println!(
        "{} — {} match{}",
        style.bold("query"),
        rows.len(),
        if rows.len() == 1 { "" } else { "es" }
    );
    if stale {
        println!(
            "  {}",
            style.yellow("the derived index disagrees with the disk — results may be incomplete; `qshelf reindex`")
        );
    }
    for row in &rows {
        println!("\n{}", style.cyan(&row.item));
        detail(
            style,
            "when",
            &format!(
                "{} · {} · {}/{}",
                row.quarantined_at, row.state, row.system, row.task
            ),
        );
        detail(style, "from", &row.original_path);
        let headline = if row.outcome.trim().is_empty() {
            row.reason.lines().next().unwrap_or("").trim().to_string()
        } else {
            row.outcome.clone()
        };
        detail(style, "status", &headline);
    }
    if rows.is_empty() {
        println!("  nothing matches those filters");
    }
    Ok(())
}

fn print_json(rows: &[crate::ledger::Row], stale: bool) -> Result<()> {
    let mut out = String::from("{\"items\":[");
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"item\":{},\"state\":{},\"original_path\":{},\"size\":{},\"sha256\":{},\"reason\":{},\"by\":{},\"quarantined_at\":{},\"mtime\":{},\"outcome\":{},\"task\":{},\"system\":{},\"entry_count\":{},\"manifest_path\":{}}}",
            json_string(&row.item),
            json_string(&row.state),
            json_string(&row.original_path),
            row.size,
            json_string(&row.sha256),
            json_string(&row.reason),
            json_string(&row.by_whom),
            json_string(&row.quarantined_at),
            json_string(&row.mtime),
            json_string(&row.outcome),
            json_string(&row.task),
            json_string(&row.system),
            row.entry_count,
            json_string(&row.manifest_path),
        ));
    }
    out.push_str(&format!(
        "],\"matched\":{},\"index_stale\":{}}}",
        rows.len(),
        stale,
    ));
    println!("{out}");
    Ok(())
}
