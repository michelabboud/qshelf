# Progress

**Current version:** 0.1.0 (2026-08-15) · **Status:** shipped, installed for
the fleet.

## Where it stands

`qshelf` v0.1.0 does the file half of `~/.claude/QUARANTINE.md` end to end:
validate, move, record, list, restore, hold, close, status. Every verb has
tests for its happy path and its refusals; the cross-filesystem fallback and
the ledger lock are tested against real filesystems and real concurrent
processes rather than mocks.

| area | state |
|---|---|
| `put` (files) | done |
| `put` (directory trees, `--dir`) | done |
| `list`, `status`, `laws` | done |
| `restore` (incl. `--to`, integrity verification) | done |
| `hold`, `close`, approval enforcement | done |
| `EXDEV` copy-verify fallback | done, tested on a real cross-device pair |
| Concurrent ledger writes | done, tested with 8 racing processes |
| Hostile file names (newline, tab, pipe, spaces) | done, escaped and round-tripped |
| Non-UTF-8 names | refused with a law; hand procedure still applies |
| Database flows (`QUARANTINE.md` §3) | **not started** — deliberate, see ADR 0001 |

## Verification

Gates run on 0.1.0, all clean: `cargo fmt --check`, `cargo clippy
--all-targets -- -D warnings`, `cargo test`, `cargo audit`. **98 tests** — 48
unit tests beside the code, 50 integration tests across seven binaries driving
the real binary in real temp vaults.

The tree also went through an adversarial safety review whose brief was to find
ways it could lose or corrupt data. Twelve findings were fixed and pinned with
regression tests (`tests/review_regressions.rs`); the CHANGELOG lists each. Two
were accepted as designed and documented rather than changed.

## Next, in rough priority order

None of this is committed work — it is the list of things that would earn a
next version, for Michel to pick from.

1. **`qshelf review`** — walk `inbox/` interactively at close-out, one item at
   a time: restore, hold, or leave. The procedure's §5 step, which is currently
   done by hand with three separate commands.
2. **Close-out report output** — `qshelf report --since <date>` emitting the
   "Quarantined" section that `QUARANTINE.md` §4 requires a lane's final
   message to carry, so the report cannot drift from the vault.
3. **Database flows (§3)** — `qshelf db` for `sqlite3 .backup` and `pg_dump`
   copies into `db/`. Each needs its own safety analysis first; a dump of a
   live database is not a quarantine of it, and mai's PostgreSQL is out of
   bounds without Michel's nod.
4. **Vault size accounting and reporting** — `status --disk` with per-item
   breakdown, for the close-out line a large quarantine is supposed to
   generate.
5. **`--json`** on `list` and `status`, for agents that would rather parse than
   scrape.
6. **A `restore --dry-run`** that verifies the payload and reports what would
   happen without moving anything.

## History

- **2026-08-15** — repository born; v0.1.0 designed, implemented, tested,
  documented, tagged, and installed. Same day as the `.env` deletion incident
  in `visual-forge-mcp` that motivated it, and the day Michel calibrated Rule
  32 to "in doubt, quarantine".
