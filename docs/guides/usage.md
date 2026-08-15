# qshelf — usage guide

## What it is and when to reach for it

`qshelf` is the mechanised version of `~/.claude/QUARANTINE.md`: it sets a
file or directory aside in a vault instead of deleting it. The principle
behind both the document and the tool is the same — under doubt, quarantine
instead of deleting. Whether a given file should be quarantined at all, and
why, is a judgment call that stays with the operator: the `--reason` flag
exists because that sentence must be written down, not skipped. `qshelf`
itself only enforces the mechanics — validate first, move once, record
always — and it enforces them the same way every time, whoever is running
it. Final deletion out of the vault is a separate, harder step and it stays
with Michel: nothing in this tool deletes anything without an approval
attestation that names him.

Reach for it whenever you are about to remove something and are not
completely sure it is safe to remove — a suspicious `.env`, a stray backup,
a directory nobody can explain. Quarantine converts that decision from
irreversible to recoverable, and it costs one command.

## Install

```
cargo install --path .
```

run from the repository root. This builds the release binary and installs
it as `qshelf` on your `$PATH` (typically `~/.cargo/bin/qshelf`).

## Where the vault lives

By default the vault is `~/.quarantine`, exactly as `QUARANTINE.md` §2
describes: a single root, mode `0700`, holding `inbox/`, `held/`, `closed/`
and `db/`. `qshelf` creates this layout on first run and tightens
permissions if it finds them loosened.

Set `QSHELF_ROOT` to point the vault somewhere else. This override exists
for two reasons, and only two: tests, so a test run never touches the real
`~/.quarantine`; and alternative volumes, when the default disk is not
where quarantined bytes should live (a separate encrypted volume, for
example). It is not a way to have multiple "real" vaults for convenience —
one machine should have one vault that every task consults, or the ledger
stops meaning anything.

## The five-minute tour

Everything below is a real, captured run against a scratch vault:

```
export QSHELF_ROOT=/dev/shm/qshelf-guide-demo/vault
mkdir -p /dev/shm/qshelf-guide-demo/work
```

Put a file aside:

```
$ qshelf put /dev/shm/qshelf-guide-demo/work/.env \
    --reason "old dev token left in repo root, unsure if still used" \
    --task guide-demo --system qshelf-guide
validation — read-only, evaluated before anything moves
  target    /dev/shm/qshelf-guide-2925052/work/.env
  kind      file · 34 B
  mtime     2026-08-15T12:27:56Z
  sha256    dfe2a8878920ad60decdfe1599f0e4631c920e363c78e45327edde0eb6c00dc8
  git       not evaluated (target is not inside a git repository)
  note      this looks secret-bearing — its contents are never printed, and the vault stays 0700 (Rule 29)
quarantine — the move, alone
  item      2026-08-15_qshelf-guide_guide-demo_01
  move      rename(2), atomic, same filesystem
record
  manifest  /dev/shm/qshelf-guide-2925052/vault/inbox/2026-08-15_qshelf-guide_guide-demo_01/MANIFEST.md
  index     appended · status inbox
  fallback  mv /dev/shm/qshelf-guide-2925052/vault/inbox/2026-08-15_qshelf-guide_guide-demo_01/payload/.env /dev/shm/qshelf-guide-2925052/work/.env
qshelf restore 2026-08-15_qshelf-guide_guide-demo_01
```

Note the three phases printed in order — validation, the move, the record —
because that order is the point: the operator sees that nothing moved until
it was inspected, and the move itself is one line, one atomic `rename(2)`.

List what is set aside:

```
$ qshelf list
inbox — 1 item

2026-08-15_qshelf-guide_guide-demo_01
  from   /dev/shm/qshelf-guide-2925052/work/.env
  age    3s  ·  payload 34 B
  reason old dev token left in repo root, unsure if still used
```

Put it back:

```
$ qshelf restore 2026-08-15_qshelf-guide_guide-demo_01
validation — read-only
  item      2026-08-15_qshelf-guide_guide-demo_01
  payload   1 entry verified against the manifest
  to        /dev/shm/qshelf-guide-2925052/work/.env
restored
  move      rename(2), atomic, same filesystem
  manifest  outcome: restored 2026-08-15
  item      moved to /dev/shm/qshelf-guide-2925052/vault/closed/2026-08-15_qshelf-guide_guide-demo_01
/dev/shm/qshelf-guide-2925052/work/.env
```

The last line is the file's path, printed once, so a script piping this
output can grab exactly where the file landed.

## Every verb

### `put`

`qshelf put <PATH> --reason "<sentence>" [--task <slug>] [--system <name>] [--by <who>] [--dir]`

Sets exactly one path aside: validates it read-only, moves it into a fresh
`inbox/` item directory, writes the manifest, appends the ledger row.
`<PATH>` takes no globs by design — the shell must not be able to hand this
verb more than one target. `--reason` is required and is recorded verbatim;
it is the one sentence that carries the operator's judgment for why this
file is in doubt. `--task` names the item directory's task slug (default
`adhoc`); `--system` names the repository or system slot (default: the
target's git repository name, else its containing directory's name).
`--by` overrides the recorded identity (default `$QSHELF_IDENTITY`, else
`user@host`). `--dir` is required to quarantine a directory, because moving
a directory moves the whole tree and that must be asked for explicitly.

Refusals: `target-must-exist`, `no-symlinks`, `dir-needs-flag`,
`not-in-vault`, `not-vault-root`, `not-in-tmp`, `not-in-git-dir`,
`no-transcripts`, `denied-prefix`.

### `list`

`qshelf list [--held | --closed | --db]`

Lists items in one state, `inbox/` by default. Reads each item's manifest
directly rather than the ledger, because the manifest is the source of
truth; a manifest that fails to parse is still shown, with a loud warning,
because an item nobody can explain must stay visible rather than silently
drop out of the listing.

No refusals — read-only.

### `restore`

`qshelf restore <ITEM> [--to <path>]`

Puts an item's payload back where it came from (the `original_path`
recorded in its manifest), or to an alternative path given via `--to`. Works
on items in `inbox/` or `held/`; a `closed/` item has already had its
payload restored or destroyed and cannot be restored again. The payload is
re-hashed and compared against the manifest before the move — if the bytes
in the vault no longer match what was recorded, restore refuses rather than
handing back something it cannot prove is the original. Restoring never
requires approval.

Refusals: `item-must-exist`, `item-state` (closed item, or empty payload),
`payload-integrity`, `never-overwrite` (something already occupies the
destination — pass `--to` instead of ever overwriting it).

### `hold`

`qshelf hold <ITEM>`

Moves an item from `inbox/` to `held/`: still uncertain, still fully
recoverable, no longer sitting in the inbox that a close-out review has to
work through. Free — it destroys nothing and needs no approval.

Refusals: `item-must-exist`, `item-state` (already held, or already closed).

### `close`

`qshelf close <ITEM> [--outcome deleted --approved "<attestation>"]`

Finishes an item. Called with no `--outcome`, it only succeeds when the
item's payload is already empty (typically because someone used the hand
procedure's `mv` to restore it on a machine without the binary) — it then
just records the item as closed. Called with `--outcome deleted`, it is the
only verb in this tool that destroys anything: it requires `--approved`
with an attestation that is at least eight characters long and contains the
word "Michel", recorded verbatim in the manifest, and only then removes the
payload. The manifest itself is never deleted — it moves to `closed/` and
outlives the payload as the audit trail.

Refusals: `item-must-exist`, `item-state` (already closed, or an unknown
`--outcome` value, or `--outcome deleted` on an already-empty payload),
`close-needs-empty-payload` (no `--outcome`, but the payload is not empty —
restore it first or delete it with approval), `deletion-needs-approval`
(`--outcome deleted` with no `--approved`), `approval-names-michel` (the
attestation is too short or does not name him).

### `status`

`qshelf status`

A one-screen summary: item counts and disk usage per state, the oldest item
still sitting in `inbox/` with its reason, and the ledger's row count. Fully
read-only, deliberately incapable of mutating anything beyond the layout
assertion every invocation performs (creating missing state directories,
tightening loose permissions) — this is the verb to run to check the vault
is alive without risking a side effect.

No refusals.

### `laws`

`qshelf laws`

Prints every law this tool enforces: its id, its one-line statement, and
the section of `QUARANTINE.md` or the global rules it comes from. Works
without opening the vault, so it still works on a machine where the vault
cannot be created — it is the verb that explains why everything else
refused.

No refusals — it cannot fail short of a broken terminal.

## The lifecycle

A state is not a field in a database; it is a directory. Moving an item
between states is a `rename(2)` of its directory, so there is never a
status value that can disagree with where the bytes actually live.

```
                 put                    close (--outcome deleted, approved)
   [original] ────────▶  inbox/  ──┬──▶  closed/  (payload gone, manifest remains)
                            │       │
                       hold │       │ restore
                            ▼       │
                          held/ ────┘
                            │
                            └──────────▶ restore ──▶ closed/ (payload restored)
```

`inbox/` is active quarantine awaiting review. `held/` is reviewed and
deliberately kept, still fully recoverable. `closed/` holds manifests, not
goods — the payload is gone either because it was restored or because it
was deleted with approval, and the manifest's `outcome` line says which.
`db/` is the same lifecycle for database dumps and copies (see
`QUARANTINE.md` §3). No `qshelf` verb writes into `db/` — it is listed,
counted, and searched, but items only arrive there by hand. The tool has no
database awareness whatsoever: point `put` at a `.sqlite` file and it will
move that file like any other, with no idea whether a service has it open.
Deciding that is your job, and §3 is where the procedure for it lives.

## Exit codes

| code | meaning |
|---|---|
| 0 | ok — the verb did what it was asked |
| 1 | ordinary error — I/O failure, bad environment, nothing to do with the laws |
| 2 | refusal — a law forbade the operation; nothing was mutated |
| 3 | integrity failure — a hash did not match what the manifest recorded |

A caller should treat these differently. Exit 1 is a bug or an environment
problem to fix and retry. Exit 2 is the tool working exactly as intended —
it means a human or an agent asked for something the laws forbid, and the
answer is to change the request (different flags, a different target),
never to route around the refusal. Exit 3 means the bytes in the vault no
longer provably match what was recorded, which is never routine — it means
stop and investigate, not retry the same command.

## Every environment variable

- **`QSHELF_ROOT`** — relocates the vault. Default `~/.quarantine`. Exists
  for tests (so they never touch the real vault) and for alternative
  volumes; not a way to run several "real" vaults.
- **`QSHELF_IDENTITY`** — the identity recorded as `by` in manifests and the
  ledger, when `--by` is not passed. Falls back to `user@host` if unset.
- **`QSHELF_DENY_PREFIXES`** — colon-separated path prefixes that `put`
  refuses, on top of the built-in laws. Additive only: it can add
  restrictions, and it can never switch a built-in law off. There is no
  environment variable that relaxes what `qshelf` refuses.
- **`QSHELF_FORCE_EXDEV`** — set to `1` to force every move onto the
  cross-filesystem copy-verify-remove path, even when a plain `rename(2)`
  would work. A test and diagnostic hook only, documented so it is never
  mistaken for a real fault: it can only make a move more careful (an extra
  hash comparison), never less.
- **`NO_COLOR`** — when set (to anything), disables ANSI colour, matching
  the `NO_COLOR` convention used across the fleet. `--no-color` does the
  same thing explicitly and wins even on a TTY. Colour is never load-bearing
  — a plain-text run says everything the coloured one says.

## The refusal catalogue

Every refusal cites exactly one of these law ids — get the exact wording at
any time with `qshelf laws`.

| law id | what it means | do instead |
|---|---|---|
| `target-must-exist` | validation runs before any move, and a target that cannot be stat'd cannot be validated | check the path; a target that vanished between typing and running the command must be re-verified, not assumed |
| `no-symlinks` | a symlink is not its target; quarantining one would move something other than what you pointed at | quarantine the file the link points at, or just `rm` the link itself |
| `dir-needs-flag` | quarantining a directory moves the whole tree, so that scope must be asked for explicitly | re-run with `--dir` once you mean the whole tree |
| `not-in-vault` | the path is already inside the vault | use `restore`, `hold`, or `close` to move it between states, not `put` |
| `not-vault-root` | the vault root itself is never a quarantine target | not applicable — this path is structurally excluded |
| `not-in-tmp` | quarantine never involves `/tmp`; a reboot eats it, so nothing there is safely kept or safely taken | move the file out of `/tmp` first if it is worth keeping, or just delete it — `/tmp` was never durable |
| `not-in-git-dir` | paths inside a `.git` directory are repository internals | repair the repository with `git`, never by moving files out of `.git` by hand |
| `no-transcripts` | transcripts and session stores are a standing exclusion, never quarantined or removed | leave them where they are |
| `denied-prefix` | the path sits under a prefix the operator added to `QSHELF_DENY_PREFIXES` | respect the operator's own added restriction, or unset it if it no longer applies |
| `payload-integrity` | the payload in the vault no longer hashes to what its manifest recorded | investigate before trusting or restoring the file — something changed it after quarantine |
| `never-overwrite` | something now occupies the restore destination | pass `--to <alt-path>` rather than clobbering whatever is there |
| `deletion-needs-approval` | final deletion requires a written attestation naming Michel | get his approval, then pass it via `--approved` |
| `approval-names-michel` | the attestation was too short or generic to be auditable | write a real sentence that names him, not just "approved" |
| `close-needs-empty-payload` | closing without `--outcome deleted` is only for items whose payload is already gone | restore the item first, or close it with `--outcome deleted --approved …` |
| `item-must-exist` | no item by that name exists in any state | check `qshelf list` (and `--held`, `--closed`, `--db`) for the exact name |
| `item-state` | the item is not in a state this verb can act on (e.g. restoring a closed item) | check which state it is in and use the verb that applies there |
| `copy-verify-failed` | a cross-filesystem copy did not hash-match the original | the original was left untouched; re-run once the underlying storage issue is understood |

## For agents

An LLM agent should reach for `qshelf` exactly when `QUARANTINE.md` says to
quarantine rather than delete: any file the agent is unsure about, before
any destructive action on it. The shape is:

```
qshelf put <path> --reason "<one honest sentence>" --task <slug>
```

Write the reason as the actual doubt that triggered the quarantine — not
"cleanup" or "unused file", but the real judgment call, e.g. `"looks like a
stale credential, last modified before the current owner joined"`. `--task`
should match whatever slug the agent is already using for its task's
close-out report, so the item directory name and the report cross-reference
cleanly.

A refusal (exit code 2) is the tool working, not an error to route around.
If `qshelf put` refuses, the correct response is to re-evaluate — pick a
different target, add the missing flag, or accept that this particular path
is one `qshelf` will never touch (`/tmp`, `.git` internals, transcripts) —
never to fall back to `rm`, `mv` to some ad hoc location, or any other way
of achieving the same removal outside the tool's laws.

Per `QUARANTINE.md` §4, every item quarantined during a task must be listed
in that task's close-out report — item name, original path, and the restore
command `qshelf put` prints on its last line. This is true whether the item
ends up staying in `inbox/`, moved to `held/`, or restored before the task
ends; the report is what keeps quarantine from becoming a silent-failure
graveyard.

## When qshelf is absent

On a machine where `qshelf` is not installed, or where invoking it is not
possible, fall back to the hand procedure in `~/.claude/QUARANTINE.md`
directly: the read-only validation step (`stat`, `sha256sum`, `git
check-ignore -v`) run alone and evaluated, then `mkdir -p -m 700
~/.quarantine/inbox/<item-dir>/payload`, then `mv` the target into it as the
sole mutating command, then write `MANIFEST.md` by hand following the
template in `QUARANTINE.md` §2. `qshelf` is a mechanisation of that
procedure, not a replacement for understanding it — the document is the
source of truth if the two ever disagree.
