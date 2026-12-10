# qshelf

**Set files aside instead of deleting them.** `qshelf` is the mechanical
implementation of the fleet's quarantine procedure
([`QUARANTINE.md`](QUARANTINE.md) at the repository root — every CLI reads
it directly; Michel's Claude setup also binds it via his global Rule 32):
it validates a
target, moves it into `~/.quarantine`, records where it came from and why, and
prints the command that undoes the whole thing.

[![CI](https://github.com/michelabboud/qshelf/actions/workflows/ci.yml/badge.svg)](https://github.com/michelabboud/qshelf/actions/workflows/ci.yml)

Written by Michel Abboud. **MIT** (see [LICENSE](LICENSE)).

```bash
qshelf put .env --reason "the mtime contradicts the 'test output' story" --task gate10
```

```
validation — read-only, evaluated before anything moves
  target    /home/you/projects/visual-forge-mcp/.env
  kind      file · 956 B
  mtime     2026-08-09T05:05:56Z
  sha256    64c496087e2ae9f45512a595b504564defd59d2e04a518e702c99055cdd167d2
  git       IGNORED by `.gitignore:3:.env` — informational only, never authorization
  note      this looks secret-bearing — its contents are never printed, and the vault stays 0700 (Rule 29)
quarantine — the move, alone
  item      2026-08-15_visual-forge-mcp_gate10_01
  move      rename(2), atomic, same filesystem
record
  manifest  /home/you/.quarantine/inbox/2026-08-15_visual-forge-mcp_gate10_01/MANIFEST.md
  index     appended · status inbox
  fallback  mv /home/you/.quarantine/inbox/.../payload/.env /home/you/projects/visual-forge-mcp/.env
qshelf restore 2026-08-15_visual-forge-mcp_gate10_01
```

## Why it exists

On 2026-08-15 a review agent deleted `visual-forge-mcp`'s `.env`. The
decisive failure was not bad judgment about the file — it was a single command
that asked for the file's metadata, checked that git ignored it, deleted it,
and confirmed it was gone. The metadata said 956 bytes, last modified six days
earlier. That evidence contradicted the assumption the agent was acting on, and
it arrived *after* the `rm`.

Michel's calibration of Rule 32 that day: **in doubt, quarantine — recoverable,
no approval needed, keeps work moving.** `QUARANTINE.md` wrote down how. This
tool exists so those mechanics stop being shell composed on the fly by a
language model.

The division of labour is deliberate:

- **Judgment stays with the operator** — whether to set something aside, and
  the `--reason` that says why.
- **Mechanics live here** — validation, hashing, the atomic move, the manifest,
  the ledger, the lock.
- **Deletion takes a written attestation naming Michel**, recorded verbatim —
  `close --outcome deleted` refuses without one. Say what that is precisely:
  it is friction plus an audit record, **not** authentication. Any caller can
  write the string; what it buys is that the words are preserved for him to
  read, and that destroying something needs a deliberate sentence.

## Install

From a GitHub release — download, verify SHA-256 against the release's
`SHA256SUMS`, install. No build, no sudo:

```bash
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.ps1 | iex
```

Both accept a pinned version — `install.sh v0.5.0`, or for PowerShell
`& ([scriptblock]::Create((irm …/install.ps1))) -Version v0.5.0` (the
plain `irm | iex` form cannot take parameters) — and install to
`~/.local/bin` / `%LOCALAPPDATA%\Programs\qshelf`. Homebrew and
winget definitions are kept in [`packaging/`](packaging/) ready to publish.

From source instead:

```bash
cargo install --path .
qshelf status
```

Requires Rust **1.89** or newer (`std::fs::File::lock` was stabilised there)
and a C compiler at build time (the vendored SQLite). Nothing extra is needed
at runtime.

Direct dependencies, each vetted: `clap` and `sha2`
([report 0001](docs/reports/0001-dependency-vetting.md)), `rusqlite`
([report 0004](docs/reports/0004-rusqlite-vetting.md)), `clap_complete`
([report 0007](docs/reports/0007-clap-complete-vetting.md)), `clap_mangen`
and `roff` ([report 0009](docs/reports/0009-clap-mangen-vetting.md)), and
the OS crates' own `libc` ([report 0005](docs/reports/0005-libc-vetting.md))
and `windows-sys` ([report 0008](docs/reports/0008-windows-sys-vetting.md),
already transitive via clap before it became direct).

**Supported platforms: Linux, macOS and Windows** — in three honest tiers,
because qshelf's safety is not a layer above the filesystem, it *is* the
filesystem primitives, and they differ per OS ([ADR 0009](docs/adr/0009-platform-tiers-and-os-crates.md),
superseding the Windows refusal in ADR 0007). Linux gets the kernel-atomic
`renameat2(RENAME_NOREPLACE)` move. macOS and other Unixes take the
claim-and-verify fallback (an `O_EXCL` claim held open and re-verified,
not atomic). Windows renames through an exclusively held handle without
replace, which the filesystem refuses atomically when the name is taken,
with identity from
volume serial + 128-bit file id, owner-only access from an
inheritance-blocked DACL instead of `0700`/`0600` (on the vault and on
every payload in it), and deletion through held, identity-checked handles
([ADR 0013](docs/adr/0013-windows-acts-through-held-handles.md)). Every
move reports which tier it used. CI runs
the full suite on all three OSes (debug and release), and the release
publishes Linux x86_64, macOS arm64 + x86_64, and Windows x86_64 artifacts.
On any OS, a new vault on a FAT-family or RAM-backed filesystem is
refused before anything is created (law `vault-filesystem-unsupported`;
an existing vault there warns and keeps working): FAT/exFAT has
neither the file indexes nor the ACLs the guarantees rest on, and the
probe asks about the deepest existing ancestor, so a not-yet-created
root is judged by the volume it would land on. On Windows the vault
belongs on NTFS (or ReFS), and UNC vault roots are refused. Vaults are
single-OS — manifests store OS-native paths. `qshelf doctor` reports
the filesystem and the other platform guarantees on demand.

## The front door

Bare `qshelf` opens a curated page rather than a flag dump: the wordmark, the
verbs grouped by intent, the resolved vault path, and `close --outcome deleted`
set apart with its attestation requirement stated up front instead of buried in
`--help`. `qshelf --help` is still the exhaustive reference, and
`qshelf help <verb>` the per-verb one.

Colour follows the same contract as every other surface here — on for a real
terminal, off for `--no-color`, `NO_COLOR=1`, or a pipe, and never
load-bearing. `QSHELF_ASCII=1` swaps the block art for a plain wordmark.

## The verbs

| verb | what it does |
|---|---|
| `put <PATH> --reason <TEXT>` | Validate, move into `inbox/`, write the manifest, append the ledger, print the restore command. |
| `list [--held\|--closed\|--db]` | What is set aside: item, origin, age, payload size, reason. |
| `review [--state inbox\|held]` | Walk shelved items one item at a time: restore, hold, or leave. The close-out pass, without three commands per item. Never offers deletion. |
| `restore <ITEM> [--to <PATH>] [--dry-run]` | Verify the payload against its manifest and move it back. Never overwrites. `--dry-run` verifies and reports without moving. |
| `db <SOURCE> \|--pg <DATABASE> --reason <TEXT>` | A consistent copy of a database into `db/` (SQLite online backup or `pg_dump`), verified before publish. Source untouched. |
| `hold <ITEM>` | Reviewed, deliberately kept quarantined, still recoverable. |
| `close <ITEM> --outcome deleted --approved <TEXT>` | The only verb that destroys anything. Refuses without an attestation naming Michel. |
| `status` | The whole vault on one screen: counts, sizes, index state, warning channel. `--json` for agents. |
| `query [--system S] [--task T] [--state S] [--outcome X] [--since D] [--until D]` | Ask the derived index. Read-only; refuses without an index rather than faking one. |
| `report --since <DATE> [--until <DATE>]` | The close-out "Quarantined" section, generated from the manifests so it cannot drift from the vault. |
| `reindex [--drop]` | Rebuild the derived SQLite index from the manifests. |
| `completions <SHELL>` | Print shell completions (bash/zsh/fish/powershell/elvish) generated from the CLI definition. |
| `man <DIR>` | Write the man pages (`qshelf.1`, one per verb) into a directory, generated from the CLI definition. |
| `doctor [--json]` | Check this platform can keep the vault's guarantees: filesystem, owner-only access, INDEX drift, temp and symlink probes. Read-only; exits nonzero on a failing check. |
| `laws` | Every rule the tool enforces, and where it is written down. |

Full walkthrough: [docs/guides/usage.md](docs/guides/usage.md).

## What it refuses, and why

Every refusal is one line, cites the law it enforces, and exits **2**. Nothing
is mutated by a refused command.

```
refused: /tmp/probe — quarantine never involves /tmp — reboots eat it, so a file
there is neither safely kept nor safely taken [law: not-in-tmp · QUARANTINE.md §1 law 4]
```

`qshelf put` refuses a target that does not exist, a symlink (a link is not its
target), a directory without `--dir`, anything inside the vault or the vault
root itself, anything under `/tmp`, anything inside a `.git` directory,
transcript and session stores, and anything under an operator-declared
`QSHELF_DENY_PREFIXES`. `qshelf restore` refuses to overwrite whatever now sits
at the destination. `qshelf close` refuses to delete without approval.

`qshelf laws` prints the whole catalogue.

## The guarantees

- **Nothing is ever overwritten — by the kernel, not by a check.** Destinations
  are taken with `renameat2(RENAME_NOREPLACE)`, which makes "is it free?" and
  the rename one indivisible act. Where a filesystem lacks it, qshelf falls
  back to an `O_EXCL` claim held open and re-verified, and *says which method
  it used* rather than claiming a guarantee it did not get.
- **The file that was validated is the file that moves.** The target is held
  open from validation, so its inode cannot be recycled, and its identity is
  re-checked immediately before the move and before any removal. A swapped
  source is refused (`source-swapped`).
- **Move, never copy-then-delete.** `rename(2)` is atomic and keeps the
  original bytes, mtime and mode. The single exception is a vault on a
  different filesystem (`EXDEV`), where the copy is flushed, re-hashed and
  compared against the pre-move hash, and the original is removed *only* on a
  match. A mismatch aborts with the original untouched and the partial copy
  removed.
- **Validation cannot be skipped.** It is a separate function that returns a
  value the mover needs — the ordering is a compile-time dependency, not a
  convention. See [ADR 0002](docs/adr/0002-validation-before-mutation-is-a-type.md).
- **The destructive step is always alone.** One `rename`, or one
  `remove_dir_all` of `payload/`, and nothing else in that phase.
- **Contents are never printed.** Name, path, size and hash only — on stdout,
  on stderr, and in the manifest (Rule 29). The vault is `0700`, and a vault
  found looser than that is tightened with a warning.
- **Concurrent lanes cannot corrupt the ledger.** `INDEX.md` is written under
  an exclusive advisory lock; item directories are claimed with `mkdir`, which
  is atomic, so two lanes racing for the same sequence number cannot both win.
- **Nothing auto-expires.** An item nobody can explain gets restored, not
  deleted.
- **`QSHELF_ROOT` is not blindly obeyed.** Since the layout assertion tightens
  the root to `0700` on every run, a root that is neither absent, empty, nor
  recognisably a vault is refused rather than adopted.

**A malformed `config.toml` never blocks a verb.** It degrades to stderr-only
warnings with a loud, line-numbered explanation, and `put`, `restore` and the
rest carry on (ADR 0006). A notification setting must not be able to stand
between an operator and their own files.

**What the approval gate is, and is not.** `--approved` is friction plus a
verbatim audit record — not authentication. An agent writing its own
attestation clears the check trivially; the control that matters is that the
words are preserved, in the manifest, for Michel to read afterwards. Treat it
as a signature line, not a lock.

## The warning channel

Michel's four verbs are *store, warn, restore and purge*. A quarantine that
does not announce itself is a silent failure — the file is safe, but the
close-out report `QUARANTINE.md` §4 requires depends on somebody remembering.

`put`, `restore` and `close --outcome deleted` each emit one line on **stderr**:

```
qshelf put: 2026-08-15_x_gate10_01 · /home/you/projects/x/.env · 956 B ·
sha256:64c496087e2a · by you@host · reason: the mtime contradicts the story
```

Item, path, size, short hash, reason, who. **Never contents.**

A second backend can be added beside stderr — never instead of it — in
`~/.quarantine/config.toml`:

```toml
[warn]
backend = "telefox"        # or "stderr" (the default)

[warn.telefox]
command = "telefox"
target  = "dm:michel"
args    = ["send", "--to", "{target}", "--stdin"]
```

`{target}` is substituted. The warning itself always goes to the child's
**stdin** and never to argv, which is world-readable through `ps` — a template
containing `{message}` is a configuration error.

**The telefox backend is inert until you supply that `args` template**, because
telefox has no CLI yet — a library workspace whose README says the facade does
not exist. qshelf will not guess a command line; see
[docs/reports/0003-telefox-fixture.md](docs/reports/0003-telefox-fixture.md).

**One direction, structurally.** qshelf sends and never receives: there is no
response type in the warn module, the backend's stdout and stderr are
`Stdio::null`, and only the exit status — an integer — is consulted. A tool
that can delete files must not have a channel that could carry an instruction
in. Inbound is not disabled; it is unrepresentable
([ADR 0005](docs/adr/0005-one-direction-warn.md)).

**A warning failure never blocks anything.** It prints loudly, says
`THE QUARANTINE ITSELF SUCCEEDED`, and leaves the exit code alone.

## The derived index

`~/.quarantine/ledger.db` is a **build artifact, not a record**
([ADR 0004](docs/adr/0004-derived-ledger.md)). The manifests and `INDEX.md`
remain the truth — the documents you can read with `cat` in the worst hour.

- Every verb writes a row; **no verb reads one to decide anything.**
- A failed index write never fails an operation.
- `qshelf reindex` rebuilds it entirely from the manifests. A test snapshots
  every query, deletes the file, rebuilds, and asserts the answers are
  identical — which is what stops any fact from living only in SQL.

`qshelf status` says whether the index is in step, stale, unreadable, or
absent — comparing names, states and manifest fingerprints, not just row
counts. `qshelf reindex` is incremental (unchanged manifests keep their
rows), replaces a damaged ledger or mismatched schema without `--drop`,
and refuses — deleting nothing — while another process holds the ledger.
Delete it whenever you like; it costs nothing.

## Exit codes

| code | meaning |
|---|---|
| 0 | done |
| 1 | I/O or environment failure |
| 2 | **refused** — the laws forbid it, and nothing was mutated |
| 3 | **integrity failure** — bytes disagree with what the manifest recorded |

A caller should treat 2 as "the tool worked, and the answer is no", not as an
error to route around.

## Environment

| variable | effect |
|---|---|
| `QSHELF_ROOT` | Vault root. Defaults to `~/.quarantine`. Absolute paths only. **Refused** if it is under the system temp directory (`/tmp`, macOS `$TMPDIR`, `%TEMP%` on Windows), inside a git repository, on a FAT-family filesystem, `/`, `$HOME`, or a non-empty directory that is not recognisably a vault (a `.qshelf-vault` sentinel, or a complete pre-0.2.1 layout). Exists for tests and alternative volumes. |
| `QSHELF_IDENTITY` | Who is acting, recorded in manifests and the ledger. Defaults to `user@host`; `--by` overrides. |
| `QSHELF_DENY_PREFIXES` | Colon-separated extra prefixes to refuse. **Additive only** — it can never switch a built-in law off. |
| `QSHELF_FORCE_EXDEV` | Set to `1` to force the cross-filesystem copy path. Test and diagnostic hook; it can only make the tool more careful. |
| `QSHELF_TEST_SWAP_BEFORE_DELETE` | Test hook, **bounded**: a single file *name*, resolved against the payload directory that `close --outcome deleted` is about to destroy. It rewrites that one file so the pre-deletion re-check can be exercised; a value containing a path separator, a `..`, an absolute path, a symlink target, or a file with more than one hard link is ignored. The only file it can touch is a plain single-link file already scheduled for destruction, and touching it makes the deletion refuse. |
| `NO_COLOR` | Standard. Colour is also disabled when stdout is not a TTY, or with `--no-color`. |

## Where the bytes go

```
~/.quarantine/                 0700, outside every repo, never in /tmp
├── README.md                  orientation (qshelf writes one only if absent)
├── INDEX.md                   the ledger — one row per item, updated under flock
├── .qshelf-vault              the sentinel that says this IS a vault
├── config.toml                the operator's, optional — warning channel only
├── ledger.db                  DERIVED index, rebuildable, safe to delete
├── inbox/                     ACTIVE quarantine, awaiting review at close-out
│   └── 2026-08-15_repo_task_01/
│       ├── MANIFEST.md        provenance, hash, reason, restore command, outcome
│       └── payload/           the moved goods
├── held/                      reviewed, deliberately kept, still recoverable
├── closed/                    finished — manifests only, payload restored or approval-deleted
└── db/                        database dumps (hand procedure, QUARANTINE.md §3)
```

The directory an item sits in **is** its state; changing state is a `rename` of
that directory. There is no other record ([ADR 0001](docs/adr/0001-vault-layout-as-lifecycle.md)).

## For agents

```bash
qshelf put <path> --reason "<one honest sentence about the doubt>" --task <slug>
```

Then list the item and its restore command in the task's close-out report —
`QUARANTINE.md` §4 requires it. A refusal is the tool working; do not work
around it. Never run `close --outcome deleted` unless Michel has specifically
approved that item, and record his words verbatim in `--approved`.

## Documentation

- [docs/guides/usage.md](docs/guides/usage.md) — the full walkthrough
- [ARCHITECTURE.md](ARCHITECTURE.md) — the shape and the invariants
- [docs/adr/](docs/adr/) — decisions and the alternatives rejected
- [CHANGELOG.md](CHANGELOG.md) · [PROGRESS.md](PROGRESS.md)
- [`QUARANTINE.md`](QUARANTINE.md) — the procedure this tool mechanises, and the
  hand fallback for machines where the binary is absent
