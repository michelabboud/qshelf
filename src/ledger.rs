//! `ledger.db` — the derived record.
//!
//! **The markdown is the truth. This is a build artifact.** (ADR 0004.)
//!
//! `MANIFEST.md` and `INDEX.md` remain exactly what they were: the documents an
//! operator can read with `cat` in the worst hour, on a machine with no tools.
//! This SQLite database exists beside them so that "what did we quarantine from
//! that repo last month, and how much of it is still held?" is a query rather
//! than a directory walk.
//!
//! Three rules follow from being derived, and they are what keep this from
//! quietly becoming load-bearing:
//!
//! 1. **No verb reads it to decide anything.** `restore` and `close` read
//!    manifests. If this file disagreed with a manifest, the manifest wins and
//!    the database is wrong by definition.
//! 2. **A write failure never fails an operation.** Errors are reported loudly
//!    and the exit code is untouched — losing the index costs nothing.
//! 3. **It is fully reconstructible.** `qshelf reindex` deletes it and rebuilds
//!    every row from the manifests on disk. If that were ever untrue, some
//!    fact would live only here, and the first rule would already be broken.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};

use crate::error::{Error, Result};
use crate::manifest::Manifest;
use crate::vault::{State, Vault};

/// Schema version, mirrored into SQLite's `user_version`.
///
/// Bump this whenever [`DDL`] changes — the fingerprint test below fails until
/// you do, which is the point: a schema that drifts without a version is a
/// schema nobody can migrate.
pub const SCHEMA_VERSION: i64 = 3;

/// File name inside the vault root.
pub const FILE_NAME: &str = "ledger.db";

/// The whole schema, as one string, so it can be fingerprinted.
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS items (
    item           TEXT PRIMARY KEY NOT NULL,
    state          TEXT NOT NULL,
    original_path  TEXT NOT NULL,
    size           INTEGER NOT NULL,
    sha256         TEXT NOT NULL,
    reason         TEXT NOT NULL,
    by_whom        TEXT NOT NULL,
    quarantined_at TEXT NOT NULL,
    mtime          TEXT NOT NULL,
    outcome        TEXT NOT NULL,
    task           TEXT NOT NULL,
    system         TEXT NOT NULL,
    entry_count    INTEGER NOT NULL,
    manifest_path  TEXT NOT NULL,
    manifest_mtime_ns INTEGER NOT NULL DEFAULT 0,
    manifest_size  INTEGER NOT NULL DEFAULT 0,
    manifest_ino   INTEGER NOT NULL DEFAULT 0,
    manifest_ctime_ns INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS items_by_state ON items (state);
CREATE INDEX IF NOT EXISTS items_by_original_path ON items (original_path);
CREATE INDEX IF NOT EXISTS items_by_quarantined_at ON items (quarantined_at);
";

/// One row: everything a manifest says, flattened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub item: String,
    pub state: String,
    pub original_path: String,
    pub size: i64,
    pub sha256: String,
    pub reason: String,
    pub by_whom: String,
    pub quarantined_at: String,
    pub mtime: String,
    pub outcome: String,
    pub task: String,
    pub system: String,
    pub entry_count: i64,
    pub manifest_path: String,
    /// Stat fingerprint of the manifest this row was built from, so
    /// `reindex` can keep rows whose manifests have not changed since
    /// they were read (incremental rebuild). Taken BEFORE the manifest
    /// is read: a manifest changed mid-read then mismatches the stat on
    /// the next reindex and is refreshed, never stale-kept. The inode
    /// and ctime are in the fingerprint because `(mtime, size)` alone
    /// stale-keeps a same-size edit whose mtime was preserved
    /// (`cp -p`, `touch -r`) — ctime cannot be wound back, and an
    /// atomic replace (an outcome rename) always lands on a new inode.
    pub manifest_mtime_ns: i64,
    pub manifest_size: i64,
    pub manifest_ino: i64,
    pub manifest_ctime_ns: i64,
}

/// The stat fingerprint of one manifest file. All-zero when the file
/// cannot be stated, which simply never matches a kept row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ManifestStat {
    pub mtime_ns: i64,
    pub size: i64,
    pub ino: i64,
    pub ctime_ns: i64,
}

pub fn manifest_stat(path: &Path) -> ManifestStat {
    let (ino, ctime_ns) = crate::platform::stat_identity(path);
    match std::fs::metadata(path) {
        Ok(meta) => {
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
                .unwrap_or(0);
            ManifestStat {
                mtime_ns,
                size: meta.len() as i64,
                ino: ino as i64,
                ctime_ns,
            }
        }
        Err(_) => ManifestStat::default(),
    }
}

impl Row {
    /// Same column order for upsert and compare-and-delete. All columns
    /// are non-null, so ordinary SQLite equality compares the entire row.
    fn bindings(&self) -> [&dyn rusqlite::ToSql; 18] {
        [
            &self.item,
            &self.state,
            &self.original_path,
            &self.size,
            &self.sha256,
            &self.reason,
            &self.by_whom,
            &self.quarantined_at,
            &self.mtime,
            &self.outcome,
            &self.task,
            &self.system,
            &self.entry_count,
            &self.manifest_path,
            &self.manifest_mtime_ns,
            &self.manifest_size,
            &self.manifest_ino,
            &self.manifest_ctime_ns,
        ]
    }

    /// Build a row from an item's manifest. The manifest is the input, always —
    /// never the other way round.
    pub fn from_manifest(item_name: &str, state: State, manifest: &Manifest, path: &Path) -> Row {
        let stat = manifest_stat(path);
        Row::from_manifest_stat(item_name, state, manifest, path, stat)
    }

    /// Like [`Row::from_manifest`] with a stat fingerprint taken by the
    /// caller BEFORE reading the manifest (incremental reindex).
    pub fn from_manifest_stat(
        item_name: &str,
        state: State,
        manifest: &Manifest,
        path: &Path,
        stat: ManifestStat,
    ) -> Row {
        Row {
            item: item_name.to_string(),
            state: state.dir_name().to_string(),
            original_path: manifest.original_path.clone(),
            size: manifest.size as i64,
            sha256: manifest.sha256.clone(),
            reason: manifest.reason.clone(),
            by_whom: manifest.by.clone(),
            quarantined_at: manifest.when.clone(),
            mtime: manifest.mtime.clone(),
            outcome: manifest.outcome.clone(),
            task: manifest.task.clone(),
            system: manifest.system.clone(),
            entry_count: manifest.entries.len() as i64,
            manifest_path: path.display().to_string(),
            manifest_mtime_ns: stat.mtime_ns,
            manifest_size: stat.size,
            manifest_ino: stat.ino,
            manifest_ctime_ns: stat.ctime_ns,
        }
    }
}

/// What [`Ledger::schema_state`] found at a ledger path.
pub enum SchemaState {
    /// No file there.
    Missing,
    /// A readable ledger at this schema version.
    Version(i64),
    /// Present but not readable as SQLite (corrupt/truncated): the one
    /// case where replacing the derived file is the repair.
    Damaged(String),
    /// Another process holds the database: replacing it would unlink a
    /// live ledger under its writer. Report and retry, never replace.
    Busy(String),
    /// It could not be read for a reason that is not the file's content —
    /// permission denied, an I/O error, a full disk. Never a reason to
    /// replace it (F9): report it and let the operator fix the cause.
    Unreadable(String),
}

fn classify_schema_error(e: rusqlite::Error) -> SchemaState {
    use rusqlite::ffi::ErrorCode;
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
            SchemaState::Busy(e.to_string())
        }
        // F9: only "this is not SQLite" and "this SQLite is corrupt" mean
        // the file itself is the problem. Permission, I/O, a full disk or a
        // file that cannot be opened say nothing about the file's bytes, and
        // deleting a ledger because the disk is full is not a repair.
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => {
            SchemaState::Damaged(e.to_string())
        }
        _ => SchemaState::Unreadable(e.to_string()),
    }
}

/// The files SQLite keeps beside a database: its rollback journal and, in
/// WAL mode, the write-ahead log and shared-memory index. Derived like the
/// ledger itself; they go when it goes, or a stale journal would be
/// replayed into the rebuilt database.
pub fn sidecar_paths(db: &Path) -> [PathBuf; 3] {
    let with = |suffix: &str| {
        let mut name = db.as_os_str().to_os_string();
        name.push(suffix);
        PathBuf::from(name)
    };
    [with("-journal"), with("-wal"), with("-shm")]
}

/// Filters for [`Ledger::search`]. Every field optional; set fields AND
/// together. Dates are `YYYY-MM-DD` bounds on `quarantined_at`.
#[derive(Debug, Clone, Default)]
pub struct SearchFilter {
    pub system: Option<String>,
    pub task: Option<String>,
    pub state: Option<String>,
    pub outcome: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
}

fn row_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        item: row.get(0)?,
        state: row.get(1)?,
        original_path: row.get(2)?,
        size: row.get(3)?,
        sha256: row.get(4)?,
        reason: row.get(5)?,
        by_whom: row.get(6)?,
        quarantined_at: row.get(7)?,
        mtime: row.get(8)?,
        outcome: row.get(9)?,
        task: row.get(10)?,
        system: row.get(11)?,
        entry_count: row.get(12)?,
        manifest_path: row.get(13)?,
        manifest_mtime_ns: row.get(14)?,
        manifest_size: row.get(15)?,
        manifest_ino: row.get(16)?,
        manifest_ctime_ns: row.get(17)?,
    })
}

pub struct Ledger {
    connection: Connection,
    path: PathBuf,
}

impl Ledger {
    /// Open (creating if absent) and bring the schema up to date.
    pub fn open(vault_root: &Path) -> Result<Ledger> {
        let path = vault_root.join(FILE_NAME);
        let connection = Connection::open(&path).map_err(|e| sql_error("opening", &path, e))?;
        let ledger = Ledger { connection, path };
        ledger.ensure_schema()?;
        ledger.restrict()?;
        Ok(ledger)
    }

    /// Open strictly read-only: no schema creation, no tightening, no
    /// file creation. For surfaces that must inspect without altering
    /// (`doctor`). A missing file is an error the caller phrases.
    pub fn open_readonly(vault_root: &Path) -> Result<Ledger> {
        let path = vault_root.join(FILE_NAME);
        let connection =
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|e| sql_error("opening read-only", &path, e))?;
        Ok(Ledger { connection, path })
    }

    /// The `user_version` stored in a ledger file, read without opening it
    /// for mutation. `None` when the file is absent or unreadable as SQLite.
    pub fn schema_version_of(path: &Path) -> Option<i64> {
        match Ledger::schema_state(path) {
            SchemaState::Version(v) => Some(v),
            _ => None,
        }
    }

    /// What a ledger file at `path` actually is, distinguishing the two
    /// failures `schema_version_of` used to collapse into one `None`:
    /// a BUSY database (another process holds it — replacing it would
    /// unlink a live database out from under a writer) versus a DAMAGED
    /// one (not SQLite, truncated — safe to replace). Repair paths must
    /// never treat the first as the second.
    pub fn schema_state(path: &Path) -> SchemaState {
        if !path.exists() {
            return SchemaState::Missing;
        }
        let connection =
            match Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) {
                Ok(c) => c,
                Err(e) => return classify_schema_error(e),
            };
        match connection.query_row("PRAGMA user_version", [], |row| row.get(0)) {
            Ok(v) => SchemaState::Version(v),
            Err(e) => classify_schema_error(e),
        }
    }

    /// Whether every row agrees with the manifest on disk: same item
    /// names, same states, same manifest paths, same stat fingerprints.
    /// This is the honest "in step" test — a count match alone certifies
    /// stale rows whenever an item changed state (or a vault was
    /// renamed) without its row following.
    pub fn matches_disk(&self, vault: &Vault) -> Result<bool> {
        let rows = self.all()?;
        let mut disk: std::collections::HashMap<String, (String, ManifestStat, String)> =
            std::collections::HashMap::new();
        for state in crate::vault::State::ALL {
            for item in vault.items_in(state)? {
                let (key, manifest_path) = item.index_source();
                if manifest_path.exists() {
                    if disk.contains_key(&key) {
                        return Ok(false);
                    }
                    disk.insert(
                        key,
                        (
                            state.dir_name().to_string(),
                            manifest_stat(&manifest_path),
                            manifest_path.display().to_string(),
                        ),
                    );
                }
            }
        }
        if rows.len() != disk.len() {
            return Ok(false);
        }
        Ok(rows.iter().all(|row| {
            disk.get(&row.item).is_some_and(|(state, stat, path)| {
                row.state == *state
                    && row.manifest_path == *path
                    && row.manifest_mtime_ns == stat.mtime_ns
                    && row.manifest_size == stat.size
                    && row.manifest_ino == stat.ino
                    && row.manifest_ctime_ns == stat.ctime_ns
            })
        }))
    }

    /// In-memory, for tests and for a dry query.
    pub fn in_memory() -> Result<Ledger> {
        let connection = Connection::open_in_memory()
            .map_err(|e| sql_error("opening", Path::new(":memory:"), e))?;
        let ledger = Ledger {
            connection,
            path: PathBuf::from(":memory:"),
        };
        ledger.ensure_schema()?;
        Ok(ledger)
    }

    fn ensure_schema(&self) -> Result<()> {
        // Two lanes quarantining at once BOTH used to read user_version = 0 and
        // BOTH run the DDL; the loser failed with "table items already exists"
        // and its row was silently dropped. Measured: 12 concurrent puts, 12
        // items on disk, 7 rows in the index. Nothing was lost — the index is
        // derived — but the index is supposed to be right.
        //
        // `busy_timeout` makes a lane wait rather than fail when another holds
        // the write lock, and the create runs inside an IMMEDIATE transaction
        // so the check and the create are one act.
        self.connection
            .busy_timeout(std::time::Duration::from_secs(10))
            .map_err(|e| sql_error("setting a busy timeout on", &self.path, e))?;

        let version: i64 = self
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| sql_error("reading user_version of", &self.path, e))?;

        match version {
            0 => {
                self.connection
                    .execute_batch("BEGIN IMMEDIATE")
                    .map_err(|e| sql_error("beginning a schema transaction on", &self.path, e))?;
                // Re-read INSIDE the transaction: another lane may have created
                // everything between our read above and this lock.
                let inside: i64 = self
                    .connection
                    .query_row("PRAGMA user_version", [], |row| row.get(0))
                    .map_err(|e| sql_error("reading user_version of", &self.path, e))?;
                // R11: only a KNOWN version is accepted. The old `inside != 0`
                // treated any nonzero value as "another lane created it",
                // including a version from a qshelf that does not exist yet.
                let result = if inside == SCHEMA_VERSION {
                    Ok(())
                } else if inside != 0 {
                    let _ = self.connection.execute_batch("ROLLBACK");
                    return Err(Error::env(format!(
                        "{} was created with schema version {inside} while this run was \
                         starting, and this qshelf speaks {SCHEMA_VERSION}. The ledger is a \
                         derived artifact: delete it and run `qshelf reindex`.",
                        self.path.display()
                    )));
                } else {
                    // `inside == 0` — the only remaining case, since
                    // `== SCHEMA_VERSION` and `!= 0` are handled above.
                    self.connection
                        .execute_batch(DDL)
                        .and_then(|()| {
                            self.connection
                                .pragma_update(None, "user_version", SCHEMA_VERSION)
                        })
                        .map_err(|e| sql_error("creating the schema in", &self.path, e))
                };
                let commit = self
                    .connection
                    .execute_batch("COMMIT")
                    .map_err(|e| sql_error("committing the schema of", &self.path, e));
                result.and(commit)
            }
            v if v == SCHEMA_VERSION => Ok(()),
            // A database from a NEWER qshelf. Refusing to touch it is the
            // safe move, and costs nothing: this file is derived, so the
            // operator can simply delete it and `qshelf reindex`.
            v => Err(Error::env(format!(
                "{} has schema version {v}, but this qshelf speaks version {SCHEMA_VERSION}. \
                 The ledger is a derived artifact: delete it and run `qshelf reindex` to rebuild \
                 it from the manifests, which are unaffected.",
                self.path.display()
            ))),
        }
    }

    /// The vault is 0700 and its contents 0600; the database is no exception,
    /// since it carries the same paths and reasons the manifests do.
    fn restrict(&self) -> Result<()> {
        if self.path.exists() {
            let _ = crate::platform::set_owner_only(&self.path, false);
        }
        Ok(())
    }

    /// Insert or replace one row.
    pub fn upsert(&self, row: &Row) -> Result<()> {
        self.connection
            .execute(
                "INSERT INTO items (item, state, original_path, size, sha256, reason, by_whom, \
                 quarantined_at, mtime, outcome, task, system, entry_count, manifest_path, \
                 manifest_mtime_ns, manifest_size, manifest_ino, manifest_ctime_ns) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18) \
                 ON CONFLICT(item) DO UPDATE SET \
                 state = excluded.state, original_path = excluded.original_path, \
                 size = excluded.size, sha256 = excluded.sha256, reason = excluded.reason, \
                 by_whom = excluded.by_whom, quarantined_at = excluded.quarantined_at, \
                 mtime = excluded.mtime, outcome = excluded.outcome, task = excluded.task, \
                 system = excluded.system, entry_count = excluded.entry_count, \
                 manifest_path = excluded.manifest_path, \
                 manifest_mtime_ns = excluded.manifest_mtime_ns, \
                 manifest_size = excluded.manifest_size, \
                 manifest_ino = excluded.manifest_ino, \
                 manifest_ctime_ns = excluded.manifest_ctime_ns",
                &row.bindings()[..],
            )
            .map_err(|e| sql_error("writing a row to", &self.path, e))?;
        Ok(())
    }

    /// Every row, ordered by item name — the same order the filesystem walk
    /// produces, so the two are comparable.
    pub fn all(&self) -> Result<Vec<Row>> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT item, state, original_path, size, sha256, reason, by_whom, \
                 quarantined_at, mtime, outcome, task, system, entry_count, manifest_path, \
                 manifest_mtime_ns, manifest_size, manifest_ino, manifest_ctime_ns \
                 FROM items ORDER BY item",
            )
            .map_err(|e| sql_error("querying", &self.path, e))?;
        let rows = statement
            .query_map([], row_from)
            .map_err(|e| sql_error("querying", &self.path, e))?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| sql_error("reading rows from", &self.path, e))?;
        Ok(rows)
    }

    /// Counts per state, for `status`.
    pub fn counts_by_state(&self) -> Result<Vec<(String, i64, i64)>> {
        let mut statement = self
            .connection
            .prepare("SELECT state, COUNT(*), COALESCE(SUM(size), 0) FROM items GROUP BY state ORDER BY state")
            .map_err(|e| sql_error("querying", &self.path, e))?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(|e| sql_error("querying", &self.path, e))?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| sql_error("reading rows from", &self.path, e))?;
        Ok(rows)
    }

    pub fn count(&self) -> Result<i64> {
        self.connection
            .query_row("SELECT COUNT(*) FROM items", [], |row| row.get(0))
            .map_err(|e| sql_error("counting rows in", &self.path, e))
    }

    /// Rows matching every filter that is set. This is the one read path
    /// that exists to be read: `qshelf query` presents the index, and says
    /// so when the index disagrees with the disk. No verb *decides* from
    /// these rows (ADR 0004) — filtering for a human is not deciding.
    ///
    /// Every value binds as a parameter; the only text assembled into the
    /// SQL is fixed fragments chosen by which filters are present, never
    /// caller input. Date bounds compare lexicographically, which is
    /// correct for the ISO timestamps manifests record.
    pub fn search(&self, filter: &SearchFilter) -> Result<Vec<Row>> {
        let mut sql = String::from(
            "SELECT item, state, original_path, size, sha256, reason, by_whom, \
             quarantined_at, mtime, outcome, task, system, entry_count, manifest_path, \
             manifest_mtime_ns, manifest_size, manifest_ino, manifest_ctime_ns \
             FROM items",
        );
        let mut clauses: Vec<&str> = Vec::new();
        let mut values: Vec<String> = Vec::new();
        if let Some(system) = &filter.system {
            clauses.push("system = ?");
            values.push(system.clone());
        }
        if let Some(task) = &filter.task {
            clauses.push("task = ?");
            values.push(task.clone());
        }
        if let Some(state) = &filter.state {
            clauses.push("state = ?");
            values.push(state.clone());
        }
        if let Some(outcome) = &filter.outcome {
            clauses.push("outcome LIKE '%' || ? || '%'");
            values.push(outcome.clone());
        }
        if let Some(since) = &filter.since {
            clauses.push("quarantined_at >= ?");
            values.push(since.clone());
        }
        if let Some(until) = &filter.until {
            clauses.push("quarantined_at <= ?");
            values.push(format!("{until}T~"));
        }
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY quarantined_at, item");

        let mut statement = self
            .connection
            .prepare(&sql)
            .map_err(|e| sql_error("querying", &self.path, e))?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(values.iter()), row_from)
            .map_err(|e| sql_error("querying", &self.path, e))?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| sql_error("reading rows from", &self.path, e))?;
        Ok(rows)
    }

    /// Remove a row. Used when an item's directory is gone.
    pub fn forget(&self, item: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM items WHERE item = ?1", params![item])
            .map_err(|e| sql_error("deleting a row from", &self.path, e))?;
        Ok(())
    }

    /// The scan does not hold a SQLite write lock. A different process
    /// may have refreshed the row after the scan observed a bad or missing
    /// manifest. Only discard the exact snapshot that was evaluated.
    fn forget_if_unchanged(&self, row: &Row) -> Result<bool> {
        self.connection
            .execute(
                "DELETE FROM items WHERE (item, state, original_path, size, sha256, reason, by_whom, \
                 quarantined_at, mtime, outcome, task, system, entry_count, manifest_path, \
                 manifest_mtime_ns, manifest_size, manifest_ino, manifest_ctime_ns) = \
                 (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
                &row.bindings()[..],
            )
            .map(|n| n != 0)
            .map_err(|e| sql_error("deleting a stale row from", &self.path, e))
    }

    /// Empty every table, keeping the schema. The first half of `reindex`.
    pub fn clear(&self) -> Result<()> {
        self.connection
            .execute("DELETE FROM items", [])
            .map_err(|e| sql_error("clearing", &self.path, e))?;
        Ok(())
    }
}

fn sql_error(doing: &str, path: &Path, e: rusqlite::Error) -> Error {
    Error::env(format!(
        "{doing} the derived ledger {}: {e}",
        path.display()
    ))
}

/// What one rebuild did, for the report line. `written` is the row count
/// at the end of reconciliation. `kept` and `refreshed` count scan
/// observations and can differ from that total after concurrent writes.
#[derive(Debug, Default)]
pub struct RebuildStats {
    pub written: usize,
    pub kept: usize,
    pub refreshed: usize,
    pub removed: usize,
    pub unreadable: Vec<String>,
}

/// Walk the vault and reconcile every row with the manifests on disk.
///
/// This is the function that keeps the database honest: everything it writes
/// comes from a `MANIFEST.md`, so nothing can exist only in SQL. Incremental
/// since schema 2: a row whose manifest fingerprint (stat taken BEFORE the
/// read) still matches is kept without parsing the manifest again; changed,
/// new and state-moved manifests are refreshed; rows for items no longer on
/// disk are removed. Unreadable manifests are reported, not swallowed — a
/// manifest that will not parse is a real problem, just not this function's
/// to solve — and their stale rows are forgotten, as the old clear-and-
/// rewrite rebuild left them out.
pub fn rebuild(vault: &Vault, ledger: &Ledger) -> Result<RebuildStats> {
    rebuild_observed(vault, ledger, &mut |_| {})
}

/// [`rebuild`] with a hook called after each state directory is scanned,
/// so a test can move an item between scans the way a concurrent lane can.
fn rebuild_observed(
    vault: &Vault,
    ledger: &Ledger,
    after_scan: &mut dyn FnMut(State),
) -> Result<RebuildStats> {
    rebuild_with_recheck(vault, ledger, after_scan, &mut |_| {})
}

// A vanished directory warrants another lookup, regardless of how
// the read failed. Only a missing file explains away the read error.
#[derive(Debug, PartialEq, Eq)]
enum RecheckFailure {
    MissingDuringMove,
    UnreadableDuringMove,
    Unreadable,
}

fn recheck_failure(error: &Error, directory: &Path) -> RecheckFailure {
    if !matches!(std::fs::symlink_metadata(directory),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        return RecheckFailure::Unreadable;
    }
    if matches!(error, Error::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound) {
        RecheckFailure::MissingDuringMove
    } else {
        RecheckFailure::UnreadableDuringMove
    }
}

fn rebuild_with_recheck(
    vault: &Vault,
    ledger: &Ledger,
    after_scan: &mut dyn FnMut(State),
    before_recheck: &mut dyn FnMut(State),
) -> Result<RebuildStats> {
    use std::collections::{HashMap, HashSet};

    let existing: HashMap<String, Row> = ledger
        .all()?
        .into_iter()
        .map(|row| (row.item.clone(), row))
        .collect();
    let mut readable = HashSet::new();
    let mut unreadable = HashSet::new();
    let mut stats = RebuildStats::default();

    for state in State::ALL {
        for item in vault.items_in(state)? {
            let (key, manifest_path) = item.index_source();
            // Stat BEFORE reading: the fingerprint describes the bytes we
            // are about to read, so a mid-read change is caught next time.
            let stat = manifest_stat(&manifest_path);
            let unchanged = existing.get(&key).is_some_and(|row| {
                row.manifest_mtime_ns == stat.mtime_ns
                    && row.manifest_size == stat.size
                    && row.manifest_ino == stat.ino
                    && row.manifest_ctime_ns == stat.ctime_ns
                    && row.state == state.dir_name()
                    // A renamed vault keeps every fingerprint but moves
                    // every absolute path; a kept row would keep naming
                    // the old location forever.
                    && row.manifest_path == manifest_path.display().to_string()
            });
            if unchanged {
                readable.insert(key);
                stats.kept += 1;
                continue;
            }
            match Manifest::load(&manifest_path) {
                Ok(manifest) => {
                    ledger.upsert(&Row::from_manifest_stat(
                        &key,
                        state,
                        &manifest,
                        &manifest_path,
                        stat,
                    ))?;
                    readable.insert(key);
                    stats.refreshed += 1;
                }
                Err(e) => {
                    // F10: an item a concurrent lane moved mid-read fails
                    // to load from where we found it; it is not unreadable,
                    // it is elsewhere. Only forget what is really gone.
                    if matches!(std::fs::symlink_metadata(&item.dir), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
                        && vault
                            .find_item(&key)
                            .is_ok_and(|now| now.state != state && now.index_source().0 == key)
                    {
                        continue;
                    }
                    stats.unreadable.push(format!("{key}: {e}"));
                    unreadable.insert(key);
                }
            }
        }
        after_scan(state);
    }
    // A concurrent move into an already scanned state can hide a valid
    // item from the walk. An unreadable duplicate in a third state also
    // makes the operational find_item lookup ambiguous. Recheck pending
    // removals by catalog identity across all states without treating a
    // directory alone (or a different inventory key) as a valid manifest.
    let mut pending: HashSet<&str> = existing
        .keys()
        .filter(|key| !readable.contains(*key))
        .map(String::as_str)
        .collect();
    // A move during reconciliation can land behind the cursor. Give
    // only those keys one more pass, then defer still-moving rows.
    let mut retry = HashSet::new();
    for attempt in 0..2 {
        for state in State::ALL {
            if pending.is_empty() || (attempt == 1 && retry.is_empty()) {
                break;
            }
            for item in vault.items_in(state)? {
                let (key, path) = item.index_source();
                if !pending.contains(key.as_str()) || (attempt == 1 && !retry.contains(&key)) {
                    continue;
                }
                before_recheck(state);
                match Manifest::load(&path) {
                    Ok(_) => {
                        pending.remove(key.as_str());
                        retry.remove(&key);
                    }
                    Err(error) => {
                        let failure = recheck_failure(&error, &item.dir);
                        if attempt == 0 && failure != RecheckFailure::Unreadable {
                            retry.insert(key.clone());
                        }
                        if failure == RecheckFailure::MissingDuringMove {
                            if attempt == 1 {
                                pending.remove(key.as_str());
                                retry.remove(&key);
                            }
                            continue;
                        }
                        if unreadable.insert(key.clone()) {
                            stats.unreadable.push(format!("{key}: {error}"));
                        }
                    }
                }
            }
        }
    }
    for key in pending {
        if retry.contains(key) && !unreadable.contains(key) {
            continue;
        }
        if ledger.forget_if_unchanged(&existing[key])? && !unreadable.contains(key) {
            stats.removed += 1;
        }
    }
    stats.written = usize::try_from(ledger.count()?)
        .map_err(|_| Error::env("derived ledger row count does not fit this platform"))?;
    Ok(stats)
}

/// Record an item's current state, best-effort.
///
/// Called by every verb after its work is done. Failures are reported to stderr
/// and swallowed: this is a derived index, and a quarantine that succeeded must
/// not be reported as failed because an index could not be updated.
pub fn record(vault: &Vault, item_name: &str, state: State, manifest_path: &Path) {
    if let Err(e) = try_record(vault, item_name, state, manifest_path) {
        eprintln!(
            "warning: the derived ledger was not updated: {e} — the manifests and INDEX.md are \
             unaffected and remain authoritative; `qshelf reindex` rebuilds the ledger"
        );
    }
}

fn try_record(vault: &Vault, item_name: &str, state: State, manifest_path: &Path) -> Result<()> {
    // Stat BEFORE reading, same invariant as rebuild: the fingerprint
    // stored must describe the file as read. Stat-after-load let a
    // concurrent outcome rename between load and stat store the old
    // row content under the new file's fingerprint, which every later
    // rebuild then stale-kept. Stat-first makes any mid-window change
    // mismatch the stored fingerprint and get refreshed next reindex.
    let stat = manifest_stat(manifest_path);
    let manifest = Manifest::load(manifest_path)?;
    let ledger = Ledger::open(vault.root())?;
    let key = crate::vault::physical_key(item_name);
    let row = Row::from_manifest_stat(&key, state, &manifest, manifest_path, stat);
    if key == item_name {
        return ledger.upsert(&row);
    }

    // Pre-upgrade ledgers used the raw basename for a physical directory
    // whose name starts with @inventory:. Replace the alias atomically
    // with its escaped key. A real inventory with that same raw key points
    // at INVENTORY.md and must survive. Match the exact path tail even if
    // the owner has moved the vault or changed the item's state.
    let transaction = ledger
        .connection
        .unchecked_transaction()
        .map_err(|e| sql_error("starting a key upgrade in", &ledger.path, e))?;
    ledger.upsert(&row)?;
    let sep = std::path::MAIN_SEPARATOR;
    let suffix = format!("{sep}{item_name}{sep}MANIFEST.md");
    transaction
        .execute(
            "DELETE FROM items WHERE item = ?1 AND substr(manifest_path, -length(?2)) = ?2",
            params![item_name, suffix],
        )
        .map_err(|e| sql_error("removing a legacy key from", &ledger.path, e))?;
    transaction
        .commit()
        .map_err(|e| sql_error("committing a key upgrade in", &ledger.path, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    /// The DDL fingerprint (hexe's journal pattern).
    ///
    /// If this test fails, the schema changed. That is allowed — but it must be
    /// deliberate: bump [`SCHEMA_VERSION`], decide what happens to existing
    /// databases (for a derived artifact, usually "delete and reindex"), and
    /// then update this constant. A schema that drifts silently is a schema
    /// nobody can reason about.
    #[test]
    fn ddl_fingerprint_is_pinned_to_the_schema_version() {
        let mut hasher = Sha256::new();
        hasher.update(DDL.as_bytes());
        let fingerprint: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            (SCHEMA_VERSION, fingerprint.as_str()),
            (
                3,
                "d2f156882458d8137f49d5067536c69df1c56cf8972227d2f0c443ef011f0fdb"
            ),
            "the schema changed — bump SCHEMA_VERSION and update this fingerprint deliberately"
        );
        // Schema 2 (0.5.0, unreleased) added the manifest stat fingerprint
        // columns for incremental reindex; schema 3 widened that
        // fingerprint with inode + ctime — a real shape change, so the
        // version moved
        // with the fingerprint. (The v0.2.1 re-pin at version 1 was a
        // text-only DDL change and stays the cautionary tale: only shape
        // changes bump, and this judgement is what the test forces.)
        assert_eq!(
            SCHEMA_VERSION, 3,
            "the fingerprint above was re-pinned for the schema-3 fingerprint columns"
        );
    }

    /// F10: an item a concurrent lane moves from a not-yet-scanned state
    /// into an already-scanned one is seen nowhere by the scan, but it still
    /// exists, and its row must not be forgotten.
    #[test]
    fn an_item_moved_between_scans_keeps_its_row() {
        let root = std::env::current_dir()
            .unwrap()
            .join("target/ledger-unit-tests")
            .join(format!("f10-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for state in State::ALL {
            std::fs::create_dir_all(root.join(state.dir_name())).unwrap();
        }
        let name = "2026-12-10_x_t_01";
        let held = root.join("held").join(name);
        std::fs::create_dir_all(&held).unwrap();
        std::fs::write(held.join("MANIFEST.md"), "- original path: /x\n").unwrap();
        let vault = Vault::at_root(root.clone());
        let ledger = Ledger::in_memory().unwrap();
        ledger.upsert(&row(name, "held")).unwrap();

        let inbox = root.join("inbox").join(name);
        let stats = rebuild_observed(&vault, &ledger, &mut |scanned| {
            if scanned == State::Inbox {
                std::fs::rename(&held, &inbox).unwrap();
            }
        })
        .unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(stats.removed, 0, "a moving item is not a vanished one");
        assert!(
            ledger.all().unwrap().iter().any(|r| r.item == name),
            "its row survives until the next reindex refreshes it"
        );
    }

    fn test_vault(case: &str) -> Vault {
        let base = std::env::current_dir()
            .unwrap()
            .join("target/ledger-unit-tests");
        std::fs::create_dir_all(&base).unwrap();
        let root = base.join(format!("{case}-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        for state in State::ALL {
            std::fs::create_dir(root.join(state.dir_name())).unwrap();
        }
        Vault::at_root(root)
    }

    #[test]
    fn a_later_move_cannot_hide_a_parse_or_permission_failure() {
        let vault = test_vault("moved-after-error");
        let item = vault.state_dir(State::Held).join("moving");
        std::fs::create_dir(&item).unwrap();
        let path = item.join("MANIFEST.md");
        let missing = Manifest::load(&path).unwrap_err();
        assert_eq!(recheck_failure(&missing, &item), RecheckFailure::Unreadable);
        std::fs::write(&path, "damaged").unwrap();
        let damaged = Manifest::load(&path).unwrap_err();
        std::fs::rename(&item, vault.state_dir(State::Inbox).join("moving")).unwrap();
        let denied = Error::io(
            "reading manifest",
            std::io::ErrorKind::PermissionDenied.into(),
        );
        assert_eq!(
            recheck_failure(&damaged, &item),
            RecheckFailure::UnreadableDuringMove
        );
        assert_eq!(
            recheck_failure(&denied, &item),
            RecheckFailure::UnreadableDuringMove
        );
        assert_eq!(
            recheck_failure(&missing, &item),
            RecheckFailure::MissingDuringMove
        );
        std::fs::remove_dir_all(vault.root()).unwrap();
    }

    #[test]
    fn second_move_during_recheck_does_not_report_a_broken_manifest() {
        for damaged in [true, false] {
            let vault = test_vault(if damaged {
                "damaged-second-move"
            } else {
                "second-move"
            });
            let ledger = Ledger::in_memory().unwrap();
            let db = vault.state_dir(State::Db).join("moving");
            let held = vault.state_dir(State::Held).join("moving");
            let closed = vault.state_dir(State::Closed).join("moving");
            std::fs::create_dir(&db).unwrap();
            let contents = if damaged {
                "damaged"
            } else {
                "- original path: /moving\n"
            };
            std::fs::write(db.join("MANIFEST.md"), contents).unwrap();
            ledger.upsert(&row("moving", "db")).unwrap();
            let stats = rebuild_with_recheck(
                &vault,
                &ledger,
                &mut |state| {
                    if state == State::Held {
                        std::fs::rename(&db, &held).unwrap();
                    }
                },
                &mut |state| {
                    if state == State::Held {
                        std::fs::rename(&held, &closed).unwrap();
                    }
                },
            )
            .unwrap();
            assert!(closed.is_dir());
            assert_eq!(stats.unreadable.len(), usize::from(damaged));
            assert_eq!(stats.removed, 0);
            assert_eq!(stats.written, usize::from(!damaged));
            std::fs::remove_dir_all(vault.root()).unwrap();
        }
    }

    #[test]
    fn backward_second_move_keeps_the_readable_row_beside_a_damaged_duplicate() {
        let vault = test_vault("backward-second-move");
        let ledger = Ledger::in_memory().unwrap();
        let db = vault.state_dir(State::Db).join("moving");
        let held = vault.state_dir(State::Held).join("moving");
        let inbox = vault.state_dir(State::Inbox).join("moving");
        let closed = vault.state_dir(State::Closed).join("moving");
        std::fs::create_dir(&db).unwrap();
        std::fs::create_dir(&closed).unwrap();
        std::fs::write(db.join("MANIFEST.md"), "- original path: /moving\n").unwrap();
        std::fs::write(closed.join("MANIFEST.md"), "damaged").unwrap();
        ledger.upsert(&row("moving", "db")).unwrap();
        let stats = rebuild_with_recheck(
            &vault,
            &ledger,
            &mut |state| {
                if state == State::Held {
                    std::fs::rename(&db, &held).unwrap();
                }
            },
            &mut |state| {
                if state == State::Held {
                    std::fs::rename(&held, &inbox).unwrap();
                }
            },
        )
        .unwrap();
        assert!(inbox.is_dir());
        assert_eq!(stats.unreadable.len(), 1);
        assert_eq!(stats.removed, 0);
        assert_eq!(stats.written, 1);
        std::fs::remove_dir_all(vault.root()).unwrap();
    }

    #[test]
    fn deferred_removal_compares_the_initial_snapshot_after_another_repair() {
        let vault = test_vault("changed-before-delete");
        let ledger = Ledger::open(vault.root()).unwrap();
        let item = vault.state_dir(State::Inbox).join("damaged");
        std::fs::create_dir(&item).unwrap();
        let path = item.join("MANIFEST.md");
        std::fs::write(&path, "damaged").unwrap();
        ledger.upsert(&row("damaged", "inbox")).unwrap();
        let stats = rebuild_observed(&vault, &ledger, &mut |state| {
            if state == State::Inbox {
                std::fs::write(&path, "- original path: /repaired\n").unwrap();
                try_record(&vault, "damaged", state, &path).unwrap();
                std::fs::write(&path, "changed again").unwrap();
            }
        })
        .unwrap();
        assert_eq!(stats.unreadable.len(), 1);
        assert_eq!(ledger.all().unwrap()[0].original_path, "/repaired");
        drop(ledger);
        std::fs::remove_dir_all(vault.root()).unwrap();
    }

    #[test]
    fn damaged_manifest_moving_behind_the_scan_is_reported_not_missing() {
        let vault = test_vault("damaged-move");
        let ledger = Ledger::in_memory().unwrap();
        let db = vault.state_dir(State::Db).join("moving");
        std::fs::create_dir(&db).unwrap();
        std::fs::write(db.join("MANIFEST.md"), "damaged").unwrap();
        ledger.upsert(&row("moving", "db")).unwrap();
        let stats = rebuild_observed(&vault, &ledger, &mut |scanned| {
            if scanned == State::Held {
                std::fs::rename(&db, vault.state_dir(State::Held).join("moving")).unwrap();
            }
        })
        .unwrap();
        assert_eq!(stats.removed, 0);
        assert_eq!(stats.unreadable.len(), 1);
        assert!(stats.unreadable[0].contains("moving"));
        assert_eq!(stats.written, 0);
        std::fs::remove_dir_all(vault.root()).unwrap();
    }

    #[test]
    fn moved_item_survives_an_unreadable_duplicate_but_a_stale_row_does_not() {
        let vault = test_vault("duplicate-during-move");
        let ledger = Ledger::in_memory().unwrap();
        let held = vault.state_dir(State::Held).join("moving");
        std::fs::create_dir(&held).unwrap();
        std::fs::write(held.join("MANIFEST.md"), "- original path: /moving\n").unwrap();
        rebuild(&vault, &ledger).unwrap();
        let before = ledger.all().unwrap();
        assert_eq!(before.len(), 1);
        ledger.upsert(&row("stale", "db")).unwrap();
        for name in ["moving", "stale"] {
            std::fs::create_dir(vault.state_dir(State::Db).join(name)).unwrap();
        }

        let stats = rebuild_observed(&vault, &ledger, &mut |scanned| {
            if scanned == State::Inbox {
                std::fs::rename(&held, vault.state_dir(State::Inbox).join("moving")).unwrap();
            }
        })
        .unwrap();
        assert_eq!(stats.unreadable.len(), 2);
        assert_eq!(stats.written, 1);
        assert_eq!(ledger.all().unwrap(), before);
        rebuild(&vault, &ledger).unwrap();
        assert_eq!(ledger.all().unwrap()[0].state, "inbox");
        std::fs::remove_dir_all(vault.root()).unwrap();
    }

    #[test]
    fn a_repair_recorded_after_the_scan_survives_deferred_removal() {
        let vault = test_vault("concurrent-repair");
        let ledger = Ledger::open(vault.root()).unwrap();
        for name in ["damaged", "missing"] {
            ledger.upsert(&row(name, "inbox")).unwrap();
        }
        let inbox = vault.state_dir(State::Inbox);
        std::fs::create_dir(inbox.join("damaged")).unwrap();
        std::fs::write(inbox.join("damaged").join("MANIFEST.md"), "lost fields").unwrap();

        let stats = rebuild_observed(&vault, &ledger, &mut |scanned| {
            if scanned == State::Inbox {
                let path = inbox.join("damaged").join("MANIFEST.md");
                std::fs::write(&path, "- original path: /repaired\n").unwrap();
                // Real second connection, as in a concurrent verb.
                try_record(&vault, "damaged", State::Inbox, &path).unwrap();
            }
        })
        .unwrap();
        assert_eq!(stats.unreadable.len(), 1);
        assert_eq!(stats.removed, 1);
        assert_eq!(stats.written, 1);
        assert_eq!(stats.written, ledger.count().unwrap() as usize);
        let rows = ledger.all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].original_path, "/repaired");
        assert!(ledger.matches_disk(&vault).unwrap());
        drop(ledger);
        std::fs::remove_dir_all(vault.root()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn physical_key_upgrade_replaces_only_the_old_manifest_alias() {
        let vault = test_vault("physical-key-upgrade");
        let ledger = Ledger::open(vault.root()).unwrap();
        let name = "@inventory:held:shared";
        let inbox = vault.state_dir(State::Inbox).join(name);
        std::fs::create_dir(&inbox).unwrap();
        let path = inbox.join("MANIFEST.md");
        std::fs::write(&path, "- original path: /legacy\n").unwrap();
        let old = Row::from_manifest(name, State::Inbox, &Manifest::load(&path).unwrap(), &path);
        ledger.upsert(&old).unwrap();

        let item = vault.find_item(&format!("./{name}")).unwrap();
        let held = vault.move_to(&item, State::Held).unwrap();
        try_record(&vault, name, State::Held, &held.manifest_path()).unwrap();
        let current = ledger.all().unwrap();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].item, format!("./{name}"));
        assert_eq!(current[0].state, "held");
        assert!(ledger.matches_disk(&vault).unwrap());

        // A read-only inventory has the same key as the obsolete row,
        // but a different manifest path. Updating the physical item must
        // leave the independent inventory untouched.
        let mut inventory = row(name, "held");
        inventory.manifest_path = vault
            .state_dir(State::Held)
            .join("shared/INVENTORY.md")
            .display()
            .to_string();
        ledger.upsert(&inventory).unwrap();
        let closed = vault.move_to(&held, State::Closed).unwrap();
        try_record(&vault, name, State::Closed, &closed.manifest_path()).unwrap();
        let rows = ledger.all().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.contains(&inventory));
        assert!(
            rows.iter()
                .any(|r| r.item == format!("./{name}") && r.state == "closed")
        );
        drop(ledger);
        std::fs::remove_dir_all(vault.root()).unwrap();
    }

    /// F9: a ledger that cannot be opened for a reason other than its
    /// content is not "damaged" and must never be offered for replacement.
    #[cfg(unix)]
    #[test]
    fn an_unopenable_ledger_is_not_damaged() {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target/ledger-unit-tests")
            .join(format!("f9-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A directory where the file should be cannot be opened as a
        // database, and says nothing about any database's bytes.
        let not_a_file = dir.join("ledger-dir.db");
        std::fs::create_dir_all(&not_a_file).unwrap();
        let state = Ledger::schema_state(&not_a_file);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            !matches!(state, SchemaState::Damaged(_)),
            "an open failure must not read as damage"
        );
    }

    #[test]
    fn a_fresh_database_is_stamped_with_the_schema_version() {
        let ledger = Ledger::in_memory().unwrap();
        let version: i64 = ledger
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(ledger.count().unwrap(), 0);
    }

    fn row(item: &str, state: &str) -> Row {
        Row {
            item: item.into(),
            state: state.into(),
            original_path: "/home/michel/x/.env".into(),
            size: 956,
            sha256: "a".repeat(64),
            reason: "doubtful".into(),
            by_whom: "test-lane".into(),
            quarantined_at: "2026-08-15T12:00:00Z".into(),
            mtime: "2026-08-09T05:05:56Z".into(),
            outcome: String::new(),
            task: "gate10".into(),
            system: "x".into(),
            entry_count: 1,
            manifest_path: "/vault/inbox/x/MANIFEST.md".into(),
            manifest_mtime_ns: 0,
            manifest_size: 0,
            manifest_ino: 0,
            manifest_ctime_ns: 0,
        }
    }

    #[test]
    fn upsert_replaces_rather_than_duplicating() {
        let ledger = Ledger::in_memory().unwrap();
        ledger.upsert(&row("item_01", "inbox")).unwrap();
        ledger.upsert(&row("item_01", "held")).unwrap();
        assert_eq!(ledger.count().unwrap(), 1);
        assert_eq!(ledger.all().unwrap()[0].state, "held");
    }

    #[test]
    fn counts_group_by_state() {
        let ledger = Ledger::in_memory().unwrap();
        ledger.upsert(&row("a_01", "inbox")).unwrap();
        ledger.upsert(&row("b_01", "inbox")).unwrap();
        ledger.upsert(&row("c_01", "held")).unwrap();
        let counts = ledger.counts_by_state().unwrap();
        assert_eq!(counts.len(), 2);
        assert_eq!(counts[0], ("held".to_string(), 1, 956));
        assert_eq!(counts[1], ("inbox".to_string(), 2, 1912));
    }

    #[test]
    fn clearing_keeps_the_schema() {
        let ledger = Ledger::in_memory().unwrap();
        ledger.upsert(&row("a_01", "inbox")).unwrap();
        ledger.clear().unwrap();
        assert_eq!(ledger.count().unwrap(), 0);
        // Still usable afterwards, which is what makes reindex a rebuild
        // rather than a recreate.
        ledger.upsert(&row("b_01", "inbox")).unwrap();
        assert_eq!(ledger.count().unwrap(), 1);
    }

    #[test]
    fn forgetting_an_item_removes_exactly_one_row() {
        let ledger = Ledger::in_memory().unwrap();
        ledger.upsert(&row("a_01", "inbox")).unwrap();
        ledger.upsert(&row("b_01", "inbox")).unwrap();
        ledger.forget("a_01").unwrap();
        let all = ledger.all().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].item, "b_01");
    }

    #[test]
    fn hostile_text_survives_a_round_trip_through_sql() {
        // Parameter binding, not string building — a reason containing a quote
        // is a reason, not a syntax error.
        let ledger = Ledger::in_memory().unwrap();
        let mut r = row("odd_01", "inbox");
        r.reason = "it's \"suspicious\"; DROP TABLE items; --".into();
        r.original_path = "/home/michel/a'b\"c/d.txt".into();
        ledger.upsert(&r).unwrap();
        let stored = &ledger.all().unwrap()[0];
        assert_eq!(stored.reason, r.reason);
        assert_eq!(stored.original_path, r.original_path);
        assert_eq!(ledger.count().unwrap(), 1, "the table still exists");
    }
}
