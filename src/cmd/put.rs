//! `qshelf put` — take one thing out of harm's way.
//!
//! The three phases are visible in the output on purpose: an operator (or the
//! agent reading this tool's stdout) should be able to see that validation
//! happened and what it found *before* the line that says something moved.

use std::path::{Path, PathBuf};

use crate::cmd::{Ctx, detail};
use crate::error::Result;
use crate::hash::EntryKind;
use crate::index;
use crate::ledger;
use crate::manifest::{self, Manifest};
use crate::movefs::{self, MoveOptions};
use crate::timefmt;
use crate::validate::{self, Validation};
use crate::vault::{self, State};

/// The `move:` value a manifest carries between being written and the move
/// completing. Visible in the vault only if the move failed, which is exactly
/// when someone needs to know it never ran.
const PENDING_MOVE: &str = "pending — this manifest was written before the move ran";

pub struct Args {
    pub path: PathBuf,
    pub reason: String,
    pub task: Option<String>,
    pub system: Option<String>,
    pub allow_dir: bool,
}

pub fn run(ctx: &Ctx, args: Args) -> Result<()> {
    let style = &ctx.style;

    // ---- Phase 1: validation, alone, read-only ---------------------------
    let validation = validate::validate_put(&args.path, args.allow_dir, &ctx.vault)?;
    println!(
        "{}",
        style.bold("validation — read-only, evaluated before anything moves")
    );
    report(ctx, &validation);

    // ---- Phase 2: the move, as the sole mutating operation ---------------
    let now = timefmt::now_unix();
    let date = timefmt::fmt_date_utc(now);
    let system = vault::slugify(
        &args
            .system
            .clone()
            .unwrap_or_else(|| default_system(&validation.target)),
        "unknown",
    );
    let task = vault::slugify(&args.task.clone().unwrap_or_default(), "adhoc");

    // Allocation scans all four state directories and then claims a name. Under
    // the ledger lock, because a concurrent `hold` renaming an item from inbox/
    // to held/ mid-scan would be seen in neither, and the name would be handed
    // out twice.
    let item = index::with_lock(&ctx.vault, || {
        ctx.vault.allocate_item_dir(&date, &system, &task)
    })?;
    let name = validation.file_name();
    let destination = item.payload_dir().join(&name);

    // The manifest is written BEFORE the move, not after.
    //
    // A payload with no manifest is anonymous: the one thing that makes it
    // restorable — where it came from — exists nowhere but the operator's
    // shell history. And the likeliest failure for a quarantine vault is a
    // full disk, where `rename(2)` succeeds (renames need no space) and the
    // manifest write then fails, producing exactly that. Every field except
    // the move kind is known before the move, so writing first costs nothing
    // and the manifest is updated with the outcome immediately after.
    //
    // The reverse failure is harmless by comparison: a manifest describing a
    // move that did not happen is removed below, and even if that removal
    // fails it is a visible, empty, explicable item.
    let restore = manifest::restore_command(&destination, &validation.target);
    let entry_meta = capture_entry_meta(ctx, &validation.target, &validation.entries);
    let mut manifest = Manifest {
        when: timefmt::fmt_datetime_utc(now),
        by: ctx.identity.clone(),
        original_path: validation.target.display().to_string(),
        sha256: validation.manifest_hash(),
        size: validation.size,
        mtime: timefmt::fmt_datetime_utc(validation.mtime_unix),
        reason: args.reason.clone(),
        restore: restore.clone(),
        notified: "MANIFEST.md · the task close-out report (QUARANTINE.md §4)".into(),
        outcome: String::new(),
        tool: format!("qshelf {}", env!("CARGO_PKG_VERSION")),
        item: item.name.clone(),
        task,
        system,
        git_check_ignore: validation.git.summary(),
        move_kind: PENDING_MOVE.to_string(),
        notes: validation.notes.clone(),
        approved: None,
        entries: validation.entries.clone(),
        entry_meta,
    };
    manifest.write_to(&item.manifest_path())?;

    // ---- Phase 2: the move, as the sole mutating operation ---------------
    let move_kind = match movefs::move_path(
        validation.authorize_move(),
        &destination,
        MoveOptions::into_vault(),
    ) {
        Ok(kind) => kind,
        Err(e) => {
            // R3, the release gate. Two rules, in this order:
            //
            // 1. A `Published` error means the copy is IN THE VAULT, verified,
            //    and only the source removal failed. Nothing may be cleaned up
            //    at all — the manifest is the only thing that makes those
            //    bytes restorable, and v0.2.1 deleted it first while reasoning
            //    "nothing moved, so the record of a move must not survive",
            //    which is false for exactly this error.
            // 2. Otherwise the payload directory goes FIRST, with the
            //    NON-recursive `remove_dir`, which fails if anything is in it.
            //    The manifest is unlinked only once that has succeeded — that
            //    is, only once we know there is no payload left for it to
            //    describe. Provenance dies last, or not at all.
            if matches!(e, crate::error::Error::Published { .. }) {
                eprintln!(
                    "{} the item {} and its MANIFEST.md have been KEPT — they describe the \
                     published copy and are what makes it restorable; `qshelf list` shows it",
                    style.yellow("note:"),
                    item.name
                );
                return Err(e);
            }
            if std::fs::remove_dir(item.payload_dir()).is_ok() {
                let _ = std::fs::remove_file(item.manifest_path());
                let _ = std::fs::remove_dir(&item.dir);
            } else {
                eprintln!(
                    "{} {} still holds something, so its manifest was KEPT — the item remains \
                     in the vault with its provenance intact; inspect it with `qshelf list`",
                    style.yellow("warning:"),
                    item.payload_dir().display()
                );
            }
            return Err(e);
        }
    };

    println!("{}", style.bold("quarantine — the move, alone"));
    detail(style, "item", &item.name);
    detail(style, "move", move_kind.as_str());

    // ---- Phase 3: the record is completed --------------------------------
    //
    // From here on the payload HAS MOVED. Any failure below is a
    // record-keeping failure, not a quarantine failure, and it must not read
    // like one: an agent whose contract keys on the exit code would otherwise
    // conclude the file is still where it was. Every error from here is
    // prefixed with what actually happened.
    let moved_notice = |e: crate::error::Error| -> crate::error::Error {
        eprintln!(
            "{} THE MOVE ALREADY HAPPENED — {} is now at {}. The failure below is about \
             RECORDING it, not about moving it.",
            style.yellow("warning:"),
            validation.target.display(),
            destination.display()
        );
        e
    };

    manifest.move_kind = move_kind.as_str().to_string();
    manifest
        .write_to(&item.manifest_path())
        .map_err(moved_notice)?;

    // The item is shelved and its manifest written; an INDEX failure
    // from here must warn, not fail the quarantine that already happened.
    if let Err(e) = index::append(
        &ctx.vault,
        &index::Entry {
            date,
            item: item.name.clone(),
            // Encoded so a path containing a newline cannot split one ledger
            // row into two.
            original_path: manifest::encode_field(&validation.target.display().to_string()),
            // Encoded for the same reason the manifest fields are: an
            // identity carrying a newline would otherwise split one ledger row
            // into two.
            by: manifest::encode_field(&ctx.identity),
            status: State::Inbox.index_status().to_string(),
        },
    ) {
        eprintln!(
            "warning: INDEX.md was not updated for {}: {e} — the item is quarantined and its manifest is written; INDEX.md is a secondary record and the manifests remain the truth",
            item.name
        );
    }

    println!("{}", style.bold("record"));
    detail(
        style,
        "manifest",
        &item.manifest_path().display().to_string(),
    );
    detail(style, "index", "appended · status inbox");
    detail(style, "fallback", &restore);

    // The derived index, then the announcement. Both are after the work and
    // neither can undo it: a failure in either is reported and swallowed.
    ledger::record(&ctx.vault, &item.name, State::Inbox, &item.manifest_path());
    ctx.announce(crate::warn::WarnEvent {
        verb: "put",
        item: item.name.clone(),
        original_path: validation.target.display().to_string(),
        size: validation.size,
        sha256: validation
            .sha256
            .clone()
            .unwrap_or_else(|| validation.manifest_hash()),
        reason: args.reason.clone(),
        by: ctx.identity.clone(),
        detail: Some(format!("state inbox · {}", move_kind.as_str())),
    });

    // Final stdout line: the restore command, so the last thing anyone reads
    // is how to undo this.
    println!("{}", style.green(&format!("qshelf restore {}", item.name)));
    Ok(())
}

fn report(ctx: &Ctx, validation: &Validation) {
    let style = &ctx.style;
    detail(style, "target", &validation.target.display().to_string());
    let kind = match validation.kind {
        EntryKind::Dir => format!(
            "directory · {} entries · {}",
            validation.entries.len(),
            timefmt::fmt_size(validation.size)
        ),
        _ => format!("file · {}", timefmt::fmt_size(validation.size)),
    };
    detail(style, "kind", &kind);
    detail(
        style,
        "mtime",
        &timefmt::fmt_datetime_utc(validation.mtime_unix),
    );
    // Name, size and hash only — never a byte of content (Rule 29).
    detail(style, "sha256", &validation.manifest_hash());
    detail(style, "git", &validation.git.summary());
    for text in &validation.notes {
        crate::cmd::note(style, "note", text);
    }
}

/// Name the item after the repository it came from, else its containing
/// directory — the `<system-or-repo>` slot of the item-directory format.
fn default_system(target: &Path) -> String {
    let parent = target.parent().unwrap_or(target);
    if let Some(repo) = vault::repo_root(parent)
        && let Some(name) = repo.file_name()
    {
        return name.to_string_lossy().into_owned();
    }
    parent
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "root".to_string())
}

/// Record, per entry, what a move may not carry by itself: the platform's
/// security record (hook 2) and the presence of xattrs, an ACL, extra hard
/// links or sparseness (U11). Read-only. A failure to read either is a
/// warning, never a refusal: the bytes are the payload, and the manifest
/// says when this record is missing.
fn capture_entry_meta(
    ctx: &Ctx,
    target: &Path,
    entries: &[crate::hash::PayloadEntry],
) -> Vec<manifest::EntryMeta> {
    let mut out = Vec::new();
    for entry in entries {
        let path = match entry.rel.split_once('/') {
            Some((_, rest)) => target.join(rest),
            None => target.to_path_buf(),
        };
        let security = crate::platform::capture_security(&path).unwrap_or_else(|e| {
            eprintln!(
                "{} the security record of {} could not be read ({e}); restore will not put it back",
                ctx.style.yellow("warning:"),
                path.display()
            );
            None
        });
        let (extras, acl_error) =
            crate::platform::extras_with_acl_status(&path).unwrap_or_else(|e| {
                eprintln!(
                    "{} the extended metadata of {} could not be read ({e}); it is not recorded",
                    ctx.style.yellow("warning:"),
                    path.display()
                );
                Default::default()
            });
        if let Some(error) = acl_error {
            eprintln!(
                "{} the ACL of {} could not be checked ({error}). Its presence is unknown in the manifest",
                ctx.style.yellow("warning:"),
                path.display()
            );
        }
        if security.is_some() || !extras.is_empty() {
            out.push(manifest::EntryMeta {
                rel: entry.rel.clone(),
                security,
                extras,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_slot_defaults_to_the_containing_directory() {
        assert_eq!(default_system(Path::new("/var/www/app/.env")), "app");
        assert_eq!(default_system(Path::new("/x")), "root");
    }
}
