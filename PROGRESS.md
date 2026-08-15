# Progress

**Current version:** 0.2.1 (2026-08-15) · **Status:** committed on `main`,
**untagged** — the two-instrument review returned FIX ROUND on v0.2.0; those
fixes are v0.2.1, and tagging follows the verify pass.

## Where it stands

`qshelf` does the file half of `~/.claude/QUARANTINE.md` end to end: validate,
move, record, list, restore, hold, close, status. Every verb has tests for its
happy path and its refusals; the cross-filesystem fallback, the ledger lock and
the same-item race are tested against real filesystems and real concurrent
processes rather than mocks.

v0.2.0 added Michel's fourth verb — **warn**, the tool announcing itself,
outbound only and structurally incapable of carrying anything back — and a
**derived** SQLite index that no verb reads to make a decision and that
`qshelf reindex` rebuilds from the markdown. Both debts from v0.1.0's close-out
are paid, and paying the second one turned up two real concurrency defects that
only a multi-process test could reach.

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
| WARN channel (stderr, always) | done |
| WARN channel (telefox backend) | integration complete, **inert** — telefox has no CLI yet (report 0003) |
| `~/.quarantine/config.toml` | done, strict TOML subset that refuses what it cannot parse |
| Derived SQLite ledger + `reindex` | done, rebuild-identity proven by test |
| Same-item race explanations | done, 6 processes, 20 repeats |
| No-replace via `renameat2(RENAME_NOREPLACE)` | done, with a reported fallback |
| Source identity pinned through the destructive step | done |
| Vault-root safety (sentinel, /tmp, repo) | done, with a legacy upgrade path |
| Config degrades, never blocks a verb | done (ADR 0006) |
| Warn timeout | done, default 10s, configurable |
| Database flows (`QUARANTINE.md` §3) | **not started** — deliberate, see ADR 0001 |

## Verification

Gates run on 0.2.1, all clean: `cargo fmt --check`, `cargo clippy
--all-targets -- -D warnings`, `cargo test` (**172 tests**, 14 binaries),
`cargo audit` (60 crates).

**v0.2.0 was reviewed by two independent instruments and both returned FIX
ROUND** — 5 critical findings from reading, 3 measured blockers from executing.
All 14 deduped items are fixed in v0.2.1, each with a regression test in
`tests/fix_round.rs` that passes hostile input rather than asserting a check
was called. The CHANGELOG lists every one.

Previously, on 0.2.0: `cargo test` (141 tests).

Previously, on 0.1.0: `cargo fmt --check`, `cargo clippy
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

1. **Fill in the telefox `args` template** once telefox grows a CLI. No qshelf
   change is needed — write the template into `config.toml` and append the
   captured `--help` to `docs/reports/0003-telefox-fixture.md`.
2. **`qshelf review`** — walk `inbox/` interactively at close-out, one item at
   a time: restore, hold, or leave. The procedure's §5 step, which is currently
   done by hand with three separate commands.
3. **`qshelf query`** — expose the derived index properly (by system, by date
   range, by outcome). The database exists; nothing yet spends it.
4. **Close-out report output** — `qshelf report --since <date>` emitting the
   "Quarantined" section that `QUARANTINE.md` §4 requires a lane's final
   message to carry, so the report cannot drift from the vault.
5. **Database flows (§3)** — `qshelf db` for `sqlite3 .backup` and `pg_dump`
   copies into `db/`. Each needs its own safety analysis first; a dump of a
   live database is not a quarantine of it, and mai's PostgreSQL is out of
   bounds without Michel's nod.
6. **Vault size accounting and reporting** — `status --disk` with per-item
   breakdown, for the close-out line a large quarantine is supposed to
   generate.
7. **`--json`** on `list` and `status`, for agents that would rather parse than
   scrape.
8. **A `restore --dry-run`** that verifies the payload and reports what would
   happen without moving anything.

## History

- **2026-08-15** — v0.2.0: warn, config, the derived ledger, `reindex`, and the
  two debts from v0.1.0's close-out paid. Untagged pending external review.
- **2026-08-15** — repository born; v0.1.0 designed, implemented, tested,
  documented, tagged, and installed. Same day as the `.env` deletion incident
  in `visual-forge-mcp` that motivated it, and the day Michel calibrated Rule
  32 to "in doubt, quarantine".
