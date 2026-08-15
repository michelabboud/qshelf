//! `qshelf restore` — put it back.
//!
//! Restoration never requires approval (`QUARANTINE.md` §1 law 5), so this verb
//! has exactly two ways to refuse: the payload does not match its manifest, or
//! something now occupies the destination. The second is the important one —
//! the whole point of this tool is that nothing it does destroys anything, and
//! silently overwriting a file that appeared while the original was in the vault
//! would be precisely that.

use std::path::PathBuf;

use crate::cmd::{Ctx, detail};
use crate::error::{Error, Result};
use crate::hash;
use crate::index;
use crate::laws;
use crate::ledger;
use crate::manifest::Manifest;
use crate::movefs::{self, MoveOptions};
use crate::vault::State;

pub struct Args {
    pub item: String,
    pub to: Option<PathBuf>,
}

pub fn run(ctx: &Ctx, args: Args) -> Result<()> {
    let style = &ctx.style;

    // ---- Phase 1: validation, read-only ----------------------------------
    let item = ctx.vault.find_item(&args.item)?;
    if item.state == State::Closed {
        return Err(Error::refused_str(laws::ITEM_STATE, &item.name)
            .with_detail("closed items have no payload left to restore"));
    }

    let manifest = Manifest::load(&item.manifest_path())?;
    let payload = item.payload_dir();
    let actual = hash::describe_payload_dir(&payload)?;
    if actual.is_empty() {
        return Err(Error::refused_str(laws::ITEM_STATE, &item.name)
            .with_detail("its payload directory is empty"));
    }

    // The payload must still be exactly what the manifest says it is.
    movefs::verify_entries(&manifest.entries, &actual, laws::PAYLOAD_INTEGRITY)?;

    let source = payload.join(&actual[0].rel);
    let destination = args
        .to
        .clone()
        .unwrap_or_else(|| PathBuf::from(&manifest.original_path));
    let destination = if destination.is_absolute() {
        destination
    } else {
        std::env::current_dir()
            .map_err(|e| Error::io("reading the current directory", e))?
            .join(destination)
    };

    // The same laws that governed taking it in govern handing it back:
    // restoring into /tmp, into the vault, or into a session store would be
    // qshelf undoing its own rules on the way out.
    crate::validate::refuse_forbidden_locations(&destination, &ctx.vault)?;

    if destination.exists() || std::fs::symlink_metadata(&destination).is_ok() {
        return Err(Error::refused(laws::NEVER_OVERWRITE, &destination));
    }
    if let Some(parent) = destination.parent()
        && !parent.exists()
    {
        return Err(
            Error::refused(laws::NEVER_OVERWRITE, &destination).with_detail(format!(
                "the directory {} no longer exists — recreate it, or use --to",
                parent.display()
            )),
        );
    }

    println!("{}", style.bold("validation — read-only"));
    detail(style, "item", &item.name);
    detail(
        style,
        "payload",
        &format!(
            "{} entr{} verified against the manifest",
            actual.len(),
            if actual.len() == 1 { "y" } else { "ies" }
        ),
    );
    detail(style, "to", &destination.display().to_string());

    // ---- Phase 2: the move back, alone -----------------------------------
    let move_kind = movefs::move_path(
        &source,
        &destination,
        &manifest.entries,
        MoveOptions::from_env(),
    )?;

    // ---- Phase 3: the record ---------------------------------------------
    // `closed/` holds manifests, not goods (QUARANTINE.md §5), so the payload
    // directory goes with the payload. `remove_dir` refuses a non-empty
    // directory, which is exactly the guarantee wanted here: if anything is
    // left behind, it stays behind and stays visible.
    if let Err(e) = std::fs::remove_dir(&payload)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        // Something is still in the payload directory. `closed/` is documented
        // as manifests-only and `restore` refuses closed items, so moving the
        // item on now would strand real goods somewhere nothing will look for
        // them. The item stays exactly where it is instead.
        return Err(Error::env(format!(
            "{} was restored to {}, but {} still holds something ({e}). \
             The item has been left in {} so nothing is stranded — inspect it, \
             then restore or close it explicitly.",
            item.name,
            destination.display(),
            payload.display(),
            item.state.dir_name()
        )));
    }

    let outcome = format!("restored {}", crate::manifest::today());
    Manifest::set_outcome(&item.manifest_path(), &outcome, None)
        .map_err(|e| ctx.vault.explain_if_vanished(&item, State::Closed, e))?;
    let closed = ctx.vault.move_to(&item, State::Closed)?;
    let indexed = index::set_status(&ctx.vault, &item.name, "restored")?;

    println!("{}", style.bold("restored"));
    detail(style, "move", move_kind.as_str());
    detail(style, "manifest", &format!("outcome: {outcome}"));
    detail(
        style,
        "item",
        &format!(
            "moved to {}{}",
            closed.dir.display(),
            if indexed {
                ""
            } else {
                " (no ledger row matched — the manifest is the record)"
            }
        ),
    );
    ledger::record(
        &ctx.vault,
        &closed.name,
        State::Closed,
        &closed.manifest_path(),
    );
    ctx.announce(crate::warn::WarnEvent {
        verb: "restore",
        item: item.name.clone(),
        original_path: manifest.original_path.clone(),
        size: manifest.size,
        sha256: manifest.sha256.clone(),
        reason: manifest.reason.clone(),
        by: ctx.identity.clone(),
        detail: Some(format!("restored to {}", destination.display())),
    });

    println!("{}", style.green(&destination.display().to_string()));
    Ok(())
}
