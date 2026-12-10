# Agent skill — mirror

> Generated adapters come from `qshelf skill <DIR>` (generic plus
> Claude/Codex/Muse variants, written from the binary). This mirror is the
> generic body for readers of the repo; regenerate adapters after upgrading
> qshelf rather than editing them by hand. The canonical procedure is
> [`QUARANTINE.md`](../../QUARANTINE.md) at the repository root.


# Quarantine — the qshelf skill for LLM agents

**One sentence: if you are wondering whether you may delete something, you may
not — run `qshelf put` instead, keep working, and report it at close-out.**

Born from a real incident (2026-08-15): a reviewer agent inferred a repo `.env`
was disposable test output and `rm`'d the only copy. The inference was wrong,
the validation was bundled with the deletion, and git-ignored had been read as
"safe to delete." Rule 32 and this tool exist so that chain is now impossible.

## The decision tree (Michel's calibration — memorize this)

1. **Clearly authorized, validated, and yours** (you created it this session,
   or the task explicitly names it for deletion) → act, alone, per Rule 32.
2. **ANY doubt** — about provenance, ownership, disposability, or whether a
   log line really means what it seems to → **`qshelf put`. No approval
   needed. Work continues.** Doubt is not a reason to stop OR to ask; it is
   the reason the shelf exists.
3. **Genuinely irreversible AND genuinely Michel's** (protected classes going
   to FINAL deletion, mass deletes, history rewrites) → his explicit word.

Never say "you approve, I take no responsibility" — approval is not a
liability dump. Judgment is yours; the shelf makes judgment safe.

## The commands, exactly

```bash
# Set a file aside (the verb you will use 95% of the time):
qshelf put /abs/path/to/file --reason "one honest sentence of WHY" --task <slug>

# A directory (explicit flag required — moves the whole tree):
qshelf put /abs/path/to/dir --dir --reason "..." --task <slug>

# See what is shelved:            Inspect the vault:      The 26 laws:
qshelf list                       qshelf status           qshelf laws
# Prove the platform can keep the guarantees (filesystem, drift, probes):
qshelf doctor

# Close-out review walk (restore / hold / leave per item, from stdin):
qshelf review

# Ask the derived index; emit the close-out section from the manifests:
qshelf query [--system S] [--task T] [--state S] [--outcome X] [--since D]
qshelf report --since <DATE>

# Bring it back (refuses to overwrite; --to <alt> for a different target;
# --dry-run verifies and reports without moving):
qshelf restore <ITEM>
# Machine-readable pages: list / status / query accept --json;
# status --disk adds the largest-items breakdown.

# Keep it shelved deliberately after review:
qshelf hold <ITEM>

# FINAL deletion — ONLY with Michel's actual words as attestation:
qshelf close <ITEM> --outcome deleted --approved "<Michel's words, verbatim>"
```

**Read the exit code and believe it:**
- `0` — done. **The last stdout line of `put` is the restore command — copy it
  into your notes/close-out verbatim.**
- `2` — **a refusal, citing the law it enforces. This is the tool WORKING,
  not an error.** Read the law name, fix your input or your intent. NEVER
  route around a refusal with `rm`, `mv`, or a second tool.
- `3` — integrity failure. Stop and report; do not retry blindly.

## Hard rules for agents

1. **Never hand-compose destructive cleanup.** No `rm`/`mv`-to-nowhere of
   untracked, ignored, "generated-looking", or "temporary-looking" files —
   that exact reasoning deleted the .env. `qshelf put` or leave it alone.
2. **Git-ignored ≠ disposable.** Ignored files are where the irreplaceable
   things live (.env, databases, local state). Rule 32 says this; believe it.
3. **`--reason` is mandatory honesty**: one sentence, what doubt triggered
   this. It is read by humans later. Never boilerplate.
4. **The attestation is sacred**: `--approved` takes MICHEL'S words. Writing
   an attestation yourself without his explicit instruction is forbidden —
   the gate is friction plus an audit record, and the audit must be true.
5. **Report every quarantine at close-out** — a "Quarantined" section: item
   id, original path, reason, restore command. Prefer generating it:
   `qshelf report --since <DATE>` emits exactly that section from the
   manifests, so it cannot drift from the vault. A silent quarantine is a
   silent failure. (The tool also warns on stderr and via telefox when
   configured — that is telemetry, not a substitute for your report.)
6. **Never quarantine**: session transcripts (never-remove law), actively
   written logs (rule 28 — compress rotated logs instead), or anything as a
   way to HIDE it from Michel.
7. **Databases: whole-file copies via `qshelf db`, everything else manual.**
   `qshelf db <file> --reason "..."` (or `--pg <database>`) puts a verified
   copy in `db/` with provenance in INDEX.md — the source is never moved or
   written. For tables/rows/Redis: the procedural
   rules in `QUARANTINE.md` §3 (rename with `zzq_` prefix, copy
   aside, dump — never DROP under doubt). On mai's live PG: dump a copy,
   touch nothing — Uncle's pen.
8. **In tests**: NEVER touch the real vault. Set `QSHELF_ROOT` to a tempdir.
9. **Secret hygiene composes**: quarantining a secret-bearing file never
   prints its contents — the tool guarantees this; so must your prose.
   Name, path, size, hash only.

## The three-layer mental model

- **Judgment (yours):** WHETHER to set aside, and the honest reason.
- **Mechanics (the tool's):** validation → move → manifest → ledger → warn.
  Done atomically and correctly every time; that's why hand-mv is forbidden.
- **Authority (Michel's):** anything leaving the vault for good.

## Where everything lives

- Procedure + vault layout + DB rules: [`QUARANTINE.md`](../../QUARANTINE.md)
  at the repository root (read it once per session before your first quarantine)
- The vault: `~/.quarantine/` (inbox → held/closed lifecycle = directory moves)
- The tool: `~/.cargo/bin/qshelf` · repo `~/projects/qshelf` (ARCHITECTURE.md
  carries the threat model; `docs/guides/usage.md` the full manual)

## Quick self-check before ANY destructive command

- [ ] Did I create this file this session, or does the task name it explicitly?
- [ ] Is it (or could it be) a Rule 32 protected class?
- [ ] Am I inferring disposability from a log line or git-ignore status? → put
- [ ] Is my destructive command alone in its call, validated first? (Rule 32)
- [ ] If ANY box above gave pause: `qshelf put` + reason + keep working.
