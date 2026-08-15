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
use crate::manifest::{self, Manifest};
use crate::movefs::{self, MoveOptions};
use crate::timefmt;
use crate::validate::{self, Validation};
use crate::vault::{self, State};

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

    let item = ctx.vault.allocate_item_dir(&date, &system, &task)?;
    let name = validation.file_name();
    let destination = item.payload_dir().join(&name);

    let move_kind = match movefs::move_path(
        &validation.target,
        &destination,
        &validation.entries,
        MoveOptions::from_env(),
    ) {
        Ok(kind) => kind,
        Err(e) => {
            // The item directory was claimed a moment ago and nothing ever
            // landed in it. Both removals are `remove_dir`, which refuses a
            // non-empty directory — so if anything did land there despite the
            // error, it stays, and stays visible to `list`.
            let _ = std::fs::remove_dir(item.payload_dir());
            let _ = std::fs::remove_dir(&item.dir);
            return Err(e);
        }
    };

    println!("{}", style.bold("quarantine — the move, alone"));
    detail(style, "item", &item.name);
    detail(style, "move", move_kind.as_str());

    // ---- Phase 3: the record ---------------------------------------------
    let restore = manifest::restore_command(&destination, &validation.target);
    let manifest = Manifest {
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
        move_kind: move_kind.as_str().to_string(),
        notes: validation.notes.clone(),
        approved: None,
        entries: validation.entries.clone(),
    };
    manifest.write_to(&item.manifest_path())?;

    index::append(
        &ctx.vault,
        &index::Entry {
            date,
            item: item.name.clone(),
            // Encoded so a path containing a newline cannot split one ledger
            // row into two.
            original_path: manifest::encode_field(&validation.target.display().to_string()),
            by: ctx.identity.clone(),
            status: State::Inbox.index_status().to_string(),
        },
    )?;

    println!("{}", style.bold("record"));
    detail(
        style,
        "manifest",
        &item.manifest_path().display().to_string(),
    );
    detail(style, "index", "appended · status inbox");
    detail(style, "fallback", &restore);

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_slot_defaults_to_the_containing_directory() {
        assert_eq!(default_system(Path::new("/var/www/app/.env")), "app");
        assert_eq!(default_system(Path::new("/x")), "root");
    }
}
