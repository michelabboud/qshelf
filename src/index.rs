//! `INDEX.md` — the ledger, and the lock that keeps concurrent lanes honest.
//!
//! Several agents work on this machine at once, and two of them quarantining
//! something in the same second must not produce one mangled ledger line. Every
//! read-modify-write of INDEX.md therefore happens under an exclusive advisory
//! lock (`flock` via `std::fs::File::lock`, stable since Rust 1.89 — no crate
//! needed).
//!
//! The lock lives on a dedicated `.index.lock` file rather than on INDEX.md
//! itself. Updating a status rewrites the ledger through a temp file and a
//! `rename`, which swaps the inode — a competitor holding a lock on the *old*
//! inode would think it owned a file nobody was writing to any more.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::error::{IoContext, Result};
use crate::vault::Vault;

/// Field separator used by the ledger, per its own documented format.
const SEP: &str = " · ";

/// One ledger row.
#[derive(Debug, Clone)]
pub struct Entry {
    pub date: String,
    pub item: String,
    pub original_path: String,
    pub by: String,
    pub status: String,
}

impl Entry {
    pub fn render(&self) -> String {
        format!(
            "{}{SEP}{}{SEP}{}{SEP}{}{SEP}{}",
            self.date, self.item, self.original_path, self.by, self.status
        )
    }
}

/// Hold an exclusive advisory lock for the duration of `f`.
///
/// Also used to serialise item-name allocation, which reads four directories
/// and must not interleave with another lane moving an item between two of
/// them. Never call this from inside `f`: `flock` is per open file
/// description, so a nested call would take a second lock rather than
/// re-entering, and two processes doing it could deadlock.
///
/// The lock is released when the file handle drops, including on panic and on
/// process death, so a crashed lane can never wedge the ledger.
pub fn with_lock<T>(vault: &Vault, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let path = vault.index_lock_path();
    let lock = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .ctx(format!("opening the ledger lock {}", path.display()))?;
    lock.lock()
        .ctx(format!("locking the ledger via {}", path.display()))?;
    let result = f();
    // Explicit unlock so the intent is visible; the drop would do it anyway.
    let _ = lock.unlock();
    result
}

/// Append one row. Serialised against every other writer.
pub fn append(vault: &Vault, entry: &Entry) -> Result<()> {
    let path = vault.index_path();
    with_lock(vault, || {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ctx(format!("opening {} to append", path.display()))?;
        // One write of one complete line: even without the lock this would be
        // hard to interleave, and with it the ordering is total.
        file.write_all(format!("{}\n", entry.render()).as_bytes())
            .ctx(format!("appending to {}", path.display()))?;
        file.sync_all()
            .ctx(format!("flushing {}", path.display()))?;
        Ok(())
    })
}

/// Update the status word of an item's row.
///
/// Returns `false` when no row mentions the item — a real possibility for a
/// vault whose ledger was edited by hand, and not an error: the manifest is the
/// truth, the ledger is the map.
pub fn set_status(vault: &Vault, item: &str, status: &str) -> Result<bool> {
    let path = vault.index_path();
    with_lock(vault, || {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => {
                return Err(crate::error::Error::io(
                    format!("reading {}", path.display()),
                    e,
                ));
            }
        };

        let mut key = crate::vault::physical_key(item);
        // An old bare row is safe to update only when it cannot also
        // denote a catalog inventory. Prefer the escaped row when present.
        if key != item && !text.lines().any(|line| row_key(line) == Some(key.as_str())) {
            let mut expected = ExpectedRows::default();
            for state in crate::vault::State::ALL {
                for entry in vault.items_in(state)? {
                    let (id, path) = entry.index_source();
                    expected.manifest(&id, &path);
                }
            }
            if expected.resolve(item) == Some(key.as_str()) {
                key = item.to_owned();
            }
        }
        let mut found = false;
        let mut out = String::with_capacity(text.len());
        for line in text.lines() {
            if row_key(line) == Some(key.as_str()) {
                found = true;
                out.push_str(&replace_status(line, status));
            } else {
                out.push_str(line);
            }
            out.push('\n');
        }
        if !found {
            return Ok(false);
        }
        write_atomically(&path, &out)?;
        Ok(true)
    })
}

/// A ledger row starts with `YYYY-MM-DD` and carries the separator. Prose in
/// the ledger's header does not.
fn is_row(line: &str) -> bool {
    if !line.contains(SEP) {
        return false;
    }
    let bytes = line.as_bytes();
    bytes.len() > 10
        && bytes[..10].iter().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

// A status update needs all five fields. Never replace the last
// surviving field of a truncated row.
fn row_key(line: &str) -> Option<&str> {
    if !is_row(line) {
        return None;
    }
    let mut fields = line.split(SEP);
    let key = fields.nth(1)?.trim();
    fields.nth(2)?;
    Some(key)
}

/// Replace the last `·`-separated field of a row.
fn replace_status(line: &str, status: &str) -> String {
    match line.rfind(SEP) {
        Some(at) => format!("{}{SEP}{status}", &line[..at]),
        None => line.to_string(),
    }
}

/// Write through a temp file and `rename`, so a ledger is never observed
/// half-written — not even by a reader that ignores the lock.
fn write_atomically(path: &Path, contents: &str) -> Result<()> {
    // Unique per process, as in `manifest::write_atomically`. The ledger write
    // is already serialised by the lock, so this is belt and braces — but it
    // also makes any leftover temp file attributable to the lane that died.
    let tmp = path.with_extension(format!("md.{}.tmp", std::process::id()));
    {
        // Owner-only creation (0600 on Unix, owner-only DACL on Windows):
        // `File::create` would take the inherited default and the rename
        // would carry that onto the ledger. Any stale temp at this name —
        // including a planted symlink — is unlinked first, and creation
        // then refuses to write through anything that remains.
        let _ = std::fs::remove_file(&tmp);
        let mut file = crate::platform::create_file_excl_owner_only(&tmp)
            .ctx(format!("creating {}", tmp.display()))?;
        file.write_all(contents.as_bytes())
            .ctx(format!("writing {}", tmp.display()))?;
        file.sync_all().ctx(format!("flushing {}", tmp.display()))?;
    }
    std::fs::rename(&tmp, path).ctx(format!(
        "replacing {} with {}",
        path.display(),
        tmp.display()
    ))?;
    if let Some(parent) = path.parent() {
        let _ = crate::platform::sync_dir(parent);
    }
    Ok(())
}

/// Read every ledger row (used by `status` for a consistency cross-check).
///
/// The ledger's own header documents the row format and therefore contains the
/// separator; a row is recognised by starting with a date, not by punctuation.
pub fn rows(vault: &Vault) -> Result<Vec<String>> {
    let path = vault.index_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(text
            .lines()
            .filter(|l| is_row(l))
            .map(|l| l.to_string())
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(crate::error::Error::io(
            format!("reading {}", path.display()),
            e,
        )),
    }
}

/// The SQLite index always has one canonical key per item. Markdown
/// can predate a hand-written inventory and still name its physical
/// directory. Accept that spelling only for an unambiguous match.
#[derive(Default)]
pub(crate) struct ExpectedRows {
    keys: std::collections::HashSet<String>,
    aliases: std::collections::HashMap<String, Option<String>>,
    count: usize,
}

impl ExpectedRows {
    pub(crate) fn manifest(&mut self, key: &str, path: &Path) {
        if !path.exists() {
            return;
        }
        self.add(key.to_owned());
        if let Some(name) = path
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            && name != key
        {
            self.aliases
                .entry(name.to_owned())
                .and_modify(|target| *target = None)
                .or_insert_with(|| Some(key.to_owned()));
        }
    }

    pub(crate) fn add(&mut self, key: String) {
        self.keys.insert(key);
        self.count += 1;
    }

    pub(crate) fn len(&self) -> usize {
        self.count
    }

    fn resolve<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        if self.keys.contains(name) {
            Some(name)
        } else {
            self.aliases.get(name)?.as_deref()
        }
    }

    pub(crate) fn drifts(&self, rows: &[String]) -> bool {
        if self.keys.len() != self.count || rows.len() != self.count {
            return true;
        }
        let mut remaining = self.keys.clone();
        for row in rows {
            let Some(name) = row_key(row) else {
                return true;
            };
            // A canonical row wins over any legacy spelling. Never use
            // a duplicate row to stand in for a missing inventory.
            let Some(key) = self.resolve(name) else {
                return true;
            };
            if !remaining.remove(key) {
                return true;
            }
        }
        false
    }
}

#[test]
fn drift_includes_rows_too_short_to_update() {
    let mut expected = ExpectedRows::default();
    expected.add("one".to_owned());
    for suffix in ["", " · path", " · path · reason"] {
        assert!(expected.drifts(&[format!("2026-12-30 · one{suffix}")]));
    }
    assert!(!expected.drifts(&["2026-12-30 · one · path · reason · held".into()]));
}

/// Whether INDEX.md's rows disagree with `expected`: different name
/// sets, or a count mismatch (a duplicated row inflates the count
/// while the set still matches).
pub fn drifts(rows: &[String], expected: &std::collections::HashSet<String>) -> bool {
    rows.len() != expected.len() || row_item_names(rows) != *expected
}

/// The item names INDEX.md's rows claim, as a set. Row shape is
/// `date · item · path · by · status` (see [`Entry::render`]), so the
/// item is the second `SEP` cell. Rows that do not split that way
/// contribute nothing — they still count in `rows().len()`, so a
/// malformed row shows up as count drift even when the sets match.
pub fn row_item_names(rows: &[String]) -> std::collections::HashSet<String> {
    rows.iter()
        .filter_map(|line| line.split(SEP).nth(1))
        .map(|cell| cell.trim().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_renders_in_the_ledgers_documented_format() {
        let entry = Entry {
            date: "2026-08-15".into(),
            item: "2026-08-15_x_gate10_01".into(),
            original_path: "/home/michel/projects/x/.env".into(),
            by: "michel@wsl".into(),
            status: "inbox".into(),
        };
        assert_eq!(
            entry.render(),
            "2026-08-15 · 2026-08-15_x_gate10_01 · /home/michel/projects/x/.env · michel@wsl · inbox"
        );
    }

    #[test]
    fn the_ledgers_own_header_is_not_counted_as_a_row() {
        assert!(is_row("2026-08-15 · item_01 · /a/b · michel · inbox"));
        assert!(!is_row(
            "*Format: `YYYY-MM-DD · <item-dir> · <original path> · <by> · STATUS(inbox|held)`*"
        ));
        assert!(!is_row("# Quarantine ledger"));
        assert!(!is_row(""));
    }

    #[test]
    fn status_replacement_only_touches_the_last_field() {
        let line = "2026-08-15 · item_01 · /a/b · michel · inbox";
        assert_eq!(
            replace_status(line, "held"),
            "2026-08-15 · item_01 · /a/b · michel · held"
        );
        // A path containing the separator must not confuse the replacement.
        let odd = "2026-08-15 · item_01 · /a · b · michel · inbox";
        assert!(replace_status(odd, "restored").ends_with("michel · restored"));
    }
}
