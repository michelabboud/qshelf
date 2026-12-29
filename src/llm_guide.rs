//! The embedded agent guide printed by `qshelf --llm-guide`.
//!
//! Same contract as troll's and genie's: plain text on stdout, exit 0,
//! available before any vault exists, and discoverable from `--help`.
//! The version line is prepended by the caller so it always names the
//! running binary. Keep this text true to the CLI: every verb form here
//! is checked by the tests in `tests/llm_guide.rs`.

pub const GUIDE: &str = r#"# qshelf for agents

qshelf sets files aside in a quarantine vault (`~/.quarantine`) instead of deleting them. Validation runs first and alone, the move is the only mutating step of its phase, and the only destroying verb refuses without a written attestation. Judgment stays with you — whether to set something aside, and the honest `--reason`. The mechanics live here.

**If you are wondering whether you may delete something, you may not — run `qshelf put` instead, keep working, and report it at close-out.** Never route around a refusal with `rm`, `mv`, or a second tool.

## Quick path

1. Doubt about provenance, ownership or disposability → `qshelf put <absolute-path> --reason "<one honest sentence>" --task <slug>`. No approval needed; work continues.
2. Keep working. At close-out, emit the record: `qshelf report --since <YYYY-MM-DD>` prints the "Quarantined" section from the manifests, so it cannot drift from the vault.
3. Bring files back with `qshelf restore <ITEM>` (refuses to overwrite; `--to <alt>` for a different target; `--dry-run` verifies without moving). The last stdout line of `put` is the restore command — copy it into your notes verbatim.
4. FINAL deletion is `qshelf close <ITEM> --outcome deleted --approved "<Michel's words, verbatim>"` — only with Michel's actual instruction. Writing an attestation yourself is forbidden; the attestation is friction plus an audit record, not authentication.

## Verbs

- `put <PATH> --reason <TEXT> [--task <slug>] [--system <name>] [--dir]` — validate, move into `inbox/`, write the manifest, print the restore command. One target per invocation, absolute path required; directories need `--dir`.
- `list [--held|--closed|--db] [--json]` — what is set aside: item, origin, age, size, reason.
- `review [--state inbox|held]` — walk shelved items one at a time from stdin: restore, hold, or leave. Never offers deletion.
- `restore <ITEM> [--to <PATH>] [--dry-run]` — verify payload (hash + mode) against its manifest, then move it back. Never overwrites.
- `hold <ITEM>` — reviewed and deliberately kept, still recoverable.
- `close --keep-days N [--exclude ITEM]...` previews inbox items older than N × 24h. Review eligible names and byte counts for sensitive data. Apply only with specific owner approval by repeating the preview arguments plus `--plan DIGEST --outcome deleted --approved TEXT`. Stop on errors and preview again. Earlier closes persist.
- `close <ITEM> --outcome deleted|destroyed --approved <TEXT>` — the only destroying verb. Refuses when the payload no longer matches its manifest, and records the attestation.
- `status [--json] [--disk]` — the whole vault on one screen: counts, sizes, INDEX.md drift by name, derived-ledger agreement, warning channel.
- `query [--system S] [--task T] [--state S] [--outcome X] [--since D] [--until D] [--json]` — ask the derived index. Read-only; refuses without an index rather than faking one, and says when rows disagree with the manifests.
- `report --since <DATE> [--until <DATE>] [--json]` — the close-out section from the manifests, including retention buckets (fresh <7d, aged 7–30d, old 31–90d, ancient >90d) for items still set aside.
- `db <SOURCE>|--pg <DATABASE> --reason <TEXT>` — a verified copy of a database file (or `pg_dump`) into `db/`, provenance in its INDEX.md row. The source is never moved or written. This is the whole-file copy path only; row-level work on live databases stays a hand procedure.
- `reindex [--drop]` — rebuild or incrementally refresh the derived ledger from the manifests. Repairs a damaged or schema-mismatched ledger without `--drop`; refuses (deleting nothing) while another qshelf process holds it.
- `doctor [--json]` — prove this platform can keep the vault's guarantees: filesystem type and the FAT law, owner-only access, INDEX.md drift, ledger agreement, temp writability, symlink creation, Windows long paths. Read-only about the vault; exits nonzero only on a FAIL check.
- `completions <SHELL>` — print shell completions (bash/zsh/fish/powershell/elvish) generated from the CLI definition.
- `man <DIR>` — write `qshelf.1` plus one page per verb into a directory. Refuses to overwrite existing pages without `--force`.
- `skill <DIR>` — write agent skill adapters (generic SKILL.md, Claude/Codex/Muse variants, AGENTS.md snippet) into a directory, generated from the binary. Same refuse-before-overwrite rule; `--force` regenerates.
- `laws` — every law the tool enforces, and where it is written down.

## Exit codes — read them and believe them

- `0` — done.
- `1` — I/O or environment failure (including a payload that could not be read during verification).
- `2` — refused, citing the law it enforces (`[law: name · citation]` on stderr). This is the tool working, not an error. Fix your input or your intent; NEVER route around it.
- `3` — integrity failure: bytes or modes disagree with what the manifest recorded. Stop and report; do not retry blindly.

A failed INDEX.md or ledger write after a completed move warns on stderr and never changes these codes — the manifests are the truth, both indexes are derived.

## JSON

Pass `--json` where a verb accepts it (`list`, `status`, `query`, `report`, `doctor`): one object on stdout, every value in full, never contents — name, path, size and hash only. `qshelf --llm-guide --json` wraps this guide as `{"version": ..., "guide": ...}`. Human pages are plain when piped; colour follows `--no-color`, `NO_COLOR`, or a non-TTY stdout.

## Laws and traps agents hit

- The vault is never in temp, never inside a git repository, and never on a FAT-family filesystem (`vault-root-in-tmp`, `vault-root-in-repo`, `vault-filesystem-unsupported` — `qshelf doctor` names your filesystem). A refused root is stated, never worked around.
- Restore never overwrites. An occupied original is a refusal, not a prompt; use `--to`.
- Symlink targets and non-UTF-8 names are refused at `put` on the platforms that cannot represent them safely — that refusal is final for that path; report it, do not rename-and-retry tricks.
- On Windows, names NTFS cannot represent are refused (`name-illegal-on-this-os`), and moves use a claim-and-verify tier that is fail-safe rather than atomic — the move kind is reported, not hidden.
- Payload modes recorded at quarantine time are verified on restore and deletion. A chmodded payload refuses (`payload-integrity`) exactly like edited bytes.
- `close --outcome destroyed` additionally requires Michel's attestation that the item is past any recovery obligation. Deletion is separate, late, and alone — never bundled with validation in one step.

## Environment and tests

- `QSHELF_ROOT` — vault root override (absolute only). In tests, point it at a dedicated scratch vault that is neither under temp nor inside the repository (for example a sibling of the checkout); the laws refuse both, on every OS.
- `QSHELF_IDENTITY` / `--by` — who is recorded in manifests. `QSHELF_DENY_PREFIXES` only ever adds refusals. `QSHELF_FORCE_EXDEV=1` forces the copy path (diagnostics).
- Bare `qshelf` opens the front door (verbs grouped by intent, resolved vault path, the attestation warning up front). `qshelf --help` is the exhaustive reference; `qshelf help <verb>` is per-verb.

## If qshelf is absent

Follow the fallback in the procedure (`QUARANTINE.md` §2 in the qshelf repository): never delete under doubt; move the file into `~/.quarantine/inbox/` by hand, write a `MANIFEST.md` beside it in the documented field order (when, by, original path, sha256, reason, restore command), and still report it at close-out. Absence of the tool never licenses `rm`.

Full manual: `docs/guides/usage.md` in the qshelf repository. Machine rules: `qshelf laws`.
"#;
