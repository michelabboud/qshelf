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

    if drop_file && path.exists() {
        // Removing a derived artifact this tool created, by an explicit
        // literal path, as the sole destructive step — and one that costs
        // nothing, since the next lines rebuild it.
        std::fs::remove_file(&path)
            .map_err(|e| Error::io(format!("removing {}", path.display()), e))?;
        detail(style, "dropped", "the existing file was deleted first");
    }

    let db = Ledger::open(ctx.vault.root())?;
    let (written, unreadable) = ledger::rebuild(&ctx.vault, &db)?;

    detail(style, "rows", &format!("{written} rebuilt from manifests"));
    for problem in &unreadable {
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
