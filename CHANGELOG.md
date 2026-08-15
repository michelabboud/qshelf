# Changelog

All notable changes to `qshelf`. Format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); this project uses
[semantic versioning](https://semver.org/), with `VERSION` as the single source
of truth and the git tag derived from it.

## [0.2.0] — 2026-08-15

Michel's four verbs — *"store, warn, restore and purge"* — with **warn** added,
and SQLite joining as a derived record while the markdown stays the truth.

### Added

- **The warning channel.** `put`, `restore` and `close --outcome deleted` each
  emit one line naming the item, its original path, size, short hash, reason
  and who acted. Never contents (Rule 29): the event type carries a fixed
  field list, so what can leave the machine is a short list a reviewer can
  read rather than "whatever was in scope". `hold` does not announce — nothing
  left the vault.
- **`~/.quarantine/config.toml`**, the vault's only configuration:
  `[warn] backend = "stderr" | "telefox"`, with `[warn.telefox]` carrying
  `command`, `target` and an `args` template. Absent config means stderr only.
  The parser accepts a deliberately tiny TOML subset and **refuses what it does
  not understand, by line number** — it never skips a construct silently.
- **A telefox backend, disabled by default.** telefox has no CLI to measure:
  the workspace is a library whose only `main.rs` is a selftest tool, and its
  README says the facade does not exist yet
  ([report 0003](docs/reports/0003-telefox-fixture.md) records the
  measurement). Rather than guess a syntax, the invocation is an
  operator-supplied argument template with `{target}` and `{message}`; with no
  `{message}` the warning goes to the child's stdin, which is the better
  default anyway since `argv` is world-readable in `ps`. Everything downstream
  of the template is complete and tested against real stand-in processes.
- **`ledger.db`, a derived SQLite index** written by every verb and read by
  none of them, so it can never become load-bearing
  ([ADR 0004](docs/adr/0004-derived-ledger.md)). Schema carries
  `PRAGMA user_version` plus a DDL fingerprint test, so a schema that drifts
  without a deliberate version bump fails the build.
- **`qshelf reindex [--drop]`** — drops the database and rebuilds every row
  from the manifests on disk. This is the verb that proves the database is a
  build artifact: the test snapshots every query, deletes the file, rebuilds,
  and asserts the answers are identical.
- **`status` gained two lines**: `index:` (in step / stale / unreadable /
  absent — absence names itself) and `warn:` (the channel, named once, never
  nagged per operation).
- **`list` states its relationship to the index** — it always walks the
  filesystem, and says so when the index disagrees.

### Fixed

- **Two lanes racing on one item used to get "No such file or directory"**,
  which reads like a bug in the tool. A loser is now told what happened, and
  where the item went when that can be established. Widening this found two
  real defects that only a multi-process test could surface:
  - The atomic-write temp file was named `MANIFEST.md.tmp` with **no process
    id**, so two lanes writing outcomes into the same manifest shared one temp
    path — the first to `rename` consumed it and the second got a bare ENOENT
    while its directory still existed. Temp names now carry the pid, in both
    the manifest and the ledger writer.
  - The explanation covered only the `rename`. A loser can also die in the
    manifest write, or arrive at a destination the winner already occupies.
    Both are explained now; "refusing to merge two items" is kept for the case
    where *both* exist, which is a real hazard rather than a race.
- **`config.toml` and `ledger.db` now count as vault markers**, so writing a
  config before the first command no longer trips v0.1.0's vault-root guard.

### Verified rather than changed

- The **newline-in-a-name** defect was already fixed by v0.1.0's escaping
  commit. What was missing was proof across the class, so v0.2.0 adds tests
  for a leading-dash name, for newline + tab + pipe together, and for
  non-UTF-8 bytes. The first two round-trip byte-identically; the third is
  refused by law with the hand procedure named — the honest answer rather than
  a silent rename.

### Security

- The warning channel is **outbound only, structurally**
  ([ADR 0005](docs/adr/0005-one-direction-warn.md)): no response type exists in
  the module, the child's stdout and stderr are `Stdio::null`, and only the
  `ExitStatus` — an integer — is consulted. qshelf can delete files and runs
  unattended; a channel that could carry a message *in* would be a channel
  through which a compromised Telegram account could reach it. Inbound is not
  disabled, it is unrepresentable.
- A warn failure **never** blocks, rolls back, or changes an exit code.
- `rusqlite 0.40.2` + `bundled` vetted against RustSec on release day: no live
  advisories, vendored SQLite 3.53.2 (itself patched against the only 2026
  CVEs against that line), and it does not raise the 1.89 MSRV floor.

### Known limitations

- The telefox backend is inert until an operator supplies an `args` template,
  because the CLI it targets does not exist yet.
- Building now requires a C compiler (the vendored SQLite). Running does not.
- Database flows (`QUARANTINE.md` §3) remain a hand procedure. See ADR 0001.

## [0.1.0] — 2026-08-15

First release. Born the same day as the `.env` deletion incident that motivated
it, and implements `~/.claude/QUARANTINE.md` for files and directory trees.

### Added

- **`put <PATH> --reason <TEXT>`** — validate a single target, move it into
  `inbox/`, write `MANIFEST.md`, append to `INDEX.md`, and print the restore
  command as the final line of stdout. Flags: `--task`, `--system`, `--by`,
  `--dir`.
- **`list [--held|--closed|--db]`** — item, origin, age, payload size and
  reason, read from the manifests rather than the ledger.
- **`restore <ITEM> [--to <PATH>]`** — re-hash the payload, verify it against
  its manifest, move it back, record `outcome: restored`, and close the item.
- **`hold <ITEM>`** — deliberately keep an item quarantined; still recoverable.
- **`close <ITEM> [--outcome deleted --approved <TEXT>]`** — the only verb that
  destroys anything. Without `--outcome deleted` it closes an item whose
  payload is already gone.
- **`status`** — banner, per-state counts and sizes, oldest inbox item, ledger
  size.
- **`laws`** — the whole refusal catalogue, with each law's source. Works
  without a usable vault, because it is the verb that explains why.
- **Refusals with citations** — every refusal is one line naming the law it
  enforces and where that law is written down, and exits 2 having mutated
  nothing. Enforced: target must exist, no symlinks, directories need `--dir`,
  nothing inside the vault, not the vault root, nothing under `/tmp`, nothing
  inside a `.git` directory, no transcript or session stores, operator-declared
  denied prefixes, payload integrity, never overwrite, deletion needs approval,
  approval must name Michel, close needs an empty payload, item must exist,
  item state, and copy-verify failure.
- **`EXDEV` fallback** — where the vault is on another filesystem, copy →
  fsync → re-hash → compare → remove the original only on a match. A mismatch
  aborts with the original untouched and the partial copy removed.
- **Advisory locking** on `INDEX.md` via a dedicated lock file, so concurrent
  lanes cannot interleave ledger writes.
- **Layout assertion on every run** — the four state directories at `0700`,
  and a `README.md`/`INDEX.md` created only if absent. A vault found with
  group or other permission bits is tightened, with a warning.
- **Colour policy** matching the fleet: colour only on a TTY with `NO_COLOR`
  unset, plus `--no-color`.
- Environment: `QSHELF_ROOT`, `QSHELF_IDENTITY`, `QSHELF_DENY_PREFIXES`
  (additive only), `QSHELF_FORCE_EXDEV` (test and diagnostic hook).

### Fixed

Defects found and fixed during development, recorded per Rule 21:

- A file name containing a newline, a tab or a `|` could be quarantined but
  never restored: the raw character split the manifest field or the payload
  table row, so the manifest loaded with zero entries and `restore` refused
  its own record. Structured fields are now escaped rather than such names
  being refused — a name that hostile is exactly the kind of thing most likely
  to want quarantining — and the `restore:` fallback command uses ANSI-C
  quoting so it stays both one line and correct.
- A symlink planted in a state directory was treated as an item by `is_dir()`,
  which follows links, so the deleting verb could have followed one out of the
  vault. Item lookup now uses `symlink_metadata`.
- A `put` whose move failed left a claimed but empty item directory behind.
- A restored item kept an empty `payload/` directory in `closed/`;
  `QUARANTINE.md` §5 says `closed/` holds manifests only. The directory is now
  removed with `remove_dir`, which refuses a non-empty directory — so anything
  unexpectedly left behind stays visible instead of being swept away.
- A payload whose size disagreed with its manifest exited 2 as a refusal. Size,
  kind and entry-count disagreements are integrity failures and now exit 3,
  like hash mismatches.
- Detail labels were padded after being wrapped in ANSI escapes, so every
  aligned column broke the moment colour was enabled. Labels are now padded
  before styling.
- `status` counted the ledger's own format-documentation line as a ledger row,
  because that line contains the row separator. Rows are now recognised by
  starting with a date.

### Hardened after adversarial review

An independent review pass (opus, no shell — every finding reasoned and then
re-derived against the code before acting) produced twelve fixes, each with a
regression test in `tests/review_regressions.rs` or beside the code:

- **The `EXDEV` copy path removed the source without re-checking it.** A copy
  of a large tree takes minutes; anything written into the source during them
  existed in no copy and was deleted with it. The source is now re-described
  and compared before removal, under the `source-changed` law.
- **`never-overwrite` was a `stat` followed by `rename(2)`, which silently
  replaces its destination.** The destination is now claimed atomically —
  `O_EXCL` for a file, `mkdir` for a directory — so the guarantee no longer
  depends on winning a race.
- **`put` wrote the manifest after the move.** On a full disk — the likeliest
  failure for a vault, and one where `rename` succeeds because renames need no
  space — that left a payload whose origin was recorded nowhere. The manifest
  is written first, marked pending, and completed after.
- **`close --outcome deleted` destroyed the payload before recording the
  approval.** The outcome and verbatim attestation are now written first, and
  `close` additionally records whether the payload still matched its manifest
  at the moment it was destroyed.
- **The transcript exclusion evaporated when `HOME` was unset** (how agents
  routinely run) or when a component of the home path was a symlink. It now
  matches on path components.
- **`restore --to` obeyed no location laws**, so a payload could be handed
  back into `/tmp` or into the vault. It now runs the same checks as `put`.
- **`QSHELF_ROOT` was trusted absolutely.** Since the layout assertion chmods
  the root to `0700` on every invocation including `status`, a mistyped
  `QSHELF_ROOT=/home` would have locked every other user out of their home
  directory. A root is now adopted only if it is absent, empty, or
  recognisably a vault (`vault-root-unsafe`).
- **`..` resolved to the vault root as an item name**, because
  `Path::file_name()` returns `None` for it (`item-name-invalid`).
- **A non-UTF-8 file name was recorded lossily**, which would have restored the
  payload to a different path from the one it came from. Now refused
  (`name-must-be-utf8`); the hand procedure still works, since `mv` does not
  care what the bytes mean.
- **Manifests are now written atomically at `0600` and fsynced**, as the ledger
  already was. The truth should not be written more carelessly than the map.
- **`set_status` rewrote the trailing field of any line containing the item
  name**, including hand-written ledger notes.
- **Item allocation now runs under the ledger lock.**

Two review observations are accepted as designed rather than changed, and are
recorded here so they are not mistaken for oversights: the `--approved`
predicate is friction plus a verbatim audit record, not authentication (an
agent writing its own attestation clears it trivially — the control is that
the text is preserved for Michel to read); and a failed payload verification
has no `--force` escape, which is deliberate.

### Security

- File contents are never printed to stdout, stderr, or a manifest — name,
  path, size and hash only (Rule 29). Asserted by the integration tests, which
  quarantine files with known secret strings and fail if those strings appear
  anywhere in the output.
- The vault and everything the tool creates in it is `0700`/`0600`.
- Two dependencies, both vetted against the RustSec advisory database on
  2026-08-15 with no open advisories — see
  `docs/reports/0001-dependency-vetting.md`.

### Known limitations

- Database flows (`QUARANTINE.md` §3) remain a hand procedure; `db/` is listed
  and counted but no verb writes there. See ADR 0001.
- Requires Rust 1.89 or newer.
- `flock` is advisory: a process that never calls `lock()` can still write to
  `INDEX.md`. The vault is local by law, which keeps us clear of NFS `flock`
  unreliability.

[0.2.0]: https://github.com/michelabboud/qshelf/releases/tag/v0.2.0
[0.1.0]: https://github.com/michelabboud/qshelf/releases/tag/v0.1.0
