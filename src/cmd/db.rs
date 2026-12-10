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

    let (slug, ext, original_label) = match (&args.source, &args.pg) {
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
            )
        }
        (None, Some(pg)) => {
            check_pg_name(pg, "database")?;
            if let Some(host) = &args.host {
                check_pg_name(host, "host")?;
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
            (vault::slugify(pg, "pg"), "dump", format!("postgres:{pg}"))
        }
    };

    let date = timefmt::fmt_date_utc(timefmt::now_unix());
    // Unguessable staging name, as in movefs: ownership is established by
    // creating the path, never by deleting whatever sits at a predictable
    // name (the R4 lesson). Nothing is removed before the copy.
    let staging = db_dir.join(format!(
        ".{slug}.tmp-{}-{}",
        std::process::id(),
        crate::movefs::staging_nonce()
    ));

    // ---- Phase 1 (validation) is above; phase 2: the copy, alone ---------
    let copied = match (&args.source, &args.pg) {
        (Some(source), None) => copy_sqlite(source, &staging),
        _ => copy_pg(&args, &staging),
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
                return Err(Error::env(
                    "staging and destination are on different filesystems inside db/ — refusing",
                ));
            }
            Err(e) => {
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
            original_path: original_label,
            by: crate::manifest::encode_field(&ctx.identity),
            status: format!("db copy · {}", args.reason.trim()),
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

fn table_counts(conn: &Connection) -> std::result::Result<BTreeMap<String, i64>, rusqlite::Error> {
    let mut stmt =
        conn.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
    let names: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut counts = BTreeMap::new();
    for name in names {
        let quoted = format!("\"{}\"", name.replace('"', "\"\""));
        let n: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM {quoted}"), [], |r| r.get(0))?;
        counts.insert(name, n);
    }
    Ok(counts)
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

fn copy_sqlite(source: &str, staging: &Path) -> Result<(u64, String)> {
    let canonical = crate::platform::canonicalize(std::path::Path::new(source))
        .map_err(|e| Error::io(format!("resolving {source}"), e))?;
    let src_conn = Connection::open_with_flags(&canonical, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| Error::env(format!("opening {} read-only: {e}", canonical.display())))?;
    let src_counts = table_counts(&src_conn)
        .map_err(|e| Error::env(format!("reading {}: {e}", canonical.display())))?;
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
    // Verify the staging file before it may be published under a final name.
    let verify = (|| -> std::result::Result<(u64, BTreeMap<String, i64>), String> {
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
            let rows: i64 = dst_counts.values().sum();
            Ok((
                bytes,
                format!(
                    "integrity ok · {} table(s), {rows} row(s) match the source",
                    dst_counts.len()
                ),
            ))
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

fn copy_pg(args: &Args, staging: &Path) -> Result<(u64, String)> {
    let pg = args.pg.as_deref().unwrap_or_default();
    let mut cmd = std::process::Command::new("pg_dump");
    cmd.args([
        "--format=custom",
        "--no-owner",
        "--no-privileges",
        &format!("--file={}", staging.display()),
        &format!("--dbname={pg}"),
    ]);
    if let Some(host) = &args.host {
        cmd.arg(format!("--host={host}"));
    }
    if let Some(port) = &args.port {
        cmd.arg(format!("--port={port}"));
    }
    if let Some(user) = &args.user {
        cmd.arg(format!("--username={user}"));
    }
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
            return Err(Error::env(format!(
                "pg_restore could not list the dump for {pg} — nothing was published"
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            "pg_dump custom format · unverified (pg_restore not on PATH)".to_string()
        }
        Err(e) => {
            return Err(Error::io("running pg_restore --list", e));
        }
    };
    Ok((bytes, proof))
}
