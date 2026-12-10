# 0004 — SQLite joins as a derived record; markdown stays the truth

- **Status:** Accepted
- **Date:** 2026-08-15
- **Deciders:** Michel (ruling), implementing lane
- **Evidence:** [docs/reports/0004-rusqlite-vetting.md](../reports/0004-rusqlite-vetting.md)
- **Builds on:** [ADR 0001](0001-vault-layout-as-lifecycle.md) — the layout is
  the lifecycle

## Context

Michel's musing, during v0.1.0: *"we might need sqlite to have a record."* The
need is real — v0.1.0 can tell you what is in the vault right now, but not
"what did we set aside from that repository last month, and how much of it is
still held?" Answering that means walking every state directory and parsing
every manifest, per question.

His final ruling applied the Temple's own law: **markdown stays the source of
truth; SQLite joins as the derived record.** The manifests and `INDEX.md` are
what an operator can read with `cat` on a machine with no tools, in the worst
hour — which is the hour this vault exists for. A database is a better index
and a worse witness.

The danger in adding a database is not the dependency. It is drift: the moment
one fact lives only in SQL, the markdown stops being the truth and nobody
notices until the file is corrupt and the fact is gone.

## Decision

**`~/.quarantine/ledger.db` is a build artifact. The markdown is the source.**

Three rules, which together make drift impossible rather than merely unlikely:

1. **No verb reads it to decide anything.** `restore` and `close` load
   `MANIFEST.md`. `list` walks the state directories. The database is consulted
   only to *report on itself* — `status` says how many rows it holds and
   whether that agrees with disk. If it disagreed with a manifest, the manifest
   would be right by definition and the database wrong.
2. **A write failure never fails an operation.** `ledger::record` reports to
   stderr and returns `()`. A read-only database, a full disk, a corrupt file:
   none of them can make a successful quarantine report failure. Losing the
   index costs nothing.
3. **It is fully reconstructible.** `qshelf reindex` rebuilds every row from the
   manifests. This is not a repair path bolted on afterwards — it is the
   *specification*: if `reindex` could not reproduce the database exactly, some
   fact would be living only in SQL and rule 1 would already be broken.

Rule 3 is enforced by a test that snapshots every query qshelf can answer,
deletes the file, rebuilds, and asserts the answers are byte-identical
(`tests/ledger_db.rs::reindex_reconstructs_the_database_exactly_from_the_manifests`).

**Schema versioning** follows hexe's journal pattern: `PRAGMA user_version`
plus a DDL fingerprint test. Changing the schema fails the build until the
version is bumped and the fingerprint updated deliberately. A database written
by a *newer* qshelf is refused rather than touched — and refusing costs
nothing here, because the remedy is `reindex`.

**`rusqlite 0.40.2` with `bundled`**, vetted in report 0004. Bundling trades a
build-time C compiler for the removal of all runtime `libsqlite3` version skew.

## Alternatives rejected

**SQLite as the primary record, with markdown exported from it.** The
straightforward design, and wrong for this tool. `QUARANTINE.md` §2's procedure
is a human writing a manifest by hand; the fallback wherever the binary is
absent is `cat` and `mv`. A vault whose truth is a binary file cannot be read
by the procedure it implements.

**No database — keep walking the filesystem.** Genuinely viable, and the
vetting report says so plainly: at hundreds of items a full scan is sub-second,
so this is not a performance decision and it would be dishonest to present it
as one. What the database buys is `WHERE`/`ORDER BY`/date-range semantics for
free instead of hand-written filtering per query verb, plus headroom. It earns
its place only *because* it is disposable; if the query surface stays as simple
as "list / show / history", a plain `INDEX.md` scan would also suffice, and
that remains the fallback if rusqlite ever becomes friction.

**Writing the database inside the same phase as the move.** Rejected: it would
put a failure mode that cannot lose data (an index write) in a position to
abort an operation that can. The index write happens after the work, and its
errors are swallowed.

**Making `status`/`list` read from the database for speed.** Partially
rejected. They may *consult* it, and `list` reports when it disagrees, but the
filesystem walk always happens and always wins. A fast answer that might be
stale is worse than a slow answer that is right, in a tool whose whole promise
is that the bytes are where it says they are.

## Consequences

- A C compiler is now needed to *build* qshelf. Nothing is needed to run it.
- Every verb touches the database, so a vault on read-only media will print a
  warning per operation. Correct, if noisy — and the operation still succeeds.
- The DDL fingerprint test will fail on any schema edit. That is the point, and
  the failure message says what to do.
- `status` gained an `index:` line that names the database's state — in step,
  stale, unreadable, or absent. Absence names itself rather than being silent.
- If a future verb ever needs to *read* the database to make a decision, this
  ADR is what it has to supersede first.

## Addendum (0.5.0, 2026-12-09) — schema v3, incremental rebuild, honest stale checks

- **Schema v3** adds a per-row manifest fingerprint
  `(mtime_ns, size, inode, ctime_ns)` (Windows: file index + NTFS
  ChangeTime), stat taken *before* the manifest is read, so `reindex` is
  incremental: unchanged rows are kept, a manifest changed mid-read
  mismatches next pass and refreshes. `(mtime, size)` alone stale-kept
  same-size edits with preserved mtime; inode+ctime cannot be preserved
  that way. A kept row must also still name the same manifest path — a
  renamed vault refreshes every row.
- **Busy is not damaged.** `schema_state` distinguishes a ledger another
  process holds (busy/locked: refuse, never unlink) from one that is not
  SQLite at all (damaged: plain `reindex` replaces it, said out loud).
  Unlinking a live database strands its writer on an unlinked inode.
- **`status`/`query`/`doctor` stale checks compare rows, not counts**:
  names, states, paths and fingerprints must all agree
  (`Ledger::matches_disk`). A crashed lane could leave counts equal and
  rows stale; count equality certified it anyway.
- **`INDEX.md` maintenance joins the warn-and-continue rule** (rule 2's
  spirit): post-operation `INDEX.md` writes warn and never fail a move
  that already happened. `qshelf db` backup rows remain legitimate
  INDEX-only provenance — drift checks count `db/` files as indexed
  things, so a backup never reads as permanent drift.
