# Architecture

`qshelf` is a small, single-process, stateless CLI. It has no daemon and makes
no network calls. Everything it knows is on the command line, in the
environment, or in the vault directory it is looking at.

Two things arrived in v0.2.0 that sound like exceptions and are not. There is a
configuration file, but it configures exactly one thing — where warnings go —
and its absence is the normal case. There is a SQLite database, but it is a
derived index that no verb reads to make a decision and that `qshelf reindex`
rebuilds from the markdown; delete it and nothing is lost. The tool's state
still lives entirely in directories and manifests.

This document describes the shape and, more importantly, the invariants. For
the reasoning behind the shape, read the ADRs in [docs/adr/](docs/adr/).

## Threat model — what qshelf defends against, and what it does not

Written after two review rounds produced findings at very different distances
from reality, and the triage line between them kept having to be re-derived.
It is stated once, here, and every subsequent judgement cites it.

**In model — qshelf is built to survive these:**

- **Accidents.** A confused operator or agent pointing a verb at the wrong
  path, a mistyped `QSHELF_ROOT`, a `..` in a programmatically composed
  destination, a config typo.
- **Hostile inputs.** File names containing newlines, tabs, pipes, leading
  dashes or control characters; manifests and configs that do not parse;
  paths that read like flags. These arrive routinely, because quarantining a
  suspicious file is the tool's entire purpose.
- **Concurrent lanes.** Several qshelf processes, cooperating but unaware of
  each other, racing on the same vault or the same item. `ARCHITECTURE`'s
  concurrency section treats this as the expected case, not the exotic one.
- **Crashes and interruptions.** A lane killed between any two steps, a full
  disk, a read-only mount, a power loss.

**Out of model — a malicious process running as the same user.**

Such a process does not need to trick qshelf: it can read, move and delete
every byte qshelf can, directly, with no qshelf involved. A `0700` vault is a
boundary against *other users*, not against its owner. Hardening qshelf against
its own uid buys nothing an attacker cannot route around in one syscall, and
the cost — fd-relative reimplementations of recursive operations, defensive
re-checks in every loop — would be paid in the complexity of a tool that has to
work correctly on the worst day of someone's week.

**How the line is applied.** A finding is *accident-reachable* if an ordinary
operator, an ordinary agent, or two cooperating lanes can produce it without
anyone intending harm. Those are fixed. A finding that requires an actor
deliberately racing qshelf to win a microsecond window is *adversary-only*:
those are **documented at the site**, in the code, so the next reader knows the
window is known rather than missed — and they are not chased.

Three consequences worth stating plainly, because they are real and permanent:

1. **POSIX has no "rename this inode" or "unlink this inode".** Every
   destructive step is ultimately by pathname, so a TOCTOU window between the
   final check and the act is irreducible. What the pinned handle in
   `validate.rs` buys is that the check is *meaningful*: it prevents inode
   recycling, so a swap is visible rather than masked by a reused number.
   **What the code actually does, stated rather than aspired to:** since the
   Q4 upgrade (ADR 0008), every destructive step is taken relative to a held
   parent descriptor — `renameat2`/`renameat`, `openat` claims, `unlinkat`
   removals, and an iterative fd-relative tree removal in `fsident.rs` — so a
   swapped parent component cannot redirect an act after its parent was
   opened. The re-verify-immediately-before-the-act discipline remains (the
   check and the act now share the held parent), as do the `INDEX.md` `flock`
   and atomic-`mkdir` claims that keep cooperating lanes from targeting one
   payload. The irreducible remainder is the terminal name lookup inside the
   held directory: POSIX has no rename-by-inode, so an actor deliberately
   racing its own uid to swap the final name in the microseconds before the
   syscall can still win that much — which is out of model above. Tree
   removal replays the descent from the held ancestor per visit instead of
   holding a descriptor per level, so depth costs time, not descriptors
   (the 1200-deep test runs on a 256 KiB stack). On Windows a tree
   removal holds every entry open with DELETE access before it deletes
   anything — directories without share-delete, so none can be renamed or
   replaced underneath — checks each one's identity through its own
   handle, and deletes each through that handle (`FileDispositionInfoEx`);
   a junction-redirected name fails its identity check and an entry held
   by someone else fails its open, both before the first deletion
   (ADR 0013). The no-replace move holds its source exclusively (DELETE
   access, no share-delete) and renames through that handle without
   replacing, so two lanes cannot both move one item; the destination name
   still resolves under a held directory handle.
2. **The `--approved` gate is friction plus an audit record, not
   authentication.** Any caller can write a string containing "Michel".
3. **`flock` is advisory**, so a process that never takes the lock can still
   write `INDEX.md`. The vault is local by law, which keeps us out of the NFS
   cases where it is worse.

## The one-paragraph version

A verb resolves its inputs, runs a **read-only validation phase** whose result
is a value, performs **one mutating operation** using that value, and then
**records** what happened. Validation cannot mutate and mutation cannot skip
validation, because the mover needs data only a completed validation produces.
That is global Rule 32 expressed as a type dependency rather than as a habit.

## Module map

```
src/
├── main.rs        CLI surface (clap), dispatch, exit codes. No decisions.
├── lib.rs         module tree and the crate-level invariant
├── laws.rs        the rules, as data — every refusal cites exactly one
├── error.rs       Error enum, Display, exit codes (2 refusal, 3 integrity)
├── vault.rs       root resolution, layout assertion, states, item naming
├── validate.rs    PHASE 1 — read-only inspection, and every refusal
├── platform.rs    the ONLY door to OS primitives (ADR 0009)
├── fsident.rs     compatibility names over crate::platform
├── crates/qshelf-os-api/     FileId, RenameOutcome, PortableMode (no OS deps)
├── crates/qshelf-os-unix/    renameat2/openat/fd-relative ops + modes (libc)
└── crates/qshelf-os-windows/ handles, by-handle rename and deletion, DACLs (windows-sys)
├── movefs.rs      PHASE 2 — the no-replace move, and the EXDEV staging path
├── manifest.rs    MANIFEST.md, in QUARANTINE.md's own field order
├── index.rs       INDEX.md, under an advisory flock
├── hash.rs        SHA-256 and deterministic payload description
├── timefmt.rs     UTC formatting, no calendar crate (ADR 0003)
├── style.rs       colour policy and the status banner
├── config.rs      ~/.quarantine/config.toml, a strict TOML subset
├── warn.rs        the OUTBOUND-ONLY warning channel (ADR 0005)
├── ledger.rs      the DERIVED SQLite index, rebuildable (ADR 0004)
└── cmd/           the verbs: put, list, review, restore, hold/close, db,
                   status, query, report, reindex, doctor — plus completions,
                   man and laws, which need no vault and run before it opens
```

Dependency direction is strictly downward: `cmd/` uses the mechanics, the
mechanics use `hash`/`timefmt`/`error`/`laws`, and nothing below `cmd/` prints
anything except two warnings that an operator must not miss.

## The three phases, per verb

| verb | phase 1 (read-only) | phase 2 (the sole mutation) | phase 3 (record) |
|---|---|---|---|
| `put` | stat, hash, pin identity, `git check-ignore`, every location law | one no-replace rename, or stage-verify-publish-remove on `EXDEV` | manifest, ledger append |
| `restore` | load manifest, resolve `--to` through put's resolver, apply every location law, re-hash and verify the payload | one no-replace rename back | outcome (naming the real destination), item → `closed/`, ledger status |
| `hold` | state check | item dir → `held/` | outcome, ledger status |
| `close --outcome deleted` | manifest readable, payload present AND verified against it, approval names Michel | `delete_payload(auth)` — the payload directory, nothing else | outcome + verbatim approval, item → `closed/`, ledger status |
| `reindex` | walk the manifests | rebuild the derived index | — |
| `list`, `status`, `laws` | everything | — | — |

Creating the item directory happens *before* phase 2 and is not part of it:
`mkdir` destroys nothing, and its atomicity is what makes concurrent sequence
allocation safe.

## Invariants

1. **No mutation before an evaluated validation.** Enforced structurally, and
   since v0.2.1 genuinely so: `validate::MoveAuthorization` and
   `DeletionAuthorization` have private fields, so they cannot be constructed
   outside that module, and `movefs::move_path` / `movefs::delete_payload`
   consume them **by value**.
   **The honest limit:** `put`'s authorisation comes from a `Validation` and is
   fully type-enforced. `restore`'s comes from `validate::authorize_restore`,
   which performs the manifest comparison *inside itself* — so the check cannot
   be skipped by its caller — but cannot prove its entry list came from an
   inspection. That is weaker, it has exactly one caller, and it is said here
   rather than rounded up.
   ([ADR 0002](docs/adr/0002-validation-before-mutation-is-a-type.md))
2. **The destructive step is alone.** Each phase-2 cell above is one call.
3. **Move, never copy-then-delete.** The `EXDEV` fallback is the sole
   exception: it stages (in an owner-only wrapper, files created `0600`),
   verifies, stamps the source, re-hashes it, stamps it again, publishes with
   a no-replace rename once every copied directory is flushed, and only then
   removes **exactly the stamped entries** — each re-checked (identity, size,
   mtime, ctime) immediately before its unlink, directories by plain `rmdir`.
   Anything written or created in the source after the check stays, and the
   command ends "copy published, source not removed" instead of exit 0.
   ([ADR 0010](docs/adr/0010-bounded-removal-on-the-copy-path.md))
   **The honest limit, corrected in v0.2.1:** failure leaves "nothing
   happened" in every case EXCEPT one — a *tree* whose source removal fails
   partway, which is measurably half-removed. Nothing is lost (the published
   copy is complete and verified, and its manifest is kept beside it), and the
   error says exactly what exists where, but "never half" was an aspiration
   rather than a fact and is no longer claimed.
4. **Nothing is ever overwritten**, and since v0.2.1 the guarantee comes from
   the kernel: `renameat2(RENAME_NOREPLACE)` performs the free-space check and
   the rename as one indivisible act. Where a filesystem lacks it the fallback
   is an `O_EXCL` claim held **open** and re-verified — narrower than a
   stat-and-hope, not atomic, and reported as such rather than glossed.
   `restore` refuses when something now sits where the original was;
   `ensure_layout` never rewrites an existing `README.md` or `INDEX.md`. A
   non-empty root is adopted only on a valid versioned sentinel — checked by
   TYPE and CONTENT, not by name — **or** on a complete pre-0.2.1 layout whose
   `INDEX.md` is a file and whose four state entries are directories, which is
   the documented migration path (README and CHANGELOG say the same).
4a. **The validated file is the file that moves.** The target is held open from
   validation onward, so its inode cannot be recycled, and identity is
   re-checked immediately before the move and before any `EXDEV` removal —
   through the one parent descriptor the move itself then uses. Note
   the reason for the open handle rather than a remembered file identity: a
   delete-then-create in the same directory very often reuses the freed inode,
   so remembered numbers alone would call an impostor the same file.
5. **Contents are never printed.** Name, path, size, hash — everywhere,
   including manifests (Rule 29). The vault is `0700`; a looser one is
   tightened, with a warning.
5a. **Integrity is content, kind and size — not mode.** The mode recorded at
   `put` is metadata: a changed one is named as drift and re-applied on
   restore, never a reason to refuse. Per-entry metadata a move may not carry
   (the platform security record; xattrs, ACLs, extra hard links,
   sparseness) is recorded in the manifest's optional entry-metadata table.
   ([ADR 0012](docs/adr/0012-mode-is-metadata-not-integrity.md))
5b. **The vault filesystem law binds creation.** A vault is never created on
   a FAT-family or RAM-backed filesystem; an existing one there gets a loud
   warning and keeps working, restore included. Network and passthrough
   mounts (WSL `drvfs`, `9p`, `fuseblk`, `nfs`, `cifs`) cannot be classified
   and are named when a vault is created on one. Known misses: the type of a
   Windows volume behind `drvfs`, and FAT behind a bare `fuseblk`.
   ([ADR 0011](docs/adr/0011-vault-filesystem-law-binds-creation.md))
6. **The directory is the state.** No cached or duplicated item state exists.
   ([ADR 0001](docs/adr/0001-vault-layout-as-lifecycle.md))
7. **The manifest is the truth; the ledger is the map.** A ledger row that does
   not match is a cosmetic defect, reported and not fatal. A manifest that
   cannot be read blocks deletion and is shown loudly by `list`.
8. **Refusals cite their law and mutate nothing.** One line, one law id, one
   source reference, exit 2.
8a. **Optional configuration can never block a core operation.** A malformed
    `config.toml` degrades to defaults with a loud warning; every verb
    proceeds. ([ADR 0006](docs/adr/0006-hand-rolled-config-that-degrades.md))
9. **The derived index is never load-bearing.** Every verb writes `ledger.db`;
   no verb reads it to decide anything. A failed index write cannot fail an
   operation, and `qshelf reindex` reconstructs the whole file from the
   manifests — proven by a test that snapshots the queries, deletes the file,
   rebuilds, and compares. ([ADR 0004](docs/adr/0004-derived-ledger.md))
10. **The warning channel cannot carry anything inwards.** No response type
    exists in `warn.rs`; the backend's stdout and stderr are `Stdio::null`;
    only an `ExitStatus` is consulted. A warn failure never blocks, rolls
    back, or changes an exit code.
    ([ADR 0005](docs/adr/0005-one-direction-warn.md))

## Concurrency model

Several lanes work on this machine at once, so two `qshelf` processes racing is
the expected case rather than the exotic one.

- **The ledger** is guarded by an exclusive advisory lock
  (`std::fs::File::lock`, i.e. `flock`) taken on a dedicated `.index.lock`
  file — *not* on `INDEX.md` itself, because a status update rewrites the
  ledger through a temp file and a `rename`, which swaps the inode a competitor
  would be holding. The lock is released on drop, including on panic and
  process death, so a crashed lane cannot wedge the vault.
- **Item names** are claimed with `mkdir`, which the kernel already serialises:
  `allocate_item_dir` computes the first free sequence across *all* states,
  then attempts creation, and an `AlreadyExists` means another lane won that
  number so the loser takes the next one. The scan itself additionally runs
  under the ledger lock, because it reads four directories in sequence and a
  concurrent state change mid-scan could otherwise hide a name from it.
- **Nothing else is shared.** Two lanes operating on different items never
  contend. Two lanes on the *same* item is an operator error that `rename`
  makes safe — and the loser is *told* what happened, naming the state the item
  moved to when that can be established, rather than being handed a bare
  ENOENT. Six racing processes are tested (`tests/debts.rs`); note that the
  atomic-write temp file carries the process id, without which two lanes
  writing one manifest would clobber each other's temp path.

Both properties are tested with real processes rather than threads
(`tests/concurrency.rs`), because `flock` is held per open file description and
means nothing between threads of one process.

## Failure shapes

| when it fails | what is left |
|---|---|
| Any refusal | Nothing touched. Exit 2. |
| Crash between the move and the manifest write | An item directory with a payload and no manifest. `list` shows it loudly; the payload is restorable by hand. |
| `EXDEV` copy that does not verify | Original untouched, partial copy removed, exit 3. |
| Source changed during an `EXDEV` copy | Detected before publication (`source-changed`); original untouched, copy removed, exit 3. |
| Source changed after the re-check of an `EXDEV` copy | Only the verified entries are removed; the changed or new ones stay, and the error says the copy was published and the source not (fully) removed. Nothing is lost. |
| Removal fails after a verified `EXDEV` copy | An explicit message naming both paths, rather than a bare I/O error that reads as "nothing happened". |
| Partial copy that cannot be removed | Original untouched; a warning names the partial copy for manual removal. |
| Ledger row missing on a status update | Reported in the verb's output; the manifest already carries the outcome. |
| Crash after an approved deletion but before the item reaches `closed/` | The manifest already records the outcome and the verbatim approval; the item sits in `inbox/` with an empty payload. `close <item>` finishes the move. Nothing is lost, because the payload was the thing being deliberately destroyed. |
| A deletion refused by the pre-deletion re-check | The payload survives, and the manifest says `deletion approved …, pending` — never `deleted`. The approval is durable; the claim of destruction is not made until it is true. |
| Payload mode changed in the vault | A warning names the drift; `restore` re-applies the recorded mode. |
| Vault on a FAT-family or RAM-backed filesystem | Creation refused (`vault-filesystem-unsupported`); an existing vault warns loudly on every open and every verb works. |
| Payload edited or corrupted in the vault | `restore` refuses with exit 3 rather than putting unverified bytes back. **`close --outcome deleted` also refuses** — approval attaches to the bytes the manifest describes, so changed bytes are bytes nobody approved destroying. |
| The source is swapped between validation and the move | Refused (`source-swapped`); nothing is moved or removed. |
| A destination appears during an `EXDEV` copy | The staged copy is discarded and the original is untouched — publication uses the same no-replace rename. |
| `config.toml` will not parse | A loud, line-numbered warning; the warning channel degrades to stderr and **every verb still works**. |
| A warning backend hangs | Killed after `timeout_secs`; the operation is unaffected and the exit code unchanged. |
| The derived index cannot be written | Reported on stderr; the operation succeeds and the exit code is unchanged. `status` then shows the index as stale. |
| The derived index is corrupt, damaged, or from a newer qshelf | Plain `reindex` replaces a file SQLite calls not-a-database or corrupt and upgrades a mismatched schema (said out loud); `--drop` forces it. A ledger another process holds (busy/locked), or one that cannot be read for another reason (permission, I/O, full disk), is refused and never unlinked — `--drop` included. Its journal and WAL go with it. No byte of payload is involved. |
| The warning channel fails | A loud line saying THE QUARANTINE ITSELF SUCCEEDED. Exit code unchanged, vault unchanged. |
| Two lanes act on one item | One wins. The losers are told what happened and where the item went, rather than handed an ENOENT. Nothing is merged, nothing is lost. |

## What it deliberately does not do

- **No live-database mutation flows.** `QUARANTINE.md` §3 (PostgreSQL
  renames, `sqlite3 .backup`, Redis `COPY`, config-line commenting) stays a
  hand procedure for anything that touches a running database. What qshelf
  does offer is the safe half: `qshelf db` puts a verified whole-file copy
  (SQLite online backup or `pg_dump`) into `db/`, provenance in its
  `INDEX.md` row, the source never moved or written.
  ([ADR 0001](docs/adr/0001-vault-layout-as-lifecycle.md))
- **No network, no telemetry, no datastore.** Rule 27, and the vault is private
  by law.
- **No `--force`.** A law with an off switch is a suggestion.
  `QSHELF_DENY_PREFIXES` adds refusals; nothing removes them.
- **No inbound anything.** The warning channel is send-only by construction,
  so qshelf can never be driven remotely through it. Remote control would need
  a different mechanism, a different ADR, and its own security review — which
  is the intended friction.
- **No configuration beyond the warning channel.** `config.toml` has exactly
  one section. The laws are not configurable, and the vault layout is not
  either.
- **No automatic expiry or cleanup.** Nothing in quarantine ages out. An item
  nobody can explain gets restored, not deleted.
- **No multi-path `put`.** One target per invocation, by construction — Rule 32
  wants an explicit literal target, and a verb that accepts a list is a verb
  that accepts a glob expansion.

## Testing shape

- **Unit tests** live beside the code they test: calendar vectors, hash vectors,
  shell quoting, ledger row parsing, the approval predicate, the copy-verify
  abort.
- **Integration tests** drive the real binary through a harness
  (`tests/common/mod.rs`) that owns a uniquely named base directory and never
  touches anything outside it. Vault bases live in the user cache directory
  (`qshelf-it-bases`; `QSHELF_IT_BASE` overrides) — never on tmpfs, under
  temp or inside a repository, all refused by law. Cross-device tests put the
  source workspace on `/dev/shm` where it exists, which provides a genuine
  `EXDEV`. `QSHELF_TEST_FILESYSTEM` exercises the filesystem law; it is
  honoured only for types the law refuses or warns about.
- **Concurrency tests** spawn real processes.
