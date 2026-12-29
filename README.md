# qshelf

**Set files aside instead of deleting them.**

[![crates.io](https://img.shields.io/crates/v/qshelf.svg)](https://crates.io/crates/qshelf)
[![CI](https://github.com/michelabboud/qshelf/actions/workflows/ci.yml/badge.svg)](https://github.com/michelabboud/qshelf/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/michelabboud/qshelf/blob/main/LICENSE)

`qshelf` is a small command-line quarantine. When you are not sure a file is
safe to delete, you shelve it instead. It validates the target, moves it into a
private vault (`~/.quarantine` by default), records where it came from and why,
and prints the one command that puts it back.

It is built for people **and for AI coding agents**: the judgment (whether to
set something aside, and why) stays with the caller, and every mechanical step
(hashing, the atomic move, the manifest, the ledger, the lock) lives in the
tool, so it is never improvised in a shell.

```bash
qshelf put .env --reason "the mtime contradicts the 'test output' story" --task gate10
```

```text
validation — read-only, evaluated before anything moves
  target    /home/you/projects/app/.env
  kind      file · 956 B
  mtime     2026-08-09T05:05:56Z
  sha256    64c496087e2ae9f45512a595b504564defd59d2e04a518e702c99055cdd167d2
  git       IGNORED by `.gitignore:3:.env` — informational only, never authorization
  note      this looks secret-bearing — its contents are never printed
quarantine — the move, alone
  item      2026-08-15_app_gate10_01
  move      rename(2), atomic, same filesystem
record
  manifest  /home/you/.quarantine/inbox/2026-08-15_app_gate10_01/MANIFEST.md
  index     appended · status inbox
qshelf restore 2026-08-15_app_gate10_01
```

## Install

From crates.io (needs Rust 1.89 or newer and a C compiler for the bundled
SQLite):

```bash
cargo install qshelf
```

Prebuilt binaries for Linux x86_64, macOS (arm64 and x86_64) and Windows
x86_64 are attached to every
[GitHub release](https://github.com/michelabboud/qshelf/releases). The install
scripts download one, verify its SHA-256 against the release's `SHA256SUMS`,
and install it without sudo:

```bash
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.ps1 | iex
```

Then check that this machine can keep the vault's guarantees:

```bash
qshelf doctor
```

## Why it exists

An AI review agent once deleted a project's `.env` in a single command that
asked for the file's metadata, checked that git ignored it, deleted it, and
confirmed it was gone. The metadata (956 bytes, modified six days earlier)
contradicted the agent's assumption that the file was disposable, but that
evidence arrived *after* the `rm`.

The rule that came out of it: **when in doubt, quarantine.** It is
recoverable, it needs no approval, and it keeps the work moving. `qshelf`
exists so the mechanics of that rule are code with tests, not shell composed on
the fly.

## The verbs

**Everyday**

- `qshelf put <PATH> --reason <TEXT>` validates the target, moves it into
  `inbox/`, writes the manifest, appends the ledger, and prints the restore
  command. Add `--dir` for a directory and `--task <SLUG>` to group items.
- `qshelf restore <ITEM>` verifies the payload against its manifest and moves
  it back. It never overwrites. `--to <PATH>` restores elsewhere, and
  `--dry-run` verifies without moving.
- `qshelf list` shows what is set aside: item, origin, age, size and reason.
  `--held`, `--closed` and `--db` show the other states.
- `qshelf status` puts the whole vault on one screen. `--json` is for agents.

**Review and record**

- `qshelf review` walks shelved items one at a time (restore, hold or leave).
  It never offers deletion.
- `qshelf hold <ITEM>` marks an item as reviewed and deliberately kept.
- `qshelf report --since <DATE>` prints a close-out summary generated from the
  manifests, so it cannot drift from the vault.
- `qshelf query` asks the derived index by system, task, state, outcome or
  date. It is read-only.
- `qshelf db <SOURCE>` (or `--pg <DATABASE>`) takes a consistent, verified copy
  of a SQLite or PostgreSQL database. The source is untouched.

**Maintenance**

- `qshelf doctor` checks the filesystem, owner-only access, ledger drift, and
  the temp and symlink probes. It exits nonzero on a failing check.
- `qshelf reindex` rebuilds the derived SQLite index from the manifests.
- `qshelf laws` prints every rule the tool enforces and where it comes from.
- `qshelf completions <SHELL>` and `qshelf man <DIR>` generate shell
  completions and man pages.
- `qshelf --llm-guide` prints the embedded guide for AI agents.

**The only destructive verb**

- `qshelf close --keep-days 3` previews verified inbox items older than
  72 hours. Review each eligible name and byte count. Repeat with
  `--exclude <ITEM>` for each additional item to protect. To apply, repeat
  the same preview arguments with `--plan <digest> --outcome deleted
  --approved "<Michel's words>"`. This permanently deletes the selected
  payloads. Each close keeps its manifest. See [retention](https://github.com/michelabboud/qshelf/blob/main/QUARANTINE.md#retention).
- `qshelf close <ITEM> --outcome deleted --approved <TEXT>` deletes a payload.
  It refuses without a written attestation naming the human owner, and it
  records those words verbatim in the manifest.

The full walkthrough is in the
[usage guide](https://github.com/michelabboud/qshelf/blob/main/docs/guides/usage.md).

## What it refuses

Every refusal is one line, names the law it enforces, mutates nothing, and
exits with code **2**.

```text
refused: /tmp/probe — quarantine never involves /tmp — reboots eat it, so a file
there is neither safely kept nor safely taken [law: not-in-tmp]
```

`qshelf put` refuses:

- a target that does not exist, or a symlink (a link is not its target);
- a directory without `--dir`;
- anything inside the vault, or the vault root itself;
- anything under the system temp directory or inside a `.git` directory;
- AI transcript and session stores;
- anything under a prefix you add with `QSHELF_DENY_PREFIXES`.

`qshelf restore` refuses to overwrite whatever now sits at the destination, and
`qshelf close` refuses to delete without an attestation.

## The guarantees

- **Nothing is overwritten, by the kernel rather than a check.** On Linux the
  move uses `renameat2(RENAME_NOREPLACE)`, which makes "is the name free?" and
  the rename one indivisible act. Elsewhere qshelf uses a weaker fallback and
  says which method it used.
- **The file that was validated is the file that moves.** The target is held
  open from validation, and its identity is checked again just before the move.
  A swapped file is refused.
- **Move, never copy-then-delete.** A rename keeps the original bytes, times
  and mode. Across filesystems the copy is flushed, re-hashed and compared
  before the original is removed; on a mismatch the original stays untouched.
- **Validation cannot be skipped.** The mover needs a value only validation
  returns, so the order is enforced by the compiler.
- **Contents are never printed**: only name, path, size and hash, on every
  output and in the manifest. The vault is owner-only (`0700` on Unix, an
  inheritance-blocked ACL on Windows).
- **Concurrent callers cannot corrupt the ledger.** The ledger is written under
  an exclusive lock, and item directories are claimed atomically.
- **Nothing expires on its own.** An item nobody can explain is restored, not
  deleted.

The attestation on `close` is friction plus an audit record, **not**
authentication: any caller can write the words. What it guarantees is that
destroying something takes a deliberate sentence, and that the sentence is
kept for the owner to read.

## Platforms

Linux, macOS and Windows are supported, in three honest tiers, because
qshelf's safety *is* the filesystem primitives and they differ per OS:

- **Linux** uses the kernel-atomic no-replace rename.
- **macOS and other Unixes** use an exclusive claim that is held open and
  re-verified. It is careful but not atomic, and the output says so.
- **Windows** renames through an exclusively held handle without replace,
  identifies files by volume serial and 128-bit file ID, and deletes only
  through identity-checked handles. The vault belongs on NTFS or ReFS.

On every OS, a new vault on a FAT-family or RAM-backed filesystem is refused,
because those lack the file identity and permissions the guarantees rely on.
CI runs the full test suite on all three systems, in debug and release.

## Warnings

`put`, `restore` and `close` each print one warning line on **stderr** (item,
path, size, short hash, who and reason), so a quarantine never happens
silently:

```text
qshelf put: 2026-08-15_x_gate10_01 · /home/you/projects/x/.env · 956 B ·
sha256:64c496087e2a · by you@host · reason: the mtime contradicts the story
```

You can add a second backend, a command that receives the warning on its
standard input (never as an argument, which other users could read through
`ps`), in `~/.quarantine/config.toml`:

```toml
[warn]
backend = "telefox"

[warn.telefox]
command = "telefox"
target  = "dm:you"
args    = ["send", "--to", "{target}", "--stdin"]
```

The channel is one-way by construction: qshelf discards the backend's output
and reads only its exit status, so nothing can send an instruction back into a
tool that can delete files. A failed warning is reported loudly and never
blocks the operation. A malformed `config.toml` is reported too, and never
stops a verb.

## Exit codes

- `0` means done.
- `1` means an I/O or environment failure.
- `2` means **refused**: the laws forbid it, and nothing was changed. Treat it
  as "the tool worked and the answer is no", not as an error to route around.
- `3` means an **integrity failure**: the bytes disagree with the manifest.

## Environment variables

- `QSHELF_ROOT` sets the vault root (default `~/.quarantine`). It must be an
  absolute path. It is refused under the system temp directory, inside a git
  repository, on a FAT-family filesystem, at `/` or `$HOME`, or in a non-empty
  directory that is not already a vault.
- `QSHELF_IDENTITY` names who is acting, as recorded in manifests (default
  `user@host`; `--by` overrides it).
- `QSHELF_DENY_PREFIXES` is a colon-separated list of extra prefixes to refuse.
  It can only add refusals, never remove a built-in one.
- `QSHELF_ASCII=1` replaces the block-art banner with a plain wordmark.
- `NO_COLOR` turns colour off. Colour is also off when output is not a
  terminal, or with `--no-color`.
- `QSHELF_FORCE_EXDEV` and `QSHELF_TEST_SWAP_BEFORE_DELETE` are bounded test
  hooks. They can only make the tool more careful. Details are in the
  [usage guide](https://github.com/michelabboud/qshelf/blob/main/docs/guides/usage.md).

## Where the bytes go

```text
~/.quarantine/          owner-only, outside every repo, never in /tmp
├── INDEX.md            the ledger: one row per item, written under a lock
├── .qshelf-vault       marks this directory as a vault
├── config.toml         optional; the warning channel only
├── ledger.db           derived index, rebuildable, safe to delete
├── inbox/              active quarantine, awaiting review
│   └── 2026-08-15_repo_task_01/
│       ├── MANIFEST.md provenance, hash, reason, restore command, outcome
│       └── payload/    the moved files
├── held/               reviewed and deliberately kept
├── closed/             finished: manifests only
└── db/                 database copies
```

The folder an item sits in **is** its state, and changing state is a rename of
that folder. The manifests and `INDEX.md` are the record, readable with `cat`;
`ledger.db` is only an index built from them, and no verb uses it to decide
anything.

## For AI agents

```bash
qshelf put <path> --reason "<one honest sentence about the doubt>" --task <slug>
```

List the item and its restore command in your close-out report. A refusal is
the tool working, so do not work around it. Never run
`close --outcome deleted` unless the human owner approved that specific item,
and put their words verbatim in `--approved`. `qshelf --llm-guide` prints the
full agent guide.

## Documentation

- [Usage guide](https://github.com/michelabboud/qshelf/blob/main/docs/guides/usage.md): the full walkthrough
- [Architecture](https://github.com/michelabboud/qshelf/blob/main/ARCHITECTURE.md): the shape and the invariants
- [Decision records](https://github.com/michelabboud/qshelf/tree/main/docs/adr): every decision, with the alternatives rejected
- [QUARANTINE.md](https://github.com/michelabboud/qshelf/blob/main/QUARANTINE.md): the procedure this tool mechanises, and the hand fallback
- [Changelog](https://github.com/michelabboud/qshelf/blob/main/CHANGELOG.md)

## License

MIT, by Michel Abboud. See
[LICENSE](https://github.com/michelabboud/qshelf/blob/main/LICENSE).
