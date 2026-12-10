//! `qshelf reindex` — rebuild the derived ledger from the manifests.
//!
//! This verb is the proof that `ledger.db` is a build artifact rather than a
//! record. Everything it writes comes from a `MANIFEST.md` on disk, so if this
//! verb can reconstruct the database completely, nothing can be living only in
//! SQL. Delete the file, run this, and the queries answer identically.
//!
//! It is also the repair path: a ledger from a future qshelf, a corrupted file,
//! or one that drifted because a lane crashed between the move and the index
//! write all have the same fix, and none of them put a byte at risk.

use crate::cmd::{Ctx, detail};
use crate::error::{Error, Result};
use crate::ledger::{self, Ledger};

pub fn run(ctx: &Ctx, drop_file: bool) -> Result<()> {
    let style = &ctx.style;
    let path = ctx.vault.root().join(ledger::FILE_NAME);

    println!("{}", style.bold("reindex — rebuilding the derived ledger"));
    detail(style, "source", "the manifests on disk (the truth)");
    detail(style, "target", &path.display().to_string());

    // F9: whatever else happens, a ledger another process holds is never
    // deleted — `--drop` included — and one that cannot be read for a
    // reason other than its content (permission, I/O, a full disk) is
    // reported, not replaced.
    match ledger::Ledger::schema_state(&path) {
        ledger::SchemaState::Busy(msg) => {
            // Unlinking it here would strand that writer on an unlinked
            // inode while a second database appears at the path.
            return Err(Error::env(format!(
                "the ledger is busy ({msg}) — another qshelf process holds it; nothing was deleted, retry when it finishes"
            )));
        }
        ledger::SchemaState::Unreadable(msg) => {
            return Err(Error::env(format!(
                "the ledger at {} cannot be read ({msg}) — that is not damage to the file, so \
                 nothing was deleted; fix the cause (permissions, disk space, I/O) and run \
                 `qshelf reindex` again",
                path.display()
            )));
        }
        _ => {}
    }

    if drop_file && path.exists() {
        // Removing a derived artifact this tool created, by an explicit
        // literal path, as the sole destructive step — and one that costs
        // nothing, since the next lines rebuild it.
        remove_ledger(&path)?;
        detail(style, "dropped", "the existing file was deleted first");
    } else if let ledger::SchemaState::Damaged(why) = ledger::Ledger::schema_state(&path) {
        // Present but not readable as SQLite at all (truncated/corrupt):
        // this verb's header promises repair without --drop, and the
        // ledger is derived, so replace it here rather than failing at
        // Ledger::open below with instructions to run this same verb.
        remove_ledger(&path)?;
        detail(
            style,
            "damaged",
            &format!("the existing file was not a readable ledger ({why}) — deleted and rebuilt"),
        );
    } else if let Some(version) = ledger::Ledger::schema_version_of(&path)
        && version != ledger::SCHEMA_VERSION
    {
        // The ledger is derived (ADR 0004): a schema upgrade drops and
        // rebuilds it rather than sending the operator to do by hand what
        // this verb exists to do.
        remove_ledger(&path)?;
        detail(
            style,
            "schema",
            &format!(
                "v{version} upgraded to v{}: rebuilt from scratch",
                ledger::SCHEMA_VERSION
            ),
        );
    }

    let db = Ledger::open(ctx.vault.root())?;
    let stats = ledger::rebuild(&ctx.vault, &db)?;
    let (written, unreadable) = (stats.written, &stats.unreadable);

    detail(
        style,
        "rows",
        &format!(
            "{written} indexed ({} unchanged, {} refreshed)",
            stats.kept, stats.refreshed
        ),
    );
    if stats.removed > 0 {
        detail(
            style,
            "removed",
            &format!("{} row(s) for items no longer on disk", stats.removed),
        );
    }
    for problem in unreadable {
        println!("  {} {problem}", style.red("unreadable"));
    }
    if !unreadable.is_empty() {
        println!(
            "  {}",
            style.yellow(
                "those items are still in the vault and still restorable by hand — an unreadable \
                 manifest is a real problem, but not one the index can fix"
            )
        );
    }

    println!(
        "{}",
        style.green(&format!(
            "{written} item{} indexed · {}",
            if written == 1 { "" } else { "s" },
            path.display()
        ))
    );
    Ok(())
}

/// Remove the derived ledger and its SQLite sidecars (rollback journal,
/// WAL, shared-memory index). F9: v0.5.0 removed only the database, and a
/// leftover `-journal` beside the rebuilt file is a hot journal SQLite
/// would try to replay into it. Each is an explicit literal path this tool
/// created; an absent sidecar is not an error.
fn remove_ledger(path: &std::path::Path) -> Result<()> {
    std::fs::remove_file(path).map_err(|e| Error::io(format!("removing {}", path.display()), e))?;
    for sidecar in ledger::sidecar_paths(path) {
        match std::fs::remove_file(&sidecar) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::io(format!("removing {}", sidecar.display()), e)),
        }
    }
    Ok(())
}
