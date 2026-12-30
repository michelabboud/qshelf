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
use crate::laws;
use crate::ledger;
use crate::manifest::Manifest;
use crate::movefs::{self, MoveOptions};
use crate::vault::State;

pub struct Args {
    pub item: String,
    pub to: Option<PathBuf>,
    /// Verify and report, then stop before the move. Every refusal that
    /// applies to a real restore applies here too — the point is to learn
    /// "would this work, and where would it land" without committing.
    pub dry_run: bool,
}

pub fn run(ctx: &Ctx, args: Args) -> Result<()> {
    let style = &ctx.style;

    // ---- Phase 1: validation, read-only ----------------------------------
    let item = ctx.vault.find_item(&args.item)?;
    if item.state == State::Closed {
        return Err(Error::refused_str(laws::ITEM_STATE, &item.name)
            .with_detail("closed items have no payload left to restore"));
    }

    ctx.vault.check_destination(&item, State::Closed)?;
    let manifest = Manifest::load(&item.manifest_path())?;
    let payload = item.payload_dir();
    // R8: the guard comes BEFORE the walk. `describe_payload_dir` on a missing
    // directory returned a bare ENOENT, so the documented crash shape — the
    // move happened, the records did not — produced the one message this
    // codebase works hardest never to hand out.
    if !payload.exists() {
        return Err(
            Error::refused_str(laws::ITEM_STATE, &item.name).with_detail(format!(
                "its payload directory {} is gone. That is the documented shape of a run \
             interrupted after the move: the goods are elsewhere and the records are \
             incomplete. `qshelf close {}` reconciles the item; the manifest says where \
             the payload came from",
                payload.display(),
                item.name
            )),
        );
    }
    let actual = hash::describe_payload_dir(&payload)?;
    if actual.is_empty() {
        return Err(Error::refused_str(laws::ITEM_STATE, &item.name)
            .with_detail("its payload directory is empty"));
    }

    // The payload must still be exactly what the manifest says it is.
    movefs::verify_entries(&manifest.entries, &actual, laws::PAYLOAD_INTEGRITY)?;
    // F3: a mode changed while shelved is metadata drift, not corruption —
    // named here, and the recorded mode put back once the payload lands.
    let drift = movefs::mode_drift(&manifest.entries, &actual);

    let source = payload.join(&actual[0].rel);
    let destination = args
        .to
        .clone()
        .unwrap_or_else(|| PathBuf::from(&manifest.original_path));
    // Resolve exactly the way `put` resolves its target — `..` settled, a
    // symlinked parent followed to where it really points — BEFORE any law
    // looks at the path. Without this the laws are textual prefix checks that
    // `work/../vault/x` walks straight through, which is how v0.2.0 could be
    // made to land a payload inside the vault itself.
    let destination = crate::validate::resolve_destination(&destination)?;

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

    // Dry run stops here, after every validation and refusal above has had
    // its say: the payload is verified, the destination is proven free, and
    // nothing has moved, been recorded, or been announced.
    if args.dry_run {
        detail(
            style,
            "dry-run",
            "verified only — nothing was moved; remove --dry-run to restore",
        );
        return Ok(());
    }

    // ---- Phase 2: the move back, alone -----------------------------------
    // The authorisation re-derives the payload's shape and compares it with
    // the manifest INSIDE its constructor, and pins the payload open while it
    // does — so this call site cannot obtain permission to move without the
    // verification having happened.
    for line in &drift {
        eprintln!(
            "{} mode changed while shelved — {line}; the recorded mode is put back on restore",
            style.yellow("warning:")
        );
    }
    let auth = crate::validate::authorize_restore(&source, &manifest.entries)?;
    let move_kind = movefs::move_path(auth, &destination, MoveOptions::from_env())?;

    // The landed payload gets its recorded metadata back: the mode for
    // every entry (F3), and the platform's security record where one was
    // captured (hook 2). The move has happened, so a failure here is a
    // loud warning, not an error that would read as "nothing moved".
    for failure in movefs::apply_recorded_modes(&destination, &manifest.entries) {
        eprintln!(
            "{} the restored payload is in place, but its recorded mode could not be re-applied: {failure}",
            style.yellow("warning:")
        );
    }
    for meta in &manifest.entry_meta {
        let Some(record) = &meta.security else {
            continue;
        };
        let path = match meta.rel.split_once('/') {
            Some((_, rest)) => destination.join(rest),
            None => destination.clone(),
        };
        if let Err(e) = crate::platform::restore_security(&path, record) {
            eprintln!(
                "{} the restored payload is in place, but the security record of {} could not be re-applied: {e}",
                style.yellow("warning:"),
                path.display()
            );
        }
    }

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

    // B3: record WHERE it went. A `--to` restore used to write only
    // "restored <date>", while the `restore:` line still named the original —
    // now empty — path. The one place the real destination appeared was an
    // ephemeral stderr line, so a legitimate alternative restore was
    // unauditable and a misdirected one untraceable.
    let landed = destination.display().to_string();
    let restored_home = destination.as_os_str() == manifest.original_path.as_str();
    let outcome = if restored_home {
        format!("restored {}", crate::manifest::today())
    } else {
        format!("restored {} to {}", crate::manifest::today(), landed)
    };
    // H5: every failure from here names that the payload has ALREADY moved.
    let moved_notice = |e: Error| -> Error {
        eprintln!(
            "{} THE PAYLOAD HAS ALREADY BEEN RESTORED — it is now at {}. The failure below is \
             about recording that, not about doing it.",
            style.yellow("warning:"),
            landed
        );
        e
    };

    Manifest::set_outcome(&item.manifest_path(), &outcome, None)
        .map_err(|e| ctx.vault.explain_if_vanished(&item, State::Closed, e))
        .map_err(moved_notice)?;
    let closed = ctx.vault.move_to(&item, State::Closed).inspect_err(|_| {
        eprintln!(
            "{} THE MOVE ALREADY HAPPENED — the payload is now at {}. The failure below is \
             about closing the item, not about restoring it.",
            style.yellow("warning:"),
            landed
        );
    })?;
    let status_word = if restored_home {
        "restored".to_string()
    } else {
        format!("restored to {}", crate::manifest::encode_field(&landed))
    };
    let indexed = crate::cmd::index_status_or_warn(&ctx.vault, &item.name, &status_word);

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
