# qshelf — usage guide

## What it is and when to reach for it

`qshelf` is the mechanised version of the set-aside procedure in
[`QUARANTINE.md`](../../QUARANTINE.md) at the repository root: it sets a
file or directory aside in a vault instead of deleting it. The principle
behind both the document and the tool is the same — under doubt, quarantine
instead of deleting. Whether a given file should be quarantined at all, and
why, is a judgment call that stays with the operator: the `--reason` flag
exists because that sentence must be written down, not skipped. `qshelf`
itself only enforces the mechanics — validate first, move once, record
always — and it enforces them the same way every time, whoever is running
it. Final deletion out of the vault is a separate, harder step: nothing in this
tool deletes anything without an approval attestation that names Michel. Be
precise about what that gate is, though — it is **friction plus an audit
record, not authentication**. Any caller can write a string containing
"Michel"; what the attestation buys is that the words are preserved verbatim
in the manifest for him to read afterwards, and that destroying something
requires a deliberate sentence rather than a flag.

Reach for it whenever you are about to remove something and are not
completely sure it is safe to remove — a suspicious `.env`, a stray backup,
a directory nobody can explain. Quarantine converts that decision from
irreversible to recoverable, and it costs one command.

## Install

From a GitHub release — download, SHA-256 verified against the release's
`SHA256SUMS`, installed without building:

```
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.sh | sh
```

```
# Windows (PowerShell)
irm https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.ps1 | iex
```

Both accept a pinned version and stage the candidate beside the
destination, proving it runs and reports the expected version before
replacing anything — a failed upgrade never destroys a working install.
`install.sh` also keeps the binary it replaces as `qshelf.bak-<version>`
beside the new one, refuses to install an older version over a newer one
unless given `--force` (`curl … | sh -s -- --force v0.4.0`), and removes
its staged candidate on every exit path.

What the checksum proves: the digest comes from the same release as the
archive, so a match proves the download arrived intact — not who
published it. Trust in the publisher rests on HTTPS to github.com and the
repository's access control.
Or build from source, run from the repository root:

```
cargo install --path .
```

run from the repository root. This builds the release binary and installs
it as `qshelf` on your `$PATH` (typically `~/.cargo/bin/qshelf`).

Building now needs a C compiler on `$PATH` (`cc` or equivalent): the derived
ledger (see below) uses `rusqlite` with the `bundled` feature, which compiles
its own vendored SQLite rather than depending on whatever `libsqlite3` a
machine happens to have. That cost is paid once, at build time. Running the
installed binary needs nothing extra — the SQLite it built is linked in.

Shell completions are generated from the CLI definition itself, so they
cannot drift from the verbs: `qshelf completions bash >> ~/.bashrc`-style
sourcing (or your shell's completions directory) for bash, zsh, fish,
powershell, or elvish.

## Where the vault lives

By default the vault is `~/.quarantine`, exactly as `QUARANTINE.md` §2
describes: a single root, mode `0700`, holding `inbox/`, `held/`, `closed/`
and `db/`. `qshelf` creates this layout on first run and tightens
permissions if it finds them loosened. On Windows the default is
`%USERPROFILE%\.quarantine` and "owner-only" is an inheritance-blocked
DACL rather than mode bits; the vault must live on NTFS or ReFS (see
ADR 0009). On every OS a vault is refused at creation on a FAT-family
filesystem or a RAM-backed one (`tmpfs`, `ramfs`) (law
`vault-filesystem-unsupported`): FAT has neither ACLs nor stable file
identity, and a RAM-backed vault is emptied at the next reboot. The law
binds creation only (ADR 0011): a vault that already lives there warns
loudly on every run and every verb keeps working, restore included, so
you can move its contents out. `qshelf doctor` names your filesystem and
warns on network or passthrough mounts it cannot vouch for.
On Linux, new vaults also refuse Windows drives mounted via WSL
(`drvfs`, including host drives identified under `9p`) and unresolved
`fuseblk` mounts and their subtypes. Use a local ext4 vault or native Windows storage.
Existing vaults remain accessible with a warning. See ADR 0016.
On macOS, the inventory records extended ACL presence. If the ACL query fails, qshelf warns and keeps other available metadata. A copy across
filesystems may lose that ACL, so check destination permissions.
The temp law likewise covers the platform's own temp roots: `/tmp` and
the canonical system temp directory (macOS `$TMPDIR` included), plus
`%TMP%`/`%TEMP%` on Windows. `QSHELF_DENY_PREFIXES` splits on `:` on
Unix and `;` on Windows, like PATH.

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
drop out of the listing. It also states its relationship to the derived
index (see "The derived index" below): the count it prints is always the
filesystem's, and if `ledger.db` disagrees it says so — "the derived index
says N — it is stale; `qshelf reindex`" — rather than staying silent about
the disagreement.

No refusals — read-only.

`list --db` shows both kinds of thing that live in `db/`: database copies
made by `qshelf db` (plain files, with the source and reason taken from
their `INDEX.md` row) and hand-quarantined database items (directories,
`QUARANTINE.md` §3). An item whose manifest is unreadable says what its
payload directory actually holds — still there, empty, or uncheckable —
rather than assuming. Sizes are apparent sizes with every hard-linked
file counted once; entries that could not be read are counted and named
("1 unreadable entry not counted") instead of silently shrinking the total.
The derived index is opened read-only.

`--json` switches the page for a machine reader: one compact object with
per-item fields (`item`, `kind` — `item` or `db-copy`, `from`,
`age_seconds`, `payload_bytes`, `unreadable_entries`, `payload` —
`present`/`empty`/`unknown` for an unreadable manifest, `reason`,
`outcome`, `manifest`, `error`, `index_rows`, `index_stale`). Numbers are
numbers, not column scrapes.

### `review`

`qshelf review [--state inbox|held]`

Walks `inbox/` (or `held/` with `--state held`, restore/leave only) in name order, one item at a time: provenance and reason on
screen, then `[r]estore`, `[h]old`, `[l]eave` (Enter), or `[q]uit`. Answers
come from stdin, so a terminal and a piped script drive identical code;
EOF stops the walk with the rest left in place, and the closing tally says
what happened (restored / held / left / failed). A refused restore is
reported and the walk continues — and the walk then exits 1 ("N actions
failed"), so a piped answer script cannot mistake it for success. Items with unreadable manifests offer
only leave/quit. There is deliberately no delete answer — destruction
keeps its own attested verb.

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

`--dry-run` runs the whole validation — integrity, location laws,
destination free — and stops before the move. Nothing moves or is recorded;
use it to learn where a restore would land and whether it would be refused.

Refusals: `item-must-exist`, `item-state` (closed item, or empty payload),
`payload-integrity`, `never-overwrite` (something already occupies the
destination — pass `--to` instead of ever overwriting it).

### `db`

`qshelf db <sqlite-file> --reason "<why>"`
`qshelf db --pg <DATABASE> [--host H] [--port N] [--user U] --reason "<why>"`

Copies a database into `db/` — the source is never moved or written.
SQLite goes through the Online Backup API opened read-only; the source's
row counts and the backup are taken inside one read transaction on one
connection, so the copy and the counts it is checked against are the same
snapshot even while a WAL writer keeps writing (unlike `cp`). The copy is
exactly the file that passed the location laws — it is not re-resolved
afterwards. A virtual table whose module this build lacks (an app's FTS or
custom extension) is copied but cannot be counted: it is named in a
warning and in the proof line, not refused.

PostgreSQL goes through `pg_dump --format=custom --no-password`: the dump
keeps ownership and GRANTs, and a missing credential fails at once instead
of waiting on a prompt no lane can answer. Credentials come from libpq's
own channels (`PGPASSWORD`, `~/.pgpass`, a service file), never argv.
`--host` takes a host name, an IPv4 or IPv6 address (bare, e.g. `::1`), or
an existing absolute Unix-socket directory; the `INDEX.md` row records the
database together with the host and port it came from.

The copy is verified in staging first (integrity + per-table row counts
for SQLite; non-empty plus `pg_restore --list` for PostgreSQL) and
published by rename onto a claimed name, then recorded in `INDEX.md` with
its reason — the source path and the reason encoded, so a newline cannot
forge a second row. A failed copy leaves nothing behind. A `qshelf db`
killed mid-copy can leave a hidden `.{name}.tmp-…` staging file in `db/`:
it is never counted as a copy or as `INDEX.md` drift, and `status` and
`doctor` name it so it can be checked and removed by hand.
Refusals: `/tmp`, vault-internal, `.git`, and symlinked sources (the
`put` location laws), non-SQLite files, and database/host/user names
that could be read as options. Restoring is your existing tooling's job
(`sqlite3 <copy> .restore`, `pg_restore <copy>`) — qshelf makes the copy
and proves it verifies; it does not restore for you.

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

Since v0.2.0 it also prints two more lines:

- **`index:`** — the derived index's state: `in step with the manifests`
  (with its row count), `STALE` (rows disagree with the manifests by name,
  state or stat fingerprint — a crashed lane can leave counts equal and
  rows stale, so counts alone never certify), `unreadable` (damaged, or a
  different schema — `qshelf reindex` repairs both), `busy` (another
  qshelf process holds it right now: retry, never `--drop`), or `none yet`
  (no `ledger.db` at all). Absence names itself rather than staying silent
  about it. The ledger is probed and opened read-only; `status` never
  creates, migrates or re-permissions it.
- **`index.md:`** — printed only when `INDEX.md`'s rows disagree with the
  manifest-bearing items (plus `db/` copies) on disk, compared by item
  name: a missing row traded for a duplicate still counts as drift.
- **`db/:`** — printed only when an interrupted `qshelf db` left staging
  files behind; they are named, and never counted as copies or drift.
- **`sizes:`** — printed only when some entries could not be read; the
  totals are then a lower bound. Sizes are apparent sizes, each
  hard-linked file counted once across the whole page.
- **`warn:`** — the warning channel in use, named once, e.g. `stderr only`
  or `stderr only + telefox → dm:michel`. This line does not repeat itself
  per operation; see "The warning channel" below for why.

A captured run, against a scratch vault holding one item and a telefox
backend configured:

```
$ qshelf status
╭──────────────────────────────────────────────────────────────────╮
│ qshelf 0.2.0 — quarantine vault                                  │
│ /dev/shm/qshelf-guide2-demo/vault                                │
╰──────────────────────────────────────────────────────────────────╯
  state     items        on disk
  inbox      1 item       1.1 KiB
  held       0 items          0 B
  closed     0 items          0 B
  db         0 items          0 B
  total      1 item       1.1 KiB

  oldest in inbox: 2026-08-15_qshelf-guide_guide-demo_01 (14s old)
                   old dev token left in repo root, unsure if still used
  ledger: 1 row · /dev/shm/qshelf-guide2-demo/vault/INDEX.md
  index: 1 row · in step with the manifests · /dev/shm/qshelf-guide2-demo/vault/ledger.db
  warn: stderr only + telefox → dm:michel
```

The `db` row counts database copies made by `qshelf db` as well as
hand-quarantined database items, so a vault holding only copies never
reads "nothing is set aside".

No refusals. `--json` emits the same facts as one object (per-state
`items`/`bytes`, totals, oldest inbox item, ledger rows, `index_md_drift`,
index state, `db_staging_leftovers`, `unreadable_entries`, warn channel)
for agents that would rather parse than scrape.

### `query`

`qshelf query [--system S] [--task T] [--state inbox|held|closed|db]
[--outcome TEXT] [--since DATE] [--until DATE] [--json]`

Asks the derived index: every set filter ANDs together, dates bound the
quarantine time (`--until` includes the whole day). With no `ledger.db` —
or a damaged or wrong-schema one — it refuses and names the fix
(`qshelf reindex`) instead of silently walking manifests: answering from
the index is the verb's whole point. A busy ledger is "retry", never a
repair. The ledger is opened read-only. When the
index's rows disagree with the manifests (by name, state or fingerprint)
it says the results may be stale and sets `stale:true` in JSON;
no verb *decides* from these rows (ADR 0004), query only presents them.

### `report`

`qshelf report --since <DATE> [--until <DATE>] [--json]`

Emits the close-out "Quarantined" section the procedure requires — item,
original path, one-line reason, outcome or still-set-aside state, and the
restore command where one exists — read from the manifests, so the report
cannot drift from the vault. It also prints a **retention** line (and a
`retention` object in JSON): how long the still-set-aside items in the
window have been carried — fresh (<7d), aged (7–30d), old (31–90d) and
ancient (>90d) — because a payload you have carried for a quarter is a
different risk than one from Tuesday. Items with unreadable manifests are listed
with the error and what their payload directory actually holds (their date
cannot be proven, so no window excludes them). Database copies made by
`qshelf db` in the window are listed too, dated by their `INDEX.md` row,
with their source and reason (`kind: "db-copy"` in JSON).
`--since` is required: a windowless report dumps the vault's whole history
into every close-out.

No refusals beyond a malformed date bound.

### `reindex`

`qshelf reindex [--drop]`

Reads nothing but the manifests on disk. This is both the proof that the
derived index is a build artifact and the repair path for it.

Since 0.5.0 it is **incremental**: each row fingerprints its manifest by
`(mtime, size, inode, ctime)` — stat taken before the read — so rows whose
manifests are unchanged are kept, and the summary says how many were kept
vs refreshed. A schema-version mismatch is upgraded in place (the file is
deleted and rebuilt, said out loud), and a file that is not readable as
SQLite at all is replaced the same way — plain `reindex` repairs both. The
one refusal: if another qshelf process holds the ledger (busy/locked), it
refuses and deletes nothing — unlinking a live database out from under its
writer would strand it. `--drop` deletes the existing file first; use it
when the file itself is suspect (permissions, corruption) rather than
merely stale. A captured run:

```
$ qshelf reindex --drop
reindex — rebuilding the derived ledger
  source    the manifests on disk (the truth)
  target    /dev/shm/qshelf-guide2-demo/vault/ledger.db
  dropped   the existing file was deleted first
  rows      1 rebuilt from manifests
1 items indexed · /dev/shm/qshelf-guide2-demo/vault/ledger.db
```

Refusals: only the busy-ledger case above. A manifest that will not parse
is reported as `unreadable` and skipped, not treated as a fatal error; the
item stays in the vault and restorable by hand either way.

### `completions`

`qshelf completions <SHELL>`

Prints a completion script for bash, zsh, fish, powershell or elvish,
generated from the CLI definition — it cannot drift from the verbs.
Needs no vault.

### `man`

`qshelf man [--force] <DIR>`

Writes `qshelf.1` plus one page per verb into `DIR` (created if
missing), likewise generated from the CLI definition. All or nothing: the
pages are rendered, written to a private staging directory inside `DIR`,
and only then renamed into place. Without `--force`, any existing page
refuses the whole run before a byte is written, naming the pages.
`--force` regenerates the set after an upgrade, replacing each page by
rename — a symlink at a page name is replaced, never followed. Needs no
vault.

### `doctor`

`qshelf doctor [--json]`

Proves this platform can keep the vault's guarantees: the vault root is
adoptable (including the FAT-filesystem law), the filesystem type — FAT
and RAM-backed filesystems (`tmpfs`, `ramfs`: the vault would vanish at
reboot) fail; network and virtual ones (NFS, SMB/CIFS, 9p, WSL `drvfs`,
FUSE) warn — owner-only access, `INDEX.md` drift by name (database copies
counted, staging leftovers of an interrupted `qshelf db` named separately),
derived-ledger schema and agreement with the manifests (a busy ledger is
"busy, retry"; a damaged or wrong-schema one says `qshelf reindex`), temp
writability and symlink creation (probed in exclusively created
owner-only directories under temp — removed entry-by-entry, never
recursively, on every path, and the detail says so only when the cleanup
actually succeeded), and on Windows the long-path registry policy plus
this build's manifest. Read-only about
the vault: it opens nothing for mutation and creates no layout, so it
is safe on a vault that is currently refused. Exit nonzero only when a
check FAILs; warnings and skips exit 0. `--json` emits
`{root, ok, checks[]}`.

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
`db/` holds two kinds of thing. Database **copies** arrive through
`qshelf db`: plain files, never moved out again, each recorded by one
`INDEX.md` row that carries its source and reason. Hand-quarantined
database **items** follow the same lifecycle as any other item (see
`QUARANTINE.md` §3) and arrive by hand. `list --db`, `status` and
`report` show both. `put` itself has no database awareness: point it at a
`.sqlite` file and it will move that file like any other, with no idea
whether a service has it open — use `qshelf db` to copy a database, and
§3 for the procedure to set one aside.

## The warning channel

Michel's four verbs are *"store, warn, restore and purge."* v0.1.0 built the
first, third and fourth. v0.2.0 adds the second, on the same reasoning as the
rest of the tool: a quarantine that does not announce itself is a silent
failure. The file is safe, but nobody knows it moved, and the close-out
report `QUARANTINE.md` §4 requires depends on somebody remembering to write
it down.

Three verbs announce themselves, on stderr, every time they act: `put`,
`restore`, and `close --outcome deleted`. `hold` does not — it moves an item
between two directories inside the vault, and nothing left the vault, so
there is nothing to page anyone about.

A line names the item, the original path, the size, a short hash, the reason
and who acted — and **never contents**. That field list is fixed; it is not
"whatever happened to be in scope" but a short list a reviewer can read at a
glance. Three real lines, captured against a scratch vault:

```
qshelf put: 2026-08-15_qshelf-guide_guide-demo_01 · /dev/shm/qshelf-guide2-demo/work/.env · 36 B · sha256:1a58ef4d0f7c · by test-lane · reason: old dev token left in repo root, unsure if still used · state inbox · rename(2), atomic, same filesystem

qshelf restore: 2026-08-15_qshelf-guide_guide-demo_02 · /dev/shm/qshelf-guide2-demo/work/second.txt · 29 B · sha256:4223193691de · by test-lane · reason: demonstrating the telefox-style backend for docs · restored to /dev/shm/qshelf-guide2-demo/work/second.txt

qshelf close --outcome deleted: 2026-08-15_qshelf-guide_guide-demo_03 · /dev/shm/qshelf-guide2-demo/work/doomed.txt · 10 B · sha256:7f4784e3f124 · by test-lane · reason: demo for close --outcome deleted · PAYLOAD DELETED · approved: Michel approved this for the usage guide demo, 2026-08-15
```

The hash is shortened to twelve characters — long enough to correlate against
the manifest, short enough that grepping the warning line for the full
payload hash never works. The `.env` line above quarantined a file whose
contents were `PASSWORD=hunter2`-shaped; that string appears nowhere above,
because the event type carries only the fixed field list, never the payload.

### Telefox is inert by default

The backend Michel named for this is telefox — Telegram. It ships **disabled
by default**, because at measurement time telefox has no CLI at all: its
repository is a Rust library workspace whose only `main.rs` is a selftest
tool, and its own README says the sending facade does not exist yet. Rather
than guess a syntax and risk an integration that looks finished and silently
fails — or one that works against a future CLI with different semantics —
qshelf takes the invocation from the operator, as a template, and refuses to
run it until one is supplied. See
[`docs/reports/0003-telefox-fixture.md`](../reports/0003-telefox-fixture.md)
for the measurement and what to do once the CLI exists.

### One direction

qshelf sends warnings and never receives anything back, and that is
structural rather than a policy someone could quietly relax: there is no
response type anywhere in the warning code, the child process's stdout and
stderr are set to `Stdio::null` at spawn time so their bytes never arrive at
all, and only the `ExitStatus` — an integer the kernel produces, not the
child — is ever consulted. qshelf can delete files and runs unattended;
inbound is not disabled here, it is unrepresentable. See
[ADR 0005](../adr/0005-one-direction-warn.md) for the full reasoning.

### A warning never blocks the operation

A failed announcement is loud and changes nothing else — not the exit code,
not the vault, not the operation that already succeeded. A captured failure,
with `[warn.telefox] command` pointed at a binary that does not exist:

```
warning: the telefox → x warning channel failed: could not run `qshelf-no-such-binary`: No such file or directory (os error 2) — THE QUARANTINE ITSELF SUCCEEDED; announce it by hand (QUARANTINE.md §4)
```

The `put` that produced this line still exited 0 and the file still moved.
An operator with a misconfigured backend must still be able to set a file
aside.

## Configuration

`~/.quarantine/config.toml` is the vault's only configuration file, and it is
never written by qshelf — it is the operator's to create. Absent config means
stderr-only warnings, which is the shape every vault starts in.

```toml
[warn]
backend = "stderr" | "telefox"   # only one of these two strings

[warn.telefox]
command = "telefox"              # executable, resolved on $PATH
target  = "dm:michel"            # substituted for {target}
args    = ["send", "--to", "{target}", "--stdin"]
```

`{target}` is substituted from the `target` field into any argument that
contains it. `{message}` is substituted with the rendered warning line, if it
appears in `args`. **If no argument contains `{message}`, the warning goes to
the child's stdin instead** — which is also the better default, since `argv`
is world-readable through `ps` on a shared machine, and a warning line
carries file paths.

To try a telefox-shaped backend without telefox installed, point `command` at
`sh` with an `args` template that appends to a file — exactly what the test
suite does:

```toml
[warn.telefox]
command = "sh"
target  = "dm:michel"
args    = ["-c", "cat >> /path/to/sink.txt"]
```

### The parser accepts a small subset of TOML, deliberately

The accepted grammar is comments, `[table]` and `[table.sub]` headers,
`key = "string"`, and `key = ["a", "b"]` on one line. That is the whole
config surface qshelf needs, and it was judged not worth pulling in a TOML
crate beside the C compiler `rusqlite` already brings.

The property that makes a hand-written parser defensible here is that it
**refuses what it does not understand, by line number, rather than skipping
it silently**. An operator who writes syntactically valid TOML this subset
does not cover is told exactly where, at the top of the very next command —
not handed a warning channel that quietly does something other than what the
file says. A captured refusal, from `backend = stderr` (missing quotes):

```
$ qshelf status
error: /path/to/vault/config.toml: line 2: `stderr` must be a quoted string — qshelf's config has no bare values, numbers, booleans or dates
```

Not supported, and refused rather than silently coerced or skipped: bare,
numeric or boolean values; multi-line strings (`"""..."""`); multi-line
arrays (an array must open and close on one line); arrays of tables
(`[[warn]]`); and top-level keys outside any `[table]`. If the config surface
ever needs to grow past this subset, the right move is to take a real TOML
crate — not to grow this parser piecemeal.

## The derived index

`~/.quarantine/ledger.db` is a build artifact. **The markdown — the
manifests and `INDEX.md` — is the truth.** SQLite exists beside them purely
so "what did we quarantine from that repo last month, and how much is still
held?" is a query instead of a directory walk read one manifest at a time.

Three rules keep it from quietly becoming load-bearing, and every verb
follows them:

- **Every verb writes it**, after the manifest is already correct — but
  **no verb reads it to decide anything.** `restore` and `close` load
  `MANIFEST.md`; `list` walks the state directories. If the database ever
  disagreed with a manifest, the manifest would be right by definition.
- **A failed write never fails an operation.** A quarantine that succeeded is
  never reported as failed because an index update could not be written; the
  failure goes to stderr and the exit code is untouched.
- **It is safe to delete at any time.** `qshelf reindex` rebuilds every row
  from the manifests on disk, so losing this file costs nothing but the time
  to rebuild it.
- **`INDEX.md` writes are best-effort too, since 0.5.0.** A failed
  `INDEX.md` update after a completed move warns on stderr and never
  fails the operation that already happened; `status`/`doctor` then name
  the drift by item name until a later write refreshes it.

See [ADR 0004](../adr/0004-derived-ledger.md) for the full reasoning,
including why the database is not the primary record and what would have to
change for that ever to be considered.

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
- **`QSHELF_TEST_SWAP_BEFORE_DELETE`** — test hook naming one file inside a
  payload about to be deleted, rewritten between authorization and
  deletion so the pre-deletion re-check can be exercised. Bounded hard:
  single file-name component, plain regular file, exactly one hard
  link — anything else (symlink, shared inode, path) is ignored, so it
  can never dirty bytes outside the payload.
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
| `not-in-tmp` | quarantine never involves the system temp directory (`/tmp`, macOS `$TMPDIR`, `%TEMP%` on Windows); a reboot or cleanup eats it, so nothing there is safely kept or safely taken | move the file out of temp first if it is worth keeping, or just delete it — temp was never durable |
| `vault-filesystem-unsupported` | a new vault would be created on a FAT-family filesystem (no ACLs, no stable file identity) or a RAM-backed one (emptied at reboot), or on drvfs or opaque fuseblk. Existing vaults warn | move the vault to NTFS, ext4, APFS or another ACL-capable filesystem (`qshelf doctor` names the current one) |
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
possible, fall back to the hand procedure in [`QUARANTINE.md`](../../QUARANTINE.md)
directly: the read-only validation step (`stat`, `sha256sum`, `git
check-ignore -v`) run alone and evaluated, then `mkdir -p -m 700
~/.quarantine/inbox/<item-dir>/payload`, then `mv` the target into it as the
sole mutating command, then write `MANIFEST.md` by hand following the
template in `QUARANTINE.md` §2. `qshelf` is a mechanisation of that
procedure, not a replacement for understanding it — the document is the
source of truth if the two ever disagree.

## Handwritten recovery records

When one directory contains several recovery destinations, keep the original
MANIFEST.md and the individual restore instructions. A held or db directory
with no canonical original path can have a separate private INVENTORY.md.
The first line is `# qshelf inventory SHA256`, replacing SHA256 with the
lowercase SHA-256 of the original MANIFEST.md. Use the normal manifest fields
for the date, source checkout, author, size, reason and outcome. The catalog
uses the identifier `@inventory:STATE:NAME`. Run `qshelf reindex` and check
`qshelf status`. If the notes change, review them and refresh the binding.
The catalog supplies no automatic restore path or authorization to delete.
Use `./@inventory:…` for a real legacy Unix item whose name begins with
the reserved prefix. A bare inventory key always refers to a catalog
entry. Doctor and status accept older unambiguous name rows. For
collisions, identify each item with its distinct catalog key. See ADR 0017.

When two states contain the same physical name, qshelf refuses changes
even with an exact item path. Inspect both manifests and preserve both
payloads before resolving the conflict. Reindexing alone cannot resolve it.
See ADR 0019.

For an item argument, use the bare name, an explicit `./name`, or the
exact item directory path in the selected vault. Paths from other vaults
and partial paths such as `held/name` are refused.
