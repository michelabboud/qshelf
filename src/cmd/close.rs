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

    ctx.vault.check_destination(&item, State::Held)?;
    let outcome = format!("held {}", manifest::today());
    Manifest::set_outcome(&item.manifest_path(), &outcome, None)
        .map_err(|e| ctx.vault.explain_if_vanished(&item, State::Held, e))?;
    let held = ctx.vault.move_to(&item, State::Held)?;
    let indexed = crate::cmd::index_status_or_warn(&ctx.vault, &item.name, "held");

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
    println!(
        "{}",
        style.green(&format!(
            "qshelf restore {}",
            crate::vault::physical_key(&held.name)
        ))
    );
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
    close_checked(ctx, args, None)
}

pub(super) fn close_checked(
    ctx: &Ctx,
    args: CloseArgs,
    guard: Option<&super::retention::Candidate>,
) -> Result<()> {
    let style = &ctx.style;

    // ---- Phase 1: validation, read-only ----------------------------------
    let item = ctx.vault.find_item(&args.item)?;
    if item.state == State::Closed {
        return Err(
            Error::refused_str(laws::ITEM_STATE, &item.name).with_detail("it is already closed")
        );
    }
    ctx.vault.check_destination(&item, State::Closed)?;
    // Refuse before reading anything else if the manifest is unreadable: an
    // item whose provenance cannot be read is never one we delete.
    if let Some(candidate) = guard {
        candidate.check(ctx, &item)?;
    }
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
        return Err(
            Error::refused_str(laws::ITEM_STATE, &item.name).with_detail(
                "its payload is already gone. If a previous approved deletion was interrupted, \
             `qshelf close <item>` reconciles it — the approval in the manifest makes it \
             record `deleted`, not `restored`",
            ),
        );
    }

    let payload = item.payload_dir();
    let bytes = crate::hash::disk_size(&payload);

    // What is about to be destroyed MUST be what was approved.
    //
    // v0.2.0 turned a mismatch into warning text and deleted anyway, reasoning
    // that Michel had approved "this item". That was wrong: approval attaches
    // to the bytes the manifest describes, not to a directory name. A payload
    // that gained content after the approval — or was swapped between the
    // inspection and the command — contains bytes nobody approved destroying,
    // and destroying them is exactly the failure this tool exists to prevent.
    //
    // So integrity failure REFUSES. Exit 3, nothing deleted, and the operator
    // decides what the new bytes are before anything is irreversible.
    // The authorisation IS the verification: `authorize_payload_deletion`
    // compares the payload against the manifest and hands back a token only on
    // a match. `delete_payload` takes that token by value, so "destroy without
    // verifying" cannot be written using these functions at all.
    let deletion =
        crate::validate::authorize_payload_deletion(&payload, &manifest.entries, &item.name)?;
    let verification = deletion.verified().to_string();

    println!("{}", style.bold("validation — read-only"));
    detail(style, "item", &item.name);
    detail(style, "payload", &crate::timefmt::fmt_size(bytes));
    detail(style, "verified", &verification);
    detail(style, "approved", approval);

    // ---- Phase 2: the approval, THEN the deletion, THEN the outcome ------
    //
    // Three steps, in this order, because two different failures have to stay
    // truthful at once:
    //
    // 1. The APPROVAL is written first. It is a statement of authorisation and
    //    is true before the act; a crash between it and the deletion must not
    //    lose the record of who authorised what (round 2's Q2).
    // 2. The payload is destroyed.
    // 3. Only THEN is the outcome recorded as `deleted`. v0.2.1 wrote that in
    //    step 1, so a refusal — the pre-deletion re-check makes one reachable —
    //    left an intact inbox item whose manifest said it had been deleted with
    //    Michel's approval. A durable record must not claim a destruction that
    //    did not happen.
    //
    // The intermediate state names itself: `deletion approved <date>, pending`.
    // A crash there leaves an empty payload plus an approval, which is exactly
    // what `close_restored` reconciles as `deleted (reconciled …)`.
    let pending = format!(
        "deletion approved {}, pending — the payload was still present when this was written",
        manifest::today()
    );
    if let Some(candidate) = guard {
        candidate.check(ctx, &item)?;
    }
    Manifest::set_outcome(&item.manifest_path(), &pending, Some(approval))
        .map_err(|e| ctx.vault.explain_if_vanished(&item, State::Closed, e))?;
    Manifest::append_note(&item.manifest_path(), &verification)
        .map_err(|e| ctx.vault.explain_if_vanished(&item, State::Closed, e))?;

    // The sole destructive operation of this phase: the payload directory and
    // nothing else. MANIFEST.md is untouched and survives in closed/ forever.
    match guard {
        Some(c) => crate::movefs::delete_payload_before(deletion, Some(c.cutoff))?,
        None => crate::movefs::delete_payload(deletion)?,
    }

    let outcome = format!("deleted with Michel's approval {}", manifest::today());
    Manifest::set_outcome(&item.manifest_path(), &outcome, None).inspect_err(|_| {
        eprintln!(
            "{} THE PAYLOAD IS ALREADY DELETED — the failure below is about recording that, \
             not about doing it. The manifest still carries the approval, and `qshelf close {}` \
             reconciles the item.",
            style.yellow("warning:"),
            item.name
        );
    })?;

    // ---- Phase 3: the state change ---------------------------------------
    // H5: the payload is GONE from here; a failure is about recording that.
    let deleted_notice = |e: Error| -> Error {
        eprintln!(
            "{} THE PAYLOAD IS ALREADY DELETED — the failure below is about recording it. The \
             manifest carries the approval and the outcome; `qshelf close {}` finishes the move.",
            style.yellow("warning:"),
            item.name
        );
        e
    };
    let closed = ctx
        .vault
        .move_to(&item, State::Closed)
        .map_err(deleted_notice)?;
    let indexed = crate::cmd::index_status_or_warn(&ctx.vault, &item.name, "deleted");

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

/// Close an item whose payload is already gone.
///
/// Two very different situations produce an empty payload, and v0.2.0 recorded
/// both as "restored":
///
/// * the hand procedure's `mv` put the file back — genuinely restored;
/// * a crash after an approved deletion but before the item moved — the bytes
///   were **destroyed**, with approval.
///
/// Calling the second one "restored" writes a falsehood into the audit trail,
/// and the manifest itself contains the evidence: an approval block. So the
/// approval decides which outcome is recorded.
fn close_restored(ctx: &Ctx, item: &crate::vault::Item) -> Result<()> {
    let style = &ctx.style;
    let manifest = Manifest::load(&item.manifest_path())?;
    let was_approved_for_deletion =
        manifest.approved.is_some() || manifest.outcome.contains("deleted");

    let outcome = if was_approved_for_deletion {
        format!(
            "deleted (reconciled {}) — the payload was gone and this manifest carries an \
             approval, so the deletion had already happened when the run was interrupted",
            manifest::today()
        )
    } else {
        format!("restored {} (payload already absent)", manifest::today())
    };
    Manifest::set_outcome(&item.manifest_path(), &outcome, None)
        .map_err(|e| ctx.vault.explain_if_vanished(item, State::Closed, e))?;
    let closed = ctx.vault.move_to(item, State::Closed)?;
    let indexed = crate::cmd::index_status_or_warn(
        &ctx.vault,
        &item.name,
        if was_approved_for_deletion {
            "deleted"
        } else {
            "restored"
        },
    );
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
