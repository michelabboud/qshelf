//! `qshelf db` — a consistent copy of a database into `db/`.
//!
//! Safety analysis (the verb exists because the copy-then-delete instinct is
//! how databases get lost, so the copy has to be the safe shape):
//!
//! - **Copy, never move.** The source is untouched: SQLite sources are
//!   opened read-only and copied with the Online Backup API, which is
//!   consistent even against a live WAL-mode writer — unlike `cp`, which
//!   can capture half a transaction. PostgreSQL sources go through
//!   `pg_dump` (custom format), never a file copy of a live data directory.
//! - **Verify before publish.** The copy lands in staging inside `db/`,
//!   is verified there (SQLite: `integrity_check` plus per-table row
//!   counts against the source; PostgreSQL: non-empty plus a
//!   `pg_restore --list` when `pg_restore` is available), and only then is
//!   renamed onto a claimed destination name. A failed copy publishes
//!   nothing and leaves no partial file under a final name.
//! - **Refusals before any byte moves:** `/tmp`, vault-internal, `.git`,
//!   transcript locations, symlinked sources (the same location laws as
//!   `put`), a non-SQLite file handed to the SQLite path, and PostgreSQL
//!   names that could be read as options.
//! - **Recorded, not quarantined.** A copy is not an item: no manifest, no
//!   ledger row. One `INDEX.md` line says what was copied, from where, and
//!   why (`--reason`), so the copy's provenance is as auditable as a put's.
//!
//! Out of scope deliberately: row-level surgery, restores (use
//! `sqlite3`/`.restore` or `pg_restore` from the copy in `db/`), and
//! anything that writes to the source database.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, backup::Backup};

use crate::cmd::{Ctx, detail};
use crate::error::{Error, Result};
use crate::fsident;
use crate::index;
use crate::laws;
use crate::timefmt;
use crate::validate;
use crate::vault;

/// Marks a staging file in `db/`: `.{slug}.tmp-{pid}-{nonce}`.
const STAGING_MARKER: &str = ".tmp-";

/// INDEX.md's cell separator (`index.rs` owns the format).
const INDEX_SEP: &str = " · ";

/// The status cell that marks an INDEX row as a db copy, followed by the
/// encoded reason.
const DB_COPY_MARKER: &str = "db copy";

pub struct Args {
    /// SQLite database file to copy.
    pub source: Option<String>,
    /// PostgreSQL database to dump with pg_dump.
    pub pg: Option<String>,
    pub host: Option<String>,
    pub port: Option<String>,
    pub user: Option<String>,
    pub reason: String,
}

pub fn run(ctx: &Ctx, args: Args) -> Result<()> {
    let style = &ctx.style;
    let db_dir = ctx.vault.state_dir(vault::State::Db);
    std::fs::create_dir_all(&db_dir)
        .map_err(|e| Error::io(format!("creating {}", db_dir.display()), e))?;

    let (slug, ext, original_label, sqlite_source) = match (&args.source, &args.pg) {
        (Some(_), Some(_)) => {
            return Err(Error::env(
                "give a SQLite file OR --pg <database>, not both",
            ));
        }
        (None, None) => {
            return Err(Error::env("give a SQLite file path or --pg <database>"));
        }
        (Some(source), None) => {
            let canonical = validate_sqlite_source(ctx, source)?;
            let stem = canonical
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "db".to_string());
            (
                vault::slugify(&stem, "db"),
                "db",
                canonical.display().to_string(),
                // The validated path is the one copied (M4): resolving the
                // operator's string a second time could name a different
                // file than the one the location laws just approved.
                Some(canonical),
            )
        }
        (None, Some(pg)) => {
            check_pg_name(pg, "database")?;
            if let Some(host) = &args.host {
                check_pg_host(host)?;
            }
            if let Some(user) = &args.user {
                check_pg_name(user, "user")?;
            }
            if let Some(port) = &args.port
                && port.parse::<u16>().is_err()
            {
                return Err(Error::env(format!(
                    "--port expects a number (got {port:?})"
                )));
            }
            (vault::slugify(pg, "pg"), "dump", pg_label(&args, pg), None)
        }
    };

    let date = timefmt::fmt_date_utc(timefmt::now_unix());
    // Unguessable staging name, as in movefs: ownership is established by
    // creating the path, never by deleting whatever sits at a predictable
    // name (the R4 lesson). Nothing is removed before the copy.
    let staging = db_dir.join(format!(
        ".{slug}{STAGING_MARKER}{}-{}",
        std::process::id(),
        crate::movefs::staging_nonce()
    ));

    // ---- Phase 1 (validation) is above; phase 2: the copy, alone ---------
    let copied = match &sqlite_source {
        Some(canonical) => copy_sqlite(canonical, &staging),
        None => copy_pg(&args, &staging),
    };
    let (bytes, proof) = match copied {
        Ok(v) => v,
        Err(e) => {
            // Our staging file, at our unguessable name: take it with us.
            remove_staging(&staging);
            return Err(e);
        }
    };

    // Publish: claim the first free sequenced name by rename.
    let mut dest: Option<PathBuf> = None;
    for seq in 1..=99_u32 {
        let candidate = db_dir.join(format!("{date}_{slug}_{seq:02}.{ext}"));
        match fsident::rename_noreplace(&staging, &candidate) {
            Ok((fsident::RenameOutcome::Renamed, _)) => {
                dest = Some(candidate);
                break;
            }
            Ok((fsident::RenameOutcome::Occupied, _)) => continue,
            Ok((fsident::RenameOutcome::CrossDevice, _)) => {
                remove_staging(&staging);
                return Err(Error::env(
                    "staging and destination are on different filesystems inside db/ — refusing",
                ));
            }
            Err(e) => {
                // Unpublished: a staging file left here would be an
                // unverifiable orphan, so it leaves with the failure.
                remove_staging(&staging);
                return Err(Error::io(
                    format!("publishing the copy as {}", candidate.display()),
                    e,
                ));
            }
        }
    }
    let Some(dest) = dest else {
        remove_staging(&staging);
        return Err(Error::env(format!(
            "all 99 destination names for {date}_{slug} are taken in {}",
            db_dir.display()
        )));
    };

    // ---- Phase 3: record --------------------------------------------------
    let dest_name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    detail(style, "source", &original_label);
    detail(style, "copied to", &dest.display().to_string());
    detail(style, "size", &timefmt::fmt_size(bytes));
    detail(style, "verified", &proof);
    // The backup is published and verified; an INDEX failure must not
    // fail the copy. It does lose the provenance row, so say so plainly.
    if let Err(e) = index::append(
        &ctx.vault,
        &index::Entry {
            date: date.clone(),
            item: dest_name.clone(),
            // Encoded like every other INDEX writer (put): a newline in a
            // file name or a reason must not forge a second row.
            original_path: crate::manifest::encode_field(&original_label),
            by: crate::manifest::encode_field(&ctx.identity),
            status: format!(
                "{DB_COPY_MARKER}{INDEX_SEP}{}",
                crate::manifest::encode_field(args.reason.trim())
            ),
        },
    ) {
        eprintln!(
            "warning: INDEX.md was not updated for {dest_name}: {e} — the backup is published and verified, but its provenance row is missing; the manifests and INDEX.md remain separate records"
        );
    }
    Ok(())
}

fn remove_staging(staging: &Path) {
    if let Ok((parent, name)) = fsident::open_parent(staging) {
        let _ = fsident::remove_at(&parent, &name);
    }
}

fn validate_sqlite_source(ctx: &Ctx, source: &str) -> Result<PathBuf> {
    let raw = Path::new(source);
    let abs = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| Error::io("reading the current directory", e))?
            .join(raw)
    };
    let meta = std::fs::symlink_metadata(&abs)
        .map_err(|e| Error::io(format!("returning to {}", abs.display()), e))?;
    if meta.file_type().is_symlink() {
        return Err(Error::refused(laws::NO_SYMLINKS, &abs));
    }
    if !meta.is_file() {
        return Err(Error::env(format!(
            "{} is not a regular file — qshelf db copies files, it does not dump directories",
            abs.display()
        )));
    }
    let canonical = crate::platform::canonicalize(&abs)
        .map_err(|e| Error::io(format!("resolving {}", abs.display()), e))?;
    validate::refuse_forbidden_locations(&canonical, &ctx.vault)?;
    let mut header = [0u8; 16];
    std::fs::File::open(&canonical)
        .and_then(|mut f| f.read_exact(&mut header))
        .map_err(|e| Error::io(format!("reading the header of {}", canonical.display()), e))?;
    if &header != b"SQLite format 3\0" {
        return Err(Error::env(format!(
            "{} is not a SQLite database (header mismatch) — for PostgreSQL use --pg <database>",
            canonical.display()
        )));
    }
    Ok(canonical)
}

fn check_pg_name(value: &str, what: &str) -> Result<()> {
    let clean = !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if clean {
        Ok(())
    } else {
        Err(Error::env(format!(
            "invalid {what} name {value:?} — expected letters, digits, '_', '-', '.' (never a leading '-')"
        )))
    }
}

/// `--host` takes what libpq's `host` takes, minus what could be read as
/// an option: a host name, an IP address (IPv6 included, written bare as
/// `pg_dump` expects it), or an absolute Unix-socket directory. A relative
/// path is refused — libpq would read it as a host name and fail far from
/// the typo.
fn check_pg_host(value: &str) -> Result<()> {
    let ok = if value.starts_with('/') {
        value.len() <= 4096
            && !value.chars().any(char::is_control)
            && std::path::Path::new(value).is_dir()
    } else if value.parse::<std::net::Ipv6Addr>().is_ok() {
        true
    } else {
        check_pg_name(value, "host").is_ok()
    };
    if ok {
        Ok(())
    } else {
        Err(Error::env(format!(
            "invalid host {value:?} — expected a host name, an IPv4/IPv6 address, or an existing absolute socket directory (never a leading '-')"
        )))
    }
}

/// What the INDEX row records as the source of a dump: the database AND
/// the server it came from (M3). An unrecorded host made two `testdb`
/// dumps from two servers indistinguishable. Host and port fall back to
/// the libpq environment pg_dump itself reads (names only — `PGHOST` and
/// `PGPORT` are not credentials), then to "default".
fn pg_label(args: &Args, pg: &str) -> String {
    let from_env = |var: &str| std::env::var(var).ok().filter(|v| !v.trim().is_empty());
    let host = args
        .host
        .clone()
        .or_else(|| from_env("PGHOST"))
        .unwrap_or_else(|| "default".to_string());
    let port = args
        .port
        .clone()
        .or_else(|| from_env("PGPORT"))
        .unwrap_or_else(|| "default".to_string());
    format!("postgres:{pg} (host {host}, port {port})")
}

/// Per-table row counts, plus the virtual tables that could not be
/// counted because this build lacks their module (M6). A database written
/// by an app with an extension (FTS, R-tree, a custom module) is still a
/// database worth copying: the Backup API copies its pages regardless, and
/// only the count — our verification — cannot read that one table.
#[derive(Debug, PartialEq, Eq)]
struct Counts {
    tables: BTreeMap<String, i64>,
    skipped_virtual: Vec<String>,
}

fn table_counts(conn: &Connection) -> std::result::Result<Counts, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT name, COALESCE(sql, '') FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let tables: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut counts = Counts {
        tables: BTreeMap::new(),
        skipped_virtual: Vec::new(),
    };
    for (name, sql) in tables {
        let quoted = format!("\"{}\"", name.replace('"', "\"\""));
        match conn.query_row(&format!("SELECT COUNT(*) FROM {quoted}"), [], |r| {
            r.get::<_, i64>(0)
        }) {
            Ok(n) => {
                counts.tables.insert(name, n);
            }
            Err(e) if is_virtual(&sql) && is_missing_module(&e) => {
                counts.skipped_virtual.push(name);
            }
            Err(e) => return Err(e),
        }
    }
    Ok(counts)
}

fn is_virtual(create_sql: &str) -> bool {
    create_sql
        .trim_start()
        .get(..20)
        .is_some_and(|head| head.eq_ignore_ascii_case("CREATE VIRTUAL TABLE"))
}

fn is_missing_module(e: &rusqlite::Error) -> bool {
    e.to_string().contains("no such module")
}

fn integrity_ok(conn: &Connection) -> bool {
    let Ok(mut stmt) = conn.prepare("PRAGMA integrity_check") else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return false;
    };
    let mut any = false;
    for row in rows.flatten() {
        any = true;
        if row != "ok" {
            return false;
        }
    }
    any
}

/// Copy `canonical` (already validated by `validate_sqlite_source`) into
/// `staging` and verify it.
///
/// The source row counts and the backup come from ONE read snapshot on ONE
/// connection (I5): a read transaction is opened, the counts taken inside
/// it, and the Online Backup API run from the same connection — which uses
/// that open transaction instead of starting its own — before the
/// transaction ends. Counting first and backing up afterwards compared a
/// copy of time T1 with counts of time T0, so any live writer made the
/// verification fail (or, worse, could make two different states agree).
fn copy_sqlite(canonical: &Path, staging: &Path) -> Result<(u64, String)> {
    let src_conn = Connection::open_with_flags(
        canonical,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|e| Error::env(format!("opening {} read-only: {e}", canonical.display())))?;
    let reading = |e: rusqlite::Error| Error::env(format!("reading {}: {e}", canonical.display()));
    src_conn.execute_batch("BEGIN DEFERRED").map_err(reading)?;
    let src_counts = table_counts(&src_conn).map_err(reading)?;
    {
        let mut dst_conn = Connection::open(staging)
            .map_err(|e| Error::env(format!("creating the staging copy: {e}")))?;
        let backup = Backup::new(&src_conn, &mut dst_conn).map_err(|e| {
            Error::env(format!(
                "starting the backup of {}: {e}",
                canonical.display()
            ))
        })?;
        backup
            .run_to_completion(64, Duration::from_millis(1), None)
            .map_err(|e| Error::env(format!("backing up {}: {e}", canonical.display())))?;
        drop(backup);
        dst_conn
            .execute_batch("PRAGMA journal_mode=DELETE;")
            .map_err(|e| Error::env(format!("settling the staging copy: {e}")))?;
    }
    // The snapshot has served both the counts and the copy; release it.
    src_conn.execute_batch("COMMIT").map_err(reading)?;
    drop(src_conn);

    // Verify the staging file before it may be published under a final name.
    let verify = (|| -> std::result::Result<(u64, Counts), String> {
        let conn = Connection::open_with_flags(staging, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| e.to_string())?;
        if !integrity_ok(&conn) {
            return Err("integrity_check did not return ok".to_string());
        }
        let counts = table_counts(&conn).map_err(|e| e.to_string())?;
        let bytes = std::fs::metadata(staging).map_err(|e| e.to_string())?.len();
        Ok((bytes, counts))
    })();
    match verify {
        Ok((bytes, dst_counts)) if dst_counts == src_counts => {
            let rows: i64 = dst_counts.tables.values().sum();
            let mut proof = format!(
                "integrity ok · {} table(s), {rows} row(s) match the source",
                dst_counts.tables.len()
            );
            if !dst_counts.skipped_virtual.is_empty() {
                let names = dst_counts.skipped_virtual.join(", ");
                eprintln!(
                    "warning: virtual table(s) {names} not counted — this qshelf lacks their module; their pages were copied but their rows could not be verified"
                );
                proof.push_str(&format!(
                    " · {} virtual table(s) not counted ({names})",
                    dst_counts.skipped_virtual.len()
                ));
            }
            Ok((bytes, proof))
        }
        Ok((_, _)) => {
            remove_staging(staging);
            Err(Error::env(format!(
                "the copy of {} did not verify (table row counts differ from the source) — nothing was published",
                canonical.display()
            )))
        }
        Err(problem) => {
            remove_staging(staging);
            Err(Error::env(format!(
                "the copy of {} did not verify ({problem}) — nothing was published",
                canonical.display()
            )))
        }
    }
}

/// The exact argv handed to `pg_dump`. Kept separate so its shape is one
/// reviewable list:
///
/// - `--format=custom`: the archive `pg_restore` can list and restore
///   selectively.
/// - `--no-password`: never prompt. qshelf runs in lanes with no terminal
///   to answer on, so a missing credential must fail fast rather than
///   hang. Credentials come from libpq's own channels (`PGPASSWORD`,
///   `~/.pgpass`, a service file) and never ride in argv.
/// - No `--no-owner`/`--no-privileges` (M2): this is a safety copy, and a
///   copy without its GRANTs and ownership is not the database that was
///   there. Restore-time flags can still drop them if wanted.
fn pg_dump_argv(args: &Args, staging: &Path) -> Vec<String> {
    let pg = args.pg.as_deref().unwrap_or_default();
    let mut argv = vec![
        "--format=custom".to_string(),
        "--no-password".to_string(),
        format!("--file={}", staging.display()),
        format!("--dbname={pg}"),
    ];
    if let Some(host) = &args.host {
        argv.push(format!("--host={host}"));
    }
    if let Some(port) = &args.port {
        argv.push(format!("--port={port}"));
    }
    if let Some(user) = &args.user {
        argv.push(format!("--username={user}"));
    }
    argv
}

fn copy_pg(args: &Args, staging: &Path) -> Result<(u64, String)> {
    let pg = args.pg.as_deref().unwrap_or_default();
    let mut cmd = std::process::Command::new("pg_dump");
    cmd.args(pg_dump_argv(args, staging));
    cmd.stderr(std::process::Stdio::piped());
    let output = cmd.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::env(
                "pg_dump not found on PATH — install the PostgreSQL client tools to use --pg",
            )
        } else {
            Error::io("running pg_dump", e)
        }
    })?;
    if !output.status.success() {
        remove_staging(staging);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(3).collect();
        let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        return Err(Error::env(format!(
            "pg_dump failed for database {pg} (exit {}):\n{tail}",
            output.status.code().unwrap_or(-1)
        )));
    }
    let bytes = std::fs::metadata(staging)
        .map_err(|e| Error::io(format!("stat-ing the dump at {}", staging.display()), e))?
        .len();
    if bytes == 0 {
        remove_staging(staging);
        return Err(Error::env(format!(
            "pg_dump produced an empty file for database {pg} — nothing was published"
        )));
    }
    // Verify with pg_restore --list when the tool is present.
    let proof = match std::process::Command::new("pg_restore")
        .args(["--list", &staging.to_string_lossy()])
        .output()
    {
        Ok(list) if list.status.success() && !list.stdout.is_empty() => {
            "pg_dump custom format · pg_restore --list ok".to_string()
        }
        Ok(_) => {
            remove_staging(staging);
            return Err(Error::env(format!(
                "pg_restore could not list the dump for {pg} — nothing was published"
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            "pg_dump custom format · unverified (pg_restore not on PATH)".to_string()
        }
        Err(e) => {
            remove_staging(staging);
            return Err(Error::io("running pg_restore --list", e));
        }
    };
    Ok((bytes, proof))
}

// ---- The db/ lister: copies are files, not item directories --------------

/// One published copy in `db/`: a regular file `qshelf db` renamed into
/// place. Hand-quarantined databases (`db/<item>/payload/`, the
/// QUARANTINE.md §3 procedure) are item directories and are listed by
/// `Vault::items_in` instead.
#[derive(Debug, Clone)]
pub struct DbCopy {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub modified_unix: Option<i64>,
}

/// What `db/` holds besides item directories.
#[derive(Debug, Default)]
pub struct DbListing {
    /// Published copies, sorted by name (date first).
    pub copies: Vec<DbCopy>,
    /// Staging files a `qshelf db` left behind when it was killed
    /// mid-copy (M5). Never a copy — unverified, unpublished, and with no
    /// INDEX row by design — so they are excluded from copies and from
    /// drift, and named separately so the operator can remove them.
    pub staging_leftovers: Vec<String>,
}

/// Every copy and staging leftover in `db/`. Hidden files that are not
/// qshelf staging files are neither: qshelf never publishes a dot-name.
pub fn list_copies(vault: &crate::vault::Vault) -> Result<DbListing> {
    let dir = vault.state_dir(vault::State::Db);
    let mut listing = DbListing::default();
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(listing),
        Err(e) => return Err(Error::io(format!("reading {}", dir.display()), e)),
    };
    for entry in entries {
        let entry =
            entry.map_err(|e| Error::io(format!("reading an entry of {}", dir.display()), e))?;
        // `symlink_metadata`: a symlink planted in db/ is not a copy.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            if is_staging_name(&name) {
                listing.staging_leftovers.push(name);
            }
            continue;
        }
        listing.copies.push(DbCopy {
            modified_unix: meta.modified().ok().map(timefmt::to_unix),
            bytes: crate::cmd::size::usage(&entry.path()).bytes,
            path: entry.path(),
            name,
        });
    }
    listing.copies.sort_by(|a, b| a.name.cmp(&b.name));
    listing.staging_leftovers.sort();
    Ok(listing)
}

/// `.{slug}.tmp-{pid}-{nonce}` — the name `run` stages under.
fn is_staging_name(name: &str) -> bool {
    name.starts_with('.') && name.contains(STAGING_MARKER)
}

/// What a copy's INDEX row says about it (the provenance lives only there).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    pub date: String,
    pub source: String,
    pub by: String,
    pub reason: String,
}

/// The provenance of copy `name`, from INDEX.md rows as `index::rows`
/// returns them. Row shape: `date · name · source · by · db copy · reason`;
/// `None` when no row names the copy, or the row is not a db-copy row.
/// Fields are shown as recorded (encoded), never decoded into control
/// characters.
pub fn provenance_of(rows: &[String], name: &str) -> Option<Provenance> {
    rows.iter().find_map(|row| {
        let cells: Vec<&str> = row.split(INDEX_SEP).collect();
        if cells.len() < 6 || cells[1].trim() != name {
            return None;
        }
        // The marker cell sits after source and by; the source is the
        // only cell that may legitimately contain the separator, so
        // anchor on the FIRST marker cell after it.
        let marker = cells.iter().skip(3).position(|c| *c == DB_COPY_MARKER)? + 3;
        Some(Provenance {
            date: cells[0].trim().to_string(),
            source: cells[2..marker - 1].join(INDEX_SEP),
            by: cells[marker - 1].to_string(),
            reason: cells[marker + 1..].join(INDEX_SEP),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provenance_reads_a_db_copy_row_and_ignores_others() {
        let rows = vec![
            "2026-12-10 · 2026-12-10_x_t_01 · /a · lane · inbox".to_string(),
            "2026-12-10 · 2026-12-10_app_01.db · /w/a · b.db · lane · db copy · why · really"
                .to_string(),
        ];
        let p = provenance_of(&rows, "2026-12-10_app_01.db").unwrap();
        assert_eq!(p.source, "/w/a · b.db");
        assert_eq!(p.by, "lane");
        assert_eq!(p.reason, "why · really");
        assert_eq!(provenance_of(&rows, "2026-12-10_x_t_01"), None);
        assert_eq!(provenance_of(&rows, "missing"), None);
    }

    #[test]
    fn staging_names_are_recognised_and_copies_are_not() {
        assert!(is_staging_name(".app.tmp-4242-deadbeef"));
        assert!(!is_staging_name("2026-12-10_app_01.db"));
        assert!(!is_staging_name(".DS_Store"));
    }

    #[test]
    fn hosts_accept_names_ips_and_socket_dirs_and_refuse_options() {
        assert!(check_pg_host("db.internal").is_ok());
        assert!(check_pg_host("10.0.0.5").is_ok());
        assert!(check_pg_host("::1").is_ok());
        assert!(check_pg_host("fe80::1").is_ok());
        assert!(check_pg_host("/").is_ok(), "an existing absolute directory");
        assert!(check_pg_host("-h").is_err());
        assert!(check_pg_host("relative/dir").is_err());
        assert!(check_pg_host("/definitely/not/a/real/socket/dir").is_err());
        assert!(check_pg_host("a b").is_err());
    }

    #[test]
    fn virtual_tables_are_recognised_from_their_create_sql() {
        assert!(is_virtual("CREATE VIRTUAL TABLE t USING fts5(x)"));
        assert!(is_virtual("  create virtual table t using rtree(id, a, b)"));
        assert!(!is_virtual("CREATE TABLE t (x)"));
        assert!(!is_virtual(""));
    }
}
