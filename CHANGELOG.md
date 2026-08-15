# Changelog

All notable changes to `qshelf`. Format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); this project uses
[semantic versioning](https://semver.org/), with `VERSION` as the single source
of truth and the git tag derived from it.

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

[0.1.0]: https://github.com/michelabboud/qshelf/releases/tag/v0.1.0
