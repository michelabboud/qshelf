# qshelf

**Set files aside instead of deleting them.** `qshelf` is the mechanical
implementation of the fleet's quarantine procedure
(`~/.claude/QUARANTINE.md`, referenced by global Rule 32): it validates a
target, moves it into `~/.quarantine`, records where it came from and why, and
prints the command that undoes the whole thing.

Written by Michel Abboud. **Proprietary — All Rights Reserved** (see
[LICENSE](LICENSE)).

```bash
qshelf put .env --reason "the mtime contradicts the 'test output' story" --task gate10
```

```
validation — read-only, evaluated before anything moves
  target    /home/michel/projects/visual-forge-mcp/.env
  kind      file · 956 B
  mtime     2026-08-09T05:05:56Z
  sha256    64c496087e2ae9f45512a595b504564defd59d2e04a518e702c99055cdd167d2
  git       IGNORED by `.gitignore:3:.env` — informational only, never authorization
  note      this looks secret-bearing — its contents are never printed, and the vault stays 0700 (Rule 29)
quarantine — the move, alone
  item      2026-08-15_visual-forge-mcp_gate10_01
  move      rename(2), atomic, same filesystem
record
  manifest  /home/michel/.quarantine/inbox/2026-08-15_visual-forge-mcp_gate10_01/MANIFEST.md
  index     appended · status inbox
  fallback  mv /home/michel/.quarantine/inbox/.../payload/.env /home/michel/projects/visual-forge-mcp/.env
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
- **Final deletion stays with Michel** — `close --outcome deleted` refuses
  without a written attestation naming him, recorded verbatim.

## Install

```bash
cargo install --path .
qshelf status
```

Requires Rust **1.89** or newer (`std::fs::File::lock` was stabilised there).
Two dependencies, both vetted: `clap` and `sha2` — see
[docs/reports/0001-dependency-vetting.md](docs/reports/0001-dependency-vetting.md).

## The verbs

| verb | what it does |
|---|---|
| `put <PATH> --reason <TEXT>` | Validate, move into `inbox/`, write the manifest, append the ledger, print the restore command. |
| `list [--held\|--closed\|--db]` | What is set aside: item, origin, age, payload size, reason. |
| `restore <ITEM> [--to <PATH>]` | Verify the payload against its manifest and move it back. Never overwrites. |
| `hold <ITEM>` | Reviewed, deliberately kept quarantined, still recoverable. |
| `close <ITEM> --outcome deleted --approved <TEXT>` | The only verb that destroys anything. Refuses without an attestation naming Michel. |
| `status` | The whole vault on one screen. |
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

**What the approval gate is, and is not.** `--approved` is friction plus a
verbatim audit record — not authentication. An agent writing its own
attestation clears the check trivially; the control that matters is that the
words are preserved, in the manifest, for Michel to read afterwards. Treat it
as a signature line, not a lock.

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
| `QSHELF_ROOT` | Vault root. Defaults to `~/.quarantine`. Absolute paths only, and refused unless absent, empty, or already a vault. Exists for tests and alternative volumes. |
| `QSHELF_IDENTITY` | Who is acting, recorded in manifests and the ledger. Defaults to `user@host`; `--by` overrides. |
| `QSHELF_DENY_PREFIXES` | Colon-separated extra prefixes to refuse. **Additive only** — it can never switch a built-in law off. |
| `QSHELF_FORCE_EXDEV` | Set to `1` to force the cross-filesystem copy path. Test and diagnostic hook; it can only make the tool more careful. |
| `NO_COLOR` | Standard. Colour is also disabled when stdout is not a TTY, or with `--no-color`. |

## Where the bytes go

```
~/.quarantine/                 0700, outside every repo, never in /tmp
├── README.md                  orientation (qshelf writes one only if absent)
├── INDEX.md                   the ledger — one row per item, updated under flock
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
- `~/.claude/QUARANTINE.md` — the procedure this tool mechanises, and the
  hand fallback for machines where the binary is absent
