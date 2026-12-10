//! `MANIFEST.md` — provenance that travels with the file (`QUARANTINE.md` §1
//! law 3).
//!
//! The head of the document is *exactly* the field list `QUARANTINE.md` §2
//! prescribes, in that order, including the `restore:` line and the deliberately
//! empty `outcome:`. A human following the hand procedure and a manifest written
//! by this tool must be indistinguishable, because the hand procedure is the
//! fallback wherever the binary is absent.
//!
//! Everything qshelf knows beyond that canonical set lives below it, under an
//! explicit "Validation record" heading, so the canonical block is never
//! diluted. The per-entry hash table for directory payloads lives there too.

use std::path::Path;

use crate::error::{Error, IoContext, Result};
use crate::hash::{EntryKind, PayloadEntry};
use crate::timefmt;

/// The canonical fields, plus qshelf's validation record.
#[derive(Debug, Clone)]
pub struct Manifest {
    pub when: String,
    pub by: String,
    pub original_path: String,
    pub sha256: String,
    pub size: u64,
    pub mtime: String,
    pub reason: String,
    pub restore: String,
    pub notified: String,
    pub outcome: String,

    // Validation record — informational, never authorization.
    pub tool: String,
    pub item: String,
    pub task: String,
    pub system: String,
    pub git_check_ignore: String,
    pub move_kind: String,
    pub notes: Vec<String>,
    pub approved: Option<String>,
    pub entries: Vec<PayloadEntry>,
    /// Per-entry metadata a move may not carry by itself: the platform's
    /// opaque security record (hook 2; Windows SDDL) and the presence of
    /// xattrs, an ACL, extra hard links or sparseness (U11). Rendered as its
    /// own table, only when non-empty, so manifests without any keep their
    /// exact old shape and old manifests load with this empty.
    pub entry_meta: Vec<EntryMeta>,
}

/// One row of the manifest's entry-metadata table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryMeta {
    /// Same `rel` as the payload entry it describes.
    pub rel: String,
    pub security: Option<String>,
    pub extras: crate::platform::EntryExtras,
}

/// The heading of the entry-metadata table. A section of its own, after the
/// payload table, with three columns — so a reader that predates it (which
/// requires four or five cells per payload row) skips its rows.
const ENTRY_META_HEADING: &str =
    "## Entry metadata (restored where the platform can — never authorization)";

impl Manifest {
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str("# Quarantine manifest\n");
        out.push_str(&format!("- when: {}\n", encode_field(&self.when)));
        // Q7: EVERY field is encoded, not just the paths. `--by` was trimmed
        // but not encoded, so an identity containing a newline plus
        // `- original path: /somewhere/else` injected an earlier field — and
        // the parser took the first occurrence, so `restore` targeted the
        // injected path. Encoding closes it at the writer; the duplicate-field
        // rejection in `load` closes it at the reader too.
        out.push_str(&format!("- by: {}\n", encode_field(&self.by)));
        out.push_str(&format!(
            "- original path: {}\n",
            encode_field(&self.original_path)
        ));
        out.push_str(&format!(
            "- sha256: {}  · size: {}  · mtime: {}\n",
            self.sha256, self.size, self.mtime
        ));
        out.push_str(&format!(
            "- reason: {}\n",
            encode_field(&one_line(&self.reason))
        ));
        // The ONE field that is not encoded, and the reason matters: this line
        // is designed to be PASTED INTO A SHELL — QUARANTINE.md §2 designates
        // it the procedure wherever the binary is absent. Encoding it doubles
        // every backslash, so bash would receive `\\xc2` and name a different
        // file than the one quarantined. It does not need encoding either:
        // `shell_quote` emits ANSI-C `$'...'` for anything containing a
        // control character, so the value is guaranteed to be one line already.
        out.push_str(&format!("- restore: {}\n", self.restore));
        out.push_str(&format!("- notified: {}\n", encode_field(&self.notified)));
        out.push_str(&format!("- outcome: {}\n", encode_field(&self.outcome)));

        out.push_str("\n## Validation record (informational — never authorization)\n");
        out.push_str(&format!("- tool: {}\n", encode_field(&self.tool)));
        out.push_str(&format!("- item: {}\n", encode_field(&self.item)));
        out.push_str(&format!(
            "- task: {} · system: {}\n",
            encode_field(&self.task),
            encode_field(&self.system)
        ));
        out.push_str(&format!(
            "- git check-ignore: {}\n",
            encode_field(&self.git_check_ignore)
        ));
        out.push_str(&format!("- move: {}\n", encode_field(&self.move_kind)));
        if let Some(approved) = &self.approved {
            out.push_str(&format!(
                "- approved (verbatim): {}\n",
                encode_field(&one_line(approved))
            ));
        }
        for note in &self.notes {
            out.push_str(&format!("- note: {}\n", encode_field(&one_line(note))));
        }

        out.push_str("\n## Payload manifest\n\n");
        // The header follows the entries: a mode column is written only
        // when every entry carries a recorded mode. (Production entries
        // always do — `describe` records one per kind — but a manifest
        // assembled from a legacy load must re-render in the legacy
        // four-column shape rather than emitting five-column rows a
        // header-aware reader would void. render→load must round-trip
        // for every value, not just the ones put() builds.)
        let with_mode = !self.entries.is_empty() && self.entries.iter().all(|e| e.mode.is_some());
        if with_mode {
            out.push_str("| rel | kind | size | sha256 | mode |\n|---|---|---|---|---|\n");
        } else {
            out.push_str("| rel | kind | size | sha256 |\n|---|---|---|---|\n");
        }
        for entry in &self.entries {
            if with_mode {
                out.push_str(&format!(
                    "| {} | {} | {} | {} | {} |\n",
                    encode_field(&entry.rel),
                    entry.kind.as_str(),
                    entry.size,
                    entry.sha256.as_deref().unwrap_or("—"),
                    entry
                        .mode
                        .map(|bits| format!("{bits:04o}"))
                        .unwrap_or_else(|| "—".to_string())
                ));
            } else {
                out.push_str(&format!(
                    "| {} | {} | {} | {} |\n",
                    encode_field(&entry.rel),
                    entry.kind.as_str(),
                    entry.size,
                    entry.sha256.as_deref().unwrap_or("—")
                ));
            }
        }
        if !self.entry_meta.is_empty() {
            out.push_str(&format!("\n{ENTRY_META_HEADING}\n\n"));
            out.push_str("| rel | security | extras |\n|---|---|---|\n");
            for meta in &self.entry_meta {
                let extras = meta.extras.render();
                out.push_str(&format!(
                    "| {} | {} | {} |\n",
                    encode_field(&meta.rel),
                    meta.security
                        .as_deref()
                        .map(encode_field)
                        .unwrap_or_else(|| "—".to_string()),
                    if extras.is_empty() {
                        "—".to_string()
                    } else {
                        encode_field(&extras)
                    }
                ));
            }
        }
        out
    }

    /// The security record captured for `rel`, if any.
    pub fn security_for(&self, rel: &str) -> Option<&str> {
        self.entry_meta
            .iter()
            .find(|m| m.rel == rel)
            .and_then(|m| m.security.as_deref())
    }

    pub fn write_to(&self, path: &Path) -> Result<()> {
        write_atomically(path, &self.render())
    }

    /// Read a manifest back. Tolerant by design: a manifest an operator has
    /// annotated by hand must still be readable, because the manifest is the
    /// truth and the tool is only its clerk.
    pub fn load(path: &Path) -> Result<Manifest> {
        let text = std::fs::read_to_string(path).ctx(format!("reading {}", path.display()))?;
        let mut manifest = Manifest {
            when: String::new(),
            by: String::new(),
            original_path: String::new(),
            sha256: String::new(),
            size: 0,
            mtime: String::new(),
            reason: String::new(),
            restore: String::new(),
            notified: String::new(),
            outcome: String::new(),
            tool: String::new(),
            item: String::new(),
            task: String::new(),
            system: String::new(),
            git_check_ignore: String::new(),
            move_kind: String::new(),
            notes: Vec::new(),
            approved: None,
            entries: Vec::new(),
            entry_meta: Vec::new(),
        };

        // R5: a duplicate of EVERY canonical field is refused, not just
        // `original path` — `when` was the one that slipped through the round-3
        // pass and made the claim false for exactly one field. First-wins is how the identity injection landed,
        // and the reason it landed on that field was that it was the only one
        // guarded — not that it was the only one reachable.
        let mut seen: std::collections::BTreeSet<&'static str> = std::collections::BTreeSet::new();
        let mut duplicate: Option<&'static str> = None;
        let mut once = |name: &'static str, duplicate: &mut Option<&'static str>| {
            if !seen.insert(name) {
                *duplicate = Some(name);
            }
        };
        let mut in_approval_block = false;
        // The payload-table header decides the row format: a header
        // naming a `mode` column makes a valid octal mode mandatory on
        // every row (a blank/dash cell then voids the row, and the
        // entry-count check refuses — a damaged current manifest must
        // not silently lose mode verification). A legacy four-column
        // header keeps the old skip-the-check behaviour.
        let mut header_has_mode = false;
        let mut in_entry_meta = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with("## ") {
                in_approval_block = line.starts_with("## Approval");
                in_entry_meta = line == ENTRY_META_HEADING;
            }
            if in_entry_meta {
                if let Some(meta) = parse_meta_row(line) {
                    manifest.entry_meta.push(meta);
                }
                continue;
            }
            if let Some(rest) = field(line, "when") {
                once("when", &mut duplicate);
                manifest.when = decode_field(rest);
            } else if let Some(rest) = field(line, "by") {
                once("by", &mut duplicate);
                manifest.by = decode_field(rest);
            } else if let Some(rest) = field(line, "original path") {
                // Q7: a SECOND occurrence is refused outright rather than
                // resolved by a first-wins rule. First-wins is precisely how
                // the identity injection landed: an injected line appeared
                // ABOVE the real one. A manifest with two of these is not a
                // manifest whose meaning anyone should guess at.
                once("original path", &mut duplicate);
                manifest.original_path = decode_field(rest);
            } else if let Some(rest) = field(line, "sha256") {
                once("sha256", &mut duplicate);
                parse_hash_line(rest, &mut manifest);
            } else if let Some(rest) = field(line, "reason") {
                once("reason", &mut duplicate);
                manifest.reason = decode_field(rest);
            } else if let Some(rest) = field(line, "restore") {
                once("restore", &mut duplicate);
                // Not decoded, because it is not encoded — see `render`.
                manifest.restore = rest.to_string();
            } else if let Some(rest) = field(line, "notified") {
                once("notified", &mut duplicate);
                manifest.notified = decode_field(rest);
            } else if let Some(rest) = field(line, "outcome") {
                once("outcome", &mut duplicate);
                manifest.outcome = decode_field(rest);
            } else if let Some(rest) = field(line, "item") {
                once("item", &mut duplicate);
                manifest.item = decode_field(rest);
            } else if let Some(rest) = field(line, "task") {
                // `- task: <t> · system: <s>` — one written line carrying two
                // fields, so one duplicate guard covers both. A hand-written
                // manifest with only `task:` parses with system left empty.
                once("task", &mut duplicate);
                match rest.split_once(" · system:") {
                    Some((task, system)) => {
                        manifest.task = decode_field(task.trim());
                        manifest.system = decode_field(system.trim());
                    }
                    None => {
                        manifest.task = decode_field(rest);
                    }
                }
            } else if let Some(rest) = field(line, "note") {
                manifest.notes.push(rest.into());
            } else if let Some(rest) = field(line, "approved (verbatim)") {
                manifest.approved = Some(decode_field(rest));
            } else if let Some(rest) = line.strip_prefix("> ") {
                // The `## Approval (recorded verbatim)` block, which is what
                // `set_outcome` actually writes. Round 3 parsed only the field
                // form that production never emits, so `manifest.approved` was
                // effectively dead and reconciliation rested on one signal
                // instead of two. Now both arms are real.
                if in_approval_block {
                    manifest.approved = Some(decode_field(rest));
                }
            } else if line.starts_with('|') {
                if let Some(has_mode) = table_header_mode(line) {
                    header_has_mode = has_mode;
                } else if let Some(entry) = parse_entry_row(line, header_has_mode) {
                    manifest.entries.push(entry);
                }
            }
        }

        if let Some(name) = duplicate {
            return Err(Error::env(format!(
                "{} has more than one `{name}:` line — refusing to guess which one is real. \
                 A manifest is a record, not a negotiation.",
                path.display()
            )));
        }

        if manifest.original_path.is_empty() {
            return Err(Error::env(format!(
                "{} has no `original path:` line — it is not a usable manifest",
                path.display()
            )));
        }
        Ok(manifest)
    }

    /// Append a line to the manifest's record. Used for facts established
    /// after the manifest was first written, such as the state of the payload
    /// at the moment it was approval-deleted.
    pub fn append_note(path: &Path, note: &str) -> Result<()> {
        let mut text = std::fs::read_to_string(path).ctx(format!("reading {}", path.display()))?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("- note: {}\n", encode_field(&one_line(note))));
        write_atomically(path, &text)
    }

    /// Record an outcome and rewrite the file, preserving everything else.
    pub fn set_outcome(path: &Path, outcome: &str, approved: Option<&str>) -> Result<()> {
        let text = std::fs::read_to_string(path).ctx(format!("reading {}", path.display()))?;
        let mut out = String::with_capacity(text.len() + 128);
        let mut wrote_outcome = false;
        for line in text.lines() {
            if line.trim_start().starts_with("- outcome:") {
                // R5: encoded, like every other write site. `set_outcome` is
                // the one the round-2 encoding pass missed, and it is fed the
                // restore DESTINATION — so a `--to` whose leaf contains a
                // newline injected a manifest line after the fact.
                out.push_str(&format!("- outcome: {}\n", encode_field(outcome)));
                wrote_outcome = true;
            } else {
                out.push_str(line);
                out.push('\n');
            }
        }
        if !wrote_outcome {
            out.push_str(&format!("- outcome: {}\n", encode_field(outcome)));
        }
        if let Some(approved) = approved {
            out.push_str(&format!(
                "\n## Approval (recorded verbatim)\n\n> {}\n",
                encode_field(&one_line(approved))
            ));
        }
        write_atomically(path, &out)
    }
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.strip_prefix(&format!("- {name}:"))
        .map(|rest| rest.trim())
}

/// `- sha256: <hash>  · size: <n>  · mtime: <ts>`
fn parse_hash_line(rest: &str, manifest: &mut Manifest) {
    let mut parts = rest.split('·');
    if let Some(hash) = parts.next() {
        manifest.sha256 = hash.trim().to_string();
    }
    for part in parts {
        let part = part.trim();
        if let Some(size) = part.strip_prefix("size:") {
            manifest.size = size.trim().parse().unwrap_or(0);
        } else if let Some(mtime) = part.strip_prefix("mtime:") {
            manifest.mtime = mtime.trim().to_string();
        }
    }
}

/// One row of the entry-metadata table; `None` for the header, the
/// separator, or anything that is not a three-cell row.
fn parse_meta_row(line: &str) -> Option<EntryMeta> {
    if !line.starts_with('|') {
        return None;
    }
    let cells = table_cells(line);
    if cells.len() != 3 || is_separator_row(&cells) || cells == ["rel", "security", "extras"] {
        return None;
    }
    let cell = |c: &str| (!matches!(c, "—" | "")).then(|| decode_field(c));
    Some(EntryMeta {
        rel: decode_field(cells[0]),
        security: cell(cells[1]),
        extras: cell(cells[2])
            .map(|c| crate::platform::EntryExtras::parse(&c))
            .unwrap_or_default(),
    })
}

/// Split a table line into trimmed cells.
fn table_cells(line: &str) -> Vec<&str> {
    line.trim_matches('|')
        .split('|')
        .map(|c| c.trim())
        .collect()
}

/// Whether `line` is the payload-table header, and whether that header
/// names a `mode` column. Exact cell match, never a prefix: a payload
/// file literally named `rel` (or starting `--`) is data, not furniture.
fn table_header_mode(line: &str) -> Option<bool> {
    let cells = table_cells(line);
    if cells == ["rel", "kind", "size", "sha256", "mode"] {
        Some(true)
    } else if cells == ["rel", "kind", "size", "sha256"] {
        Some(false)
    } else {
        None
    }
}

/// Whether every cell is a dash-rule (`---`, `:---`, `---:`), i.e. the
/// markdown separator row under the header.
fn is_separator_row(cells: &[&str]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|c| {
            let body = c.strip_prefix(':').unwrap_or(c);
            let body = body.strip_suffix(':').unwrap_or(body);
            !body.is_empty() && body.bytes().all(|b| b == b'-')
        })
}

fn parse_entry_row(line: &str, require_mode: bool) -> Option<PayloadEntry> {
    let cells = table_cells(line);
    // Four columns in manifests written before modes were recorded, five
    // since. The mode column is LAST so a 0.5.0 reader copes with legacy
    // rows; note the asymmetry honestly — a pre-0.5 reader required
    // exactly four cells and drops five-column rows outright, so a
    // downgrade restore fails entry-count verification (fail-closed)
    // rather than silently accepting modes it cannot see.
    if !(4..=5).contains(&cells.len()) || is_separator_row(&cells) {
        return None;
    }
    let kind = EntryKind::parse(cells[1])?;
    // Mode cell: an octal value is required whenever the table header
    // names the column (current manifests always write one). A dash,
    // blank, missing or garbage cell then voids the whole row instead
    // of silently disabling the mode check — the entry count
    // mismatches on verify and the restore refuses. Under a legacy
    // header a missing mode stays `None` and verification skips it.
    let mode = match cells.get(4) {
        Some(&octal) if !matches!(octal, "—" | "") => Some(u32::from_str_radix(octal, 8).ok()?),
        _ if require_mode => return None,
        _ => None,
    };
    Some(PayloadEntry {
        rel: decode_field(cells[0]),
        kind,
        size: cells[2].parse().ok()?,
        sha256: match cells[3] {
            "—" | "" => None,
            hash => Some(hash.to_string()),
        },
        mode,
    })
}

/// Collapse newlines so a multi-line `--reason` cannot break the field format.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Escape a path or name for a structured field.
///
/// A file name may contain a newline, a tab, or a `|`. Written raw, such a name
/// splits a manifest field across lines or breaks a table row, and the manifest
/// stops being loadable — which would mean a file that quarantines fine and
/// then cannot be restored by the tool that took it. Names like that are
/// exactly the ones most likely to want quarantining, so they are encoded here
/// rather than refused.
///
/// The escape is unambiguous because the escape character itself is escaped
/// first; [`decode_field`] is its exact inverse.
pub fn encode_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let last = text.chars().count().saturating_sub(1);
    for (i, ch) in text.chars().enumerate() {
        // A leading or trailing space would be eaten by the parser's `trim()`,
        // which would silently restore `/work/data ` to `/work/data` — a
        // different, empty path. Interior spaces are safe and stay readable.
        if ch == ' ' && (i == 0 || i == last) {
            out.push_str(r"\x20");
            continue;
        }
        match ch {
            '\\' => out.push_str(r"\\"),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            // `\|` would be wrong: the cell splitter looks for the character
            // itself, so the escape must not contain one.
            '|' => out.push_str(r"\x7c"),
            // Any other control character becomes a visible escape rather than
            // something that can move a terminal cursor around.
            c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Inverse of [`encode_field`].
pub fn decode_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('|') => out.push('|'),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    Some(c) => out.push(c),
                    // Not an escape we wrote: keep it verbatim rather than
                    // silently losing characters from a path.
                    None => {
                        out.push_str("\\x");
                        out.push_str(&hex);
                    }
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Quote a path for a shell command that a human will paste.
///
/// Three forms, in order of preference: bare when the path is boring, single
/// quotes when it merely contains spaces or shell metacharacters, and ANSI-C
/// (`$'…'`) when it contains a control character. The last case matters because
/// a raw newline inside single quotes is valid shell but would split the
/// manifest's `restore:` field across lines — the command must stay on one
/// line *and* stay correct, and `$'…'` is the only form that does both.
pub fn shell_quote(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if !raw.is_empty()
        && raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/@+:=,".contains(c))
    {
        return raw.into_owned();
    }
    if raw.chars().any(char::is_control) {
        let mut out = String::with_capacity(raw.len() + 4);
        for ch in raw.chars() {
            match ch {
                '\\' => out.push_str(r"\\"),
                '\'' => out.push_str(r"\'"),
                '\n' => out.push_str(r"\n"),
                '\r' => out.push_str(r"\r"),
                '\t' => out.push_str(r"\t"),
                // L1: a C1 control (U+0080–U+009F) is TWO bytes in UTF-8, and
                // bash's `$'\xHH'` emits exactly ONE byte — so a single
                // escape named a DIFFERENT file than the one quarantined. This
                // is the human-pasteable recovery line that QUARANTINE.md §2
                // designates as the procedure where the binary is absent, so
                // it must be right. Every byte of the encoding, one escape
                // each.
                c if c.is_control() => {
                    let mut buf = [0u8; 4];
                    for byte in c.encode_utf8(&mut buf).as_bytes() {
                        out.push_str(&format!("\\x{byte:02x}"));
                    }
                }
                c => out.push(c),
            }
        }
        return format!("$'{out}'");
    }
    format!("'{}'", raw.replace('\'', r"'\''"))
}

/// The `restore:` line in `QUARANTINE.md`'s own words: a literal `mv` with no
/// globs, usable when the binary is absent.
pub fn restore_command(payload_path: &Path, original: &Path) -> String {
    #[cfg(windows)]
    {
        // The binary-absent procedure in PowerShell's own words.
        fn ps_quote(path: &Path) -> String {
            format!("'{}'", path.to_string_lossy().replace('\'', "''"))
        }
        format!(
            "Move-Item -LiteralPath {} -Destination {}",
            ps_quote(payload_path),
            ps_quote(original)
        )
    }
    #[cfg(not(windows))]
    {
        format!("mv {} {}", shell_quote(payload_path), shell_quote(original))
    }
}

/// Write a record through a temp file and `rename`, at mode 0600, flushing both
/// the file and its directory.
///
/// The manifest is the truth (`QUARANTINE.md` §1 law 3): it is the only record
/// of where a payload came from, and for an approval-deleted item it outlives
/// the payload entirely. A plain `write` truncates first, so a full disk or a
/// power loss mid-write destroys exactly the document that cannot be
/// reconstructed. The ledger has always been written this way; the record that
/// matters more should not be written more carelessly.
pub fn write_atomically(path: &Path, contents: &str) -> Result<()> {
    use std::io::Write as _;

    // The temp name carries this process's id. Two lanes writing outcomes into
    // the same manifest at the same moment would otherwise share one temp path:
    // the first to `rename` consumes it, and the second gets a bare ENOENT
    // while its directory still exists — a confusing failure with a
    // one-character cause.
    let tmp = path.with_extension(format!("md.{}.tmp", std::process::id()));
    {
        // As in the ledger writer: unlink any stale temp (a planted link
        // included), then create owner-only and exclusive.
        let _ = std::fs::remove_file(&tmp);
        let mut file = crate::platform::create_file_excl_owner_only(&tmp)
            .ctx(format!("creating {}", tmp.display()))?;
        file.write_all(contents.as_bytes())
            .ctx(format!("writing {}", tmp.display()))?;
        file.sync_all().ctx(format!("flushing {}", tmp.display()))?;
    }
    std::fs::rename(&tmp, path).ctx(format!("replacing {}", path.display()))?;
    if let Some(parent) = path.parent() {
        let _ = crate::platform::sync_dir(parent);
    }
    Ok(())
}

/// The stamp used in `outcome:` lines.
pub fn today() -> String {
    timefmt::fmt_date_utc(timefmt::now_unix())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample() -> Manifest {
        Manifest {
            when: "2026-08-15T12:04:56Z".into(),
            by: "michel@wsl".into(),
            original_path: "/home/michel/projects/x/.env".into(),
            sha256: "a".repeat(64),
            size: 956,
            mtime: "2026-08-09T05:05:56Z".into(),
            reason: "looked like\n test output, but the mtime says otherwise".into(),
            restore:
                "mv /home/michel/.quarantine/inbox/i/payload/.env /home/michel/projects/x/.env"
                    .into(),
            notified: "MANIFEST.md · close-out report".into(),
            outcome: String::new(),
            tool: "qshelf 0.1.0".into(),
            item: "2026-08-15_x_gate10_01".into(),
            task: "gate10".into(),
            system: "x".into(),
            git_check_ignore: "IGNORED by `.gitignore:3:.env` — informational only".into(),
            move_kind: "rename(2)".into(),
            notes: vec!["looks secret-bearing".into()],
            approved: None,
            entries: vec![PayloadEntry {
                rel: ".env".into(),
                kind: EntryKind::File,
                size: 956,
                sha256: Some("a".repeat(64)),
                mode: Some(0o600),
            }],
            entry_meta: Vec::new(),
        }
    }

    /// Hook 2 / U11: the entry-metadata table round-trips, a manifest
    /// without it renders exactly as before, and its rows never leak into
    /// the payload entries.
    #[test]
    fn entry_metadata_round_trips_and_stays_out_of_the_payload_table() {
        let plain = sample();
        assert!(!plain.render().contains("Entry metadata"));
        let mut m = sample();
        m.entry_meta = vec![EntryMeta {
            rel: ".env".into(),
            security: Some("O:BAG:BAD:P(A;;FA;;;OW)".into()),
            extras: crate::platform::EntryExtras {
                xattrs: vec!["user.a".into()],
                acl: true,
                hard_links: Some(2),
                sparse: false,
            },
        }];
        let dir = std::env::temp_dir().join(format!("qshelf-meta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("MANIFEST.md");
        m.write_to(&path).unwrap();
        let back = Manifest::load(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            back.entries, m.entries,
            "metadata rows are not payload entries"
        );
        assert_eq!(back.entry_meta, m.entry_meta);
        assert_eq!(back.security_for(".env"), Some("O:BAG:BAD:P(A;;FA;;;OW)"));
    }

    #[test]
    fn the_canonical_head_matches_quarantine_md_field_for_field() {
        let rendered = sample().render();
        let head: Vec<&str> = rendered.lines().take(9).collect();
        assert_eq!(head[0], "# Quarantine manifest");
        let names: Vec<&str> = head[1..]
            .iter()
            .map(|l| l.split(':').next().unwrap())
            .collect();
        assert_eq!(
            names,
            vec![
                "- when",
                "- by",
                "- original path",
                "- sha256",
                "- reason",
                "- restore",
                "- notified",
                "- outcome",
            ]
        );
        assert!(
            rendered.contains("- outcome: \n"),
            "a fresh manifest's outcome must be present and empty"
        );
    }

    #[test]
    fn a_multiline_reason_cannot_break_the_field_format() {
        let rendered = sample().render();
        let reason = rendered
            .lines()
            .find(|l| l.starts_with("- reason:"))
            .unwrap();
        assert_eq!(
            reason,
            "- reason: looked like test output, but the mtime says otherwise"
        );
    }

    #[test]
    fn render_then_load_round_trips_the_fields_that_matter() {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target/manifest-tests");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("MANIFEST.md");
        let original = sample();
        original.write_to(&path).unwrap();

        let loaded = Manifest::load(&path).unwrap();
        assert_eq!(loaded.original_path, original.original_path);
        assert_eq!(loaded.sha256, original.sha256);
        assert_eq!(loaded.size, 956);
        assert_eq!(loaded.mtime, original.mtime);
        assert_eq!(loaded.entries, original.entries);
        assert_eq!(loaded.outcome, "");
        // The combined `- task: … · system: …` line is written but was never
        // parsed, so both fields loaded empty and every ledger row carried
        // empty system/task — invisible until `query` tried to filter on
        // them. Same dead-field shape as `approved` before round 3.
        assert_eq!(loaded.task, original.task);
        assert_eq!(loaded.system, original.system);
    }

    #[test]
    fn entry_rows_parse_with_and_without_the_mode_column() {
        // The header decides: legacy four-column tables load with no
        // mode; current five-column tables REQUIRE a valid octal mode
        // (dash/blank/garbage voids the row, so verification fail-closes
        // on the entry count instead of silently skipping the check).
        let legacy = parse_entry_row("| .env | file | 956 | abc123 |", false)
            .expect("four-column row parses");
        assert_eq!(legacy.mode, None);
        let current = parse_entry_row("| .env | file | 956 | abc123 | 0600 |", true)
            .expect("five-column row parses");
        assert_eq!(current.mode, Some(0o600));
        assert_eq!(
            parse_entry_row("| .env | file | 956 | abc123 | — |", true),
            None
        );
        assert_eq!(
            parse_entry_row("| .env | file | 956 | abc123 |  |", true),
            None
        );
        assert_eq!(
            parse_entry_row("| .env | file | 956 | abc123 |", true),
            None
        );
        assert_eq!(
            parse_entry_row("| .env | file | 956 | abc123 | — |", false).map(|e| e.mode),
            Some(None)
        );
        // A payload literally named `rel` is data, not the header.
        let rel = parse_entry_row("| rel | file | 3 | abc123 | 0644 |", true)
            .expect("a file named rel is an entry");
        assert_eq!(rel.rel, "rel");
        assert_eq!(
            table_header_mode("| rel | kind | size | sha256 | mode |"),
            Some(true)
        );
        assert_eq!(table_header_mode("| rel | file | 3 | abc | 0644 |"), None);
    }

    #[test]
    fn setting_an_outcome_preserves_every_other_line() {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target/manifest-outcome");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("MANIFEST.md");
        sample().write_to(&path).unwrap();
        let before = std::fs::read_to_string(&path).unwrap().lines().count();

        Manifest::set_outcome(&path, "restored 2026-08-15", None).unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after.lines().count(), before);
        assert!(after.contains("- outcome: restored 2026-08-15"));
        assert!(after.contains("- original path: /home/michel/projects/x/.env"));

        Manifest::set_outcome(
            &path,
            "deleted 2026-08-15",
            Some("Michel approved on 08-15"),
        )
        .unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(after.contains("> Michel approved on 08-15"));
        assert!(
            !after.contains("- outcome: restored"),
            "outcome is replaced"
        );
    }

    #[test]
    fn a_manifest_without_an_original_path_is_rejected() {
        let dir = std::env::current_dir().unwrap().join("target/manifest-bad");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("MANIFEST.md");
        std::fs::write(&path, "# Quarantine manifest\n- when: now\n").unwrap();
        assert!(Manifest::load(&path).is_err());
    }

    #[test]
    fn hostile_names_survive_the_manifest_round_trip() {
        // A file name may contain a newline, a tab, or a pipe. Written raw,
        // any of them would break the field or the table row and leave a file
        // that could be quarantined but not restored.
        for hostile in [
            "plain.txt",
            "with space.txt",
            "with\nnewline.txt",
            "with\ttab.txt",
            "with|pipe.txt",
            r"with\backslash.txt",
            r"literal\nnot-a-newline.txt",
            "ünïcödé-名前.txt",
            "with\u{7}bell.txt",
        ] {
            let encoded = encode_field(hostile);
            assert!(
                !encoded.contains('\n'),
                "{hostile:?} encoded to a multi-line field"
            );
            assert!(
                !encoded.contains('|'),
                "{hostile:?} encoded to a broken table cell"
            );
            assert_eq!(
                decode_field(&encoded),
                hostile,
                "round trip failed for {hostile:?}"
            );
        }
    }

    #[test]
    fn a_newline_in_a_name_still_produces_a_loadable_manifest() {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target/manifest-hostile");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut manifest = sample();
        manifest.original_path = "/home/michel/a\nb|c\td.txt".into();
        manifest.entries = vec![PayloadEntry {
            rel: "a\nb|c\td.txt".into(),
            kind: EntryKind::File,
            size: 3,
            sha256: Some("c".repeat(64)),
            mode: Some(0o644),
        }];
        let path = dir.join("MANIFEST.md");
        manifest.write_to(&path).unwrap();

        let loaded = Manifest::load(&path).unwrap();
        assert_eq!(loaded.original_path, "/home/michel/a\nb|c\td.txt");
        assert_eq!(loaded.entries.len(), 1, "the table row must still parse");
        assert_eq!(loaded.entries[0].rel, "a\nb|c\td.txt");
    }

    #[test]
    fn shell_quoting_survives_hostile_file_names() {
        assert_eq!(shell_quote(Path::new("/a/b_c-1.txt")), "/a/b_c-1.txt");
        assert_eq!(shell_quote(Path::new("/a/b c.txt")), "'/a/b c.txt'");
        assert_eq!(
            shell_quote(Path::new("/a/it's; rm -rf /.txt")),
            r"'/a/it'\''s; rm -rf /.txt'"
        );
        let cmd = restore_command(
            &PathBuf::from("/vault/payload/a b"),
            &PathBuf::from("/home/x/a b"),
        );
        #[cfg(unix)]
        assert_eq!(cmd, "mv '/vault/payload/a b' '/home/x/a b'");
        #[cfg(windows)]
        assert_eq!(
            cmd,
            "Move-Item -LiteralPath '/vault/payload/a b' -Destination '/home/x/a b'"
        );

        // A control character forces ANSI-C quoting, so the fallback command
        // stays on one line and stays correct.
        let quoted = shell_quote(Path::new("/home/x/a\nb.txt"));
        assert_eq!(quoted, r"$'/home/x/a\nb.txt'");
        assert!(
            !quoted.contains('\n'),
            "the restore line must not span lines"
        );
        assert_eq!(shell_quote(Path::new("/home/x/a\tb")), r"$'/home/x/a\tb'");
    }
}
