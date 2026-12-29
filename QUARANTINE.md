# The set-aside procedure (quarantine)

*The HOW behind the calibration: "in doubt, quarantine, put aside."
This is the canonical home of the procedure qshelf mechanises — every CLI
agent can reach it from the qshelf repository, with no harness-specific
path. `qshelf laws` mirrors §1 mechanically; `qshelf --llm-guide` is the
short agent form. The owner's global-rules copy may reference this file,
but this file is the source the tool is built against.*

**The principle: quarantine converts a destructive decision into a recoverable
one, without approval and without stopping work.** If you are wondering whether
you may delete or overwrite something — you may not; quarantine it instead, note
it, keep moving.

## 1. Laws

1. **Move, never copy-then-delete.** A move is atomic on the same filesystem and
   preserves the original bytes, timestamps, and permissions. Across volumes a
   move silently degrades into copy-then-delete and is no longer atomic — if
   your platform's move degrades that way, the copy must be flushed, hashed,
   compared, and the original removed only on a match.
2. **Validate first, alone**: the read-only inspection — size,
   modification time, hash, and whether the path is git-ignored — runs in its OWN
   step, its output evaluated, BEFORE the quarantine move, which then runs
   alone. Validation bundled with the destructive step is how the wrong file
   dies with confidence.
3. **Provenance travels with the file**: every quarantine directory carries a
   MANIFEST recording what, from where, why, by whom, and the exact restore
   command.
4. **Quarantine is private**: the root is owner-only, never inside a repo (git
   would see it), never in a temporary directory the OS clears on reboot, never
   on a filesystem without access control, and never in any synced or published
   path. Secret-bearing files stay secret in quarantine. On Windows privacy is
   an access-control entry, not a POSIX mode, and the difference matters.
5. **Quarantine is not a graveyard**: every quarantined item is listed in the
   task's close-out report. Final deletion out of quarantine still requires the
   owner's specific approval — restoration never requires anything.
6. **Exclusions**: transcripts and session records are NEVER quarantined or
   removed. Active log files are never moved (compress rotated logs
   instead). Secret VALUES are never printed while quarantining — name, length,
   hash only.

## 2. The vault & its hierarchy

The root lives outside any repo, owner-only. `~/.quarantine/` is the default
on Unix-like systems (`%USERPROFILE%\.quarantine` on Windows); `qshelf`
refuses roots that violate §1 law 4 and says which law.

```
~/.quarantine/
├── README.md      # orientation for anyone landing here
├── INDEX.md       # the ledger — one appended line per item, status updated on review
├── inbox/         # ACTIVE quarantine — awaiting review at task close-out
├── held/          # reviewed, DELIBERATELY kept quarantined (still recoverable)
├── closed/        # finished — manifest dirs only, payload restored or
│                  # approval-deleted; the outcome lives in the manifest
└── db/            # database dumps/copies (big-file zone, §3) — same lifecycle
```

**The lifecycle IS the directory move**: review an `inbox/` item → move its
directory to `held/`, or restore its payload and move the (now payload-less)
directory to `closed/`. Manifests are never deleted — `closed/` is the audit trail.

One directory per quarantine act, named
`YYYY-MM-DD_<system-or-repo>_<task-slug>_<seq>`:

```
inbox/2026-01-15_my-service_gate-review_01/
├── MANIFEST.md
└── payload/                # the moved goods; multi-file acts mirror their
                            # original RELATIVE paths under payload/
```

**Procedure (files):**

1. Read-only validation step: size, modification time, and hash of the target
   (plus `git check-ignore -v <target>` if it sits in a repo). Evaluate the
   output before doing anything else.
2. Create the item directory and its `payload/` subdirectory, owner-only.
3. Move — alone in its own step, explicit literal path, no globs:
   the target into `payload/`.
4. Append the item's line to `INDEX.md` with status `inbox`.
5. Write `MANIFEST.md`:

```markdown
# Quarantine manifest
- when: <UTC timestamp>
- by: <agent/lane/session identity>
- original path: /abs/path/to/target
- sha256: <hash>  · size: <bytes>  · mtime: <original mtime>
- reason: <one honest sentence — what doubt triggered this>
- restore: <the exact move command that puts it back>
- notified: <where — see §4>
- outcome: <filled at review: restored YYYY-MM-DD | held | deleted with
  approval YYYY-MM-DD>
```

**If you ever automate this.** The five steps above are the whole procedure and need nothing but a shell — that is deliberate, so the file half never depends on something a colleague hasn't installed. If you do write a helper, it must honour three things or it is not doing this procedure: the validation runs and is evaluated **before** the move and in its own step; the manifest it writes is byte-compatible with a hand-written one, so a hand move between the state directories stays a first-class way to drive it; and final deletion still refuses without explicit approval. Judgment never moves into the tool — WHETHER to quarantine, and the honest one-line `reason`, stay yours. qshelf (`put`, `restore`, `hold`, `close`, `review`) is exactly that helper, hardened: same manifest shape, same lifecycle, plus the refusals in §1 enforced by law.

## 3. Databases (never DROP under doubt — rename or copy-out)

- **A relational table or object in doubt:** rename it in place
  (`ALTER TABLE x RENAME TO zzq_YYYYMMDD_x;`) — same database, zero data movement,
  instantly reversible. For rows: `CREATE TABLE zzq_YYYYMMDD_x_rows AS SELECT …`
  and leave the originals in place. Schema-level: rename the schema.
- **A whole embedded database file** (SQLite and similar): it is a file — §2
  applies, destination `db/<item-dir>/payload/` — but ONLY with the owning service
  stopped. If the service must stay up, take a consistent copy into `db/` using the
  engine's own backup command (`qshelf db` does exactly this, verified) and leave
  the original alone.
- **Key-value stores:** copy aside, don't delete — dump the key and store it, or
  copy it to a `quarantine:YYYYMMDD:<key>` name, then leave the original for the
  close-out decision.
- **Config lines / env entries:** comment out with a dated marker
  (`# QUARANTINED 2026-01-15 <task>: <line>`) — never delete the line.

**A live database you do not own is never quarantined on your own judgment.**
Taking a consistent copy and touching nothing is the most you may do without the
owner's explicit word in the current conversation.

## 4. Notification (quarantine is silent-failure-proof only if it is LOUD)

Always, in this order:

1. **MANIFEST.md** — the durable record, written at quarantine time.
2. **The close-out report** of the task or lane — a "Quarantined" section listing
   every item and its restore command. A lane's final message MUST carry it.
   (`qshelf report --since <DATE>` generates this section from the manifests.)
3. **The owner's channel, when the asset is shared or another actor's** — tell
   whoever owns the thing, through whatever channel you actually have. Tell the
   owner directly for anything that changes a LIVE system's behavior.
4. **Never notify by printing secret contents.** Name, path, hash, size.

## 5. Review & exit

At task close-out (or the owner's review), each item goes ONE of three ways — and the
directory move IS the state change (update the manifest's `outcome:` and the
index status):

- **Restore** — the doubt resolved in the file's favor: run the manifest's restore
  line, then move the now-payload-less item directory to `closed/`.
- **Keep quarantined** — still uncertain: move the item directory to `held/`;
  listed in the close-out, disk-accounted (a large quarantine is itself a
  close-out line).
- **Final deletion** — ONLY with the owner's specific approval, run alone;
  the emptied item directory (manifest intact, outcome recorded) moves
  to `closed/`.

Nothing in quarantine auto-expires. An item nobody can explain gets restored, not
deleted — the file was innocent until evidence, and absence of an explanation is
not evidence.

## 6. qshelf, the mechanised form

| Procedure step | qshelf spelling |
|---|---|
| Validate, then move (§2 steps 1–3) | `qshelf put <abs path> --reason <text>` (validation is a type-level predecessor of the move) |
| Manifest + index (§2 steps 4–5) | written by `put`; payload modes and hashes verified on the way back out |
| Review (§5) | `qshelf review`, or `restore` / `hold` per item |
| Final deletion (§5) | `qshelf close --outcome deleted --approved "<owner's words>"` — refuses without the attestation, refuses on any payload mismatch |
| Whole-file DB copy (§3) | `qshelf db <file> --reason <text>` / `--pg <database>` |
| Close-out section (§4) | `qshelf report --since <DATE>` |
| Platform doubts | `qshelf doctor`; the mechanical laws are `qshelf laws`; the short agent form of this document is `qshelf --llm-guide` |

Without the binary, §2 by hand is a first-class way to drive the same vault:
manifests written by hand load identically, and hand moves between state
directories are the lifecycle. Absence of the tool never licenses `rm`.

## Retention

Run `qshelf close --keep-days 3` to preview an inbox cleanup. The normal
vault layout and permissions checks still run. The preview leaves items
unchanged. Each eligible line gives an item and its logical bytes. A keep
line explains a skip. The final lines give totals, UTC cutoff and plan digest.

Choose 1 to 36500 rolling 24-hour days. The manifest quarantine time and
modification times of the item, manifest, payload and every payload entry
must all precede the cutoff. An uncertain time, a link, a name or hash
mismatch, a pending approval or an ambiguous state keeps the item. Held,
database and closed shelves stay outside this operation.

Name filters catch common session, database, backup and sensitive names.
They cannot identify all private content. Check the inventory against
recovery obligations and ownership. Repeat the preview with one
`--exclude ITEM` per additional exact inbox name to protect.

Only with specific approval for permanent deletion, repeat those arguments
and add `--plan DIGEST --outcome deleted --approved "<Michel's words>"`.
The digest binds the vault, window length, exclusions and eligible manifests.
A changed selection requires another preview. Each close rechecks the item
and preserves its audit record. A failure stops the batch. Inspect the
remaining items and any pending approval before previewing again. Already
deleted payloads cannot be recovered through qshelf.
