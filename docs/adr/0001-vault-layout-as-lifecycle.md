# 0001 — The vault layout IS the lifecycle, and v1 handles files only

- **Status:** Accepted
- **Date:** 2026-08-15
- **Deciders:** Michel (owner), implementing lane

## Context

`~/.claude/QUARANTINE.md` describes a vault at `~/.quarantine` with four
subdirectories — `inbox/`, `held/`, `closed/`, `db/` — and says, in §2:

> **The lifecycle IS the directory move**: review an `inbox/` item → `mv` its
> dir to `held/`, or restore its payload and move the (now payload-less) dir to
> `closed/`.

That vault already exists on this machine, with a README, a ledger, and the
hand procedure written down. `qshelf` mechanises that procedure; it does not
get to redesign it. The question this ADR settles is whether the tool should
*model* state the way the document does, or keep its own record and treat the
directories as storage.

Two things pushed the question:

1. A tool that tracks state separately from the filesystem can disagree with
   the filesystem. When it does, an operator has to work out which is lying —
   at exactly the moment they are trying to recover a file they are worried
   about.
2. The hand procedure must keep working. Wherever the binary is absent, the
   documented `mv` is the fallback, and anything a human does by hand must
   leave a vault that `qshelf` can still read.

## Decision

**The directory an item sits in is its state. There is no other state.**

- `Vault::items_in(State)` reads a directory; `Vault::move_to` is a `rename(2)`.
  Nothing caches, mirrors, or indexes item state.
- `MANIFEST.md` records an `outcome:` line, but that is *provenance for humans*,
  not the state machine — if the manifest says `held` and the directory says
  `closed/`, the directory is right.
- `INDEX.md` is explicitly "the map, not the truth" (its own README says so).
  A ledger row that does not match is a cosmetic defect, and `set_status`
  returning "no row matched" is a printed remark, not an error.
- A human's `mv` between state directories is a first-class way to drive the
  tool, because it is indistinguishable from the tool's own.

**v1 handles files and directory trees only. Database flows stay procedural.**

`QUARANTINE.md` §3 covers PostgreSQL renames, `sqlite3 .backup`, Redis `COPY`,
and commenting out config lines. Those are not file moves; each needs a live
connection, service-state knowledge, and — for mai's PostgreSQL — a permission
this tool has no business asserting. `db/` therefore exists in the layout, is
counted by `status`, and is searched by `find_item`, but no verb writes into
it. An operator who follows §3 by hand and drops the dump in `db/` gets a
vault `qshelf` can list.

## Alternatives rejected

**A state field in the manifest, with directories as dumb storage.** Rejected:
it creates a second source of truth. Every disagreement between the field and
the filesystem would be discovered during a recovery, which is the worst
possible moment. It would also break the hand procedure — a human's `mv` would
produce an item whose field lies.

**A SQLite index of items.** Rejected on two counts: global Rule 27 (no
datastore without Michel's say-so), and the same duplication problem with a
harder failure mode — a corrupt database file would make the vault unreadable,
whereas a corrupt `INDEX.md` costs nothing because the manifests carry
everything needed to restore.

**Implementing the database flows in v1.** Rejected as scope, not as a bad
idea. Each of §3's flows needs its own safety analysis (a `pg_dump` of a live
database is not a quarantine of it), and the file flows are what the .env
incident actually called for. Deferred to a later version rather than shipped
half-real, per the no-fakes rule.

**A `--force` escape hatch on the location laws.** Rejected. A law with a flag
that switches it off is a suggestion. `QSHELF_DENY_PREFIXES` exists and is
deliberately *additive only*: an operator can forbid more, never less.

## Consequences

- The tool is stateless between invocations. Any lane, any process, any human
  sees the same vault, and there is nothing to migrate or repair.
- A crash between the move and the manifest write leaves an item directory with
  a payload and no manifest. `list` shows it loudly rather than hiding it, and
  the payload is still restorable by hand. This is the correct failure shape:
  visible and recoverable.
- Item names must be unique across *all* states, since a name is the identity
  and states are just where it currently lives. `allocate_item_dir` therefore
  scans every state before choosing a sequence number, and never reuses one.
- `db/` items can be listed (`qshelf list --db`), held and closed, but only
  ever arrive there by hand. This is documented rather than hidden.
