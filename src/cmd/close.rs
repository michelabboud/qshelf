//! `qshelf hold` and `qshelf close` — the two ways out that are not restoration.
//!
//! `hold` is free: it says "still uncertain", and the bytes stay recoverable.
//!
//! `close --outcome deleted` is the only verb in this tool that destroys
//! anything, and it is deliberately the most awkward one to type. It refuses
//! without `--approved`, and the attestation must name Michel because
//! `QUARANTINE.md` §5 requires his *specific* approval — a generic "approved"
//! records nothing anyone could audit later. The text is stored verbatim in the
//! manifest, which then outlives the payload in `closed/` as the audit trail.

use crate::cmd::{Ctx, detail};
use crate::error::{Error, Result};
use crate::index;
use crate::laws;
use crate::ledger;
use crate::manifest::{self, Manifest};
use crate::vault::State;

/// Minimum length of an approval attestation. Short enough not to be
/// bureaucratic, long enough that nobody types it by accident.
const MIN_APPROVAL_LEN: usize = 8;

pub fn hold(ctx: &Ctx, item_name: &str) -> Result<()> {
    let style = &ctx.style;
    let item = ctx.vault.find_item(item_name)?;
    if item.state == State::Held {
        return Err(
            Error::refused_str(laws::ITEM_STATE, &item.name).with_detail("it is already held")
        );
    }
    if item.state == State::Closed {
        return Err(Error::refused_str(laws::ITEM_STATE, &item.name)
            .with_detail("closed items are finished; they do not go back to held"));
    }

    let outcome = format!("held {}", manifest::today());
    Manifest::set_outcome(&item.manifest_path(), &outcome, None)
        .map_err(|e| ctx.vault.explain_if_vanished(&item, State::Held, e))?;
    let held = ctx.vault.move_to(&item, State::Held)?;
    let indexed = index::set_status(&ctx.vault, &item.name, "held")?;

    println!(
        "{}",
        style.bold("held — still quarantined, still recoverable")
    );
    detail(style, "item", &held.dir.display().to_string());
    detail(style, "manifest", &format!("outcome: {outcome}"));
    detail(
        style,
        "index",
        if indexed {
            "status held"
        } else {
            "no ledger row matched — the manifest is the record"
        },
    );
    ledger::record(&ctx.vault, &held.name, State::Held, &held.manifest_path());
    println!("{}", style.green(&format!("qshelf restore {}", held.name)));
    Ok(())
}

pub struct CloseArgs {
    pub item: String,
    /// `Some("deleted")` for the destructive close; `None` to close an item
    /// whose payload is already gone.
    pub outcome: Option<String>,
    pub approved: Option<String>,
}

pub fn close(ctx: &Ctx, args: CloseArgs) -> Result<()> {
    let style = &ctx.style;

    // ---- Phase 1: validation, read-only ----------------------------------
    let item = ctx.vault.find_item(&args.item)?;
    if item.state == State::Closed {
        return Err(
            Error::refused_str(laws::ITEM_STATE, &item.name).with_detail("it is already closed")
        );
    }
    // Refuse before reading anything else if the manifest is unreadable: an
    // item whose provenance cannot be read is never one we delete.
    let manifest = Manifest::load(&item.manifest_path())?;
    let payload_empty = item.payload_is_empty()?;

    let deleting =
        match args.outcome.as_deref() {
            None => false,
            Some("deleted") => true,
            Some(other) => {
                return Err(Error::refused_str(laws::ITEM_STATE, &item.name).with_detail(format!(
                "--outcome {other} is not a thing; the only destructive outcome is `deleted`"
            )));
            }
        };

    if !deleting {
        if !payload_empty {
            return Err(
                Error::refused_str(laws::CLOSE_NEEDS_EMPTY_PAYLOAD, &item.name).with_detail(
                    "restore it first, or pass --outcome deleted --approved <attestation>",
                ),
            );
        }
        return close_restored(ctx, &item);
    }

    let approval = args.approved.as_deref().map(str::trim).unwrap_or("");
    if approval.is_empty() {
        return Err(Error::refused_str(
            laws::DELETION_NEEDS_APPROVAL,
            &item.name,
        ));
    }
    if approval.len() < MIN_APPROVAL_LEN || !approval.to_lowercase().contains("michel") {
        return Err(Error::refused_str(laws::APPROVAL_NAMES_MICHEL, &item.name).with_detail(
            format!("the attestation must be at least {MIN_APPROVAL_LEN} characters and contain \"Michel\""),
        ));
    }
    if payload_empty {
        return Err(Error::refused_str(laws::ITEM_STATE, &item.name)
            .with_detail("its payload is already gone — close it without --outcome deleted"));
    }

    let payload = item.payload_dir();
    let bytes = crate::hash::disk_size(&payload);

    // What is about to be destroyed is checked against what the manifest says
    // it is. This does not gate the deletion — Michel approved *this item*, and
    // a payload that drifted is still the payload he approved removing — but
    // the answer is recorded, because "we deleted it and it no longer matched
    // its record" is exactly the sort of thing an audit trail exists to say.
    let verification = match crate::hash::describe_payload_dir(&payload) {
        Ok(actual) => {
            match crate::movefs::verify_entries(&manifest.entries, &actual, laws::PAYLOAD_INTEGRITY)
            {
                Ok(()) => "payload matched its manifest at deletion time".to_string(),
                Err(e) => format!("payload did NOT match its manifest at deletion time: {e}"),
            }
        }
        Err(e) => format!("payload could not be described at deletion time: {e}"),
    };

    println!("{}", style.bold("validation — read-only"));
    detail(style, "item", &item.name);
    detail(style, "payload", &crate::timefmt::fmt_size(bytes));
    detail(style, "verified", &verification);
    detail(style, "approved", approval);

    // ---- Phase 2: the record, THEN the deletion --------------------------
    // The outcome and the verbatim approval are written first. An approval is
    // a statement of authorisation and is true before the act; if the process
    // dies between the two steps, the worst case is a manifest describing a
    // deletion that has not happened yet, which `close` can finish. Deleting
    // first risks the opposite — bytes destroyed with no record of who
    // authorised it — and that record is the entire point of QUARANTINE.md §5.
    let outcome = format!("deleted with Michel's approval {}", manifest::today());
    Manifest::set_outcome(&item.manifest_path(), &outcome, Some(approval))
        .map_err(|e| ctx.vault.explain_if_vanished(&item, State::Closed, e))?;
    Manifest::append_note(&item.manifest_path(), &verification)
        .map_err(|e| ctx.vault.explain_if_vanished(&item, State::Closed, e))?;

    // The sole destructive operation of this phase: the payload directory and
    // nothing else. MANIFEST.md is untouched and survives in closed/ forever.
    std::fs::remove_dir_all(&payload)
        .map_err(|e| Error::io(format!("deleting the payload at {}", payload.display()), e))?;

    // ---- Phase 3: the state change ---------------------------------------
    let closed = ctx.vault.move_to(&item, State::Closed)?;
    let indexed = index::set_status(&ctx.vault, &item.name, "deleted")?;

    println!("{}", style.bold("deleted"));
    detail(style, "payload", "removed");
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
                " (no ledger row matched)"
            }
        ),
    );
    ledger::record(
        &ctx.vault,
        &closed.name,
        State::Closed,
        &closed.manifest_path(),
    );
    // The loudest event this tool has: something was destroyed, with approval.
    ctx.announce(crate::warn::WarnEvent {
        verb: "close --outcome deleted",
        item: item.name.clone(),
        original_path: manifest.original_path.clone(),
        size: manifest.size,
        sha256: manifest.sha256.clone(),
        reason: manifest.reason.clone(),
        by: ctx.identity.clone(),
        detail: Some(format!("PAYLOAD DELETED · approved: {approval}")),
    });

    println!(
        "{}",
        style.red(&format!(
            "{} is gone; its manifest remains at {}",
            item.name,
            closed.manifest_path().display()
        ))
    );
    Ok(())
}

/// Close an item whose payload was already put back (typically by the hand
/// procedure's `mv`, on a machine without the binary).
fn close_restored(ctx: &Ctx, item: &crate::vault::Item) -> Result<()> {
    let style = &ctx.style;
    let outcome = format!("restored {} (payload already absent)", manifest::today());
    Manifest::set_outcome(&item.manifest_path(), &outcome, None)
        .map_err(|e| ctx.vault.explain_if_vanished(item, State::Closed, e))?;
    let closed = ctx.vault.move_to(item, State::Closed)?;
    let indexed = index::set_status(&ctx.vault, &item.name, "restored")?;
    ledger::record(
        &ctx.vault,
        &closed.name,
        State::Closed,
        &closed.manifest_path(),
    );

    println!("{}", style.bold("closed"));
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
                " (no ledger row matched)"
            }
        ),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    /// The approval predicate is small enough to state as a test in its own
    /// right; the end-to-end refusals live in `tests/close.rs`.
    fn approval_is_acceptable(text: &str) -> bool {
        let text = text.trim();
        !text.is_empty()
            && text.len() >= super::MIN_APPROVAL_LEN
            && text.to_lowercase().contains("michel")
    }

    #[test]
    fn approvals_must_name_michel_and_say_something() {
        assert!(approval_is_acceptable(
            "Michel approved deletion on 2026-08-15"
        ));
        assert!(approval_is_acceptable("michel said yes"));
        assert!(!approval_is_acceptable(""));
        assert!(!approval_is_acceptable("   "));
        assert!(!approval_is_acceptable("approved"));
        assert!(!approval_is_acceptable("ok by the owner"));
        assert!(
            !approval_is_acceptable("michel"),
            "too short to be an attestation"
        );
    }
}
