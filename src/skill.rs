//! `qshelf skill <DIR>` — generate harness skill adapters.
//!
//! The quarantine procedure is harness-agnostic; the skill files agents
//! load are not (each CLI has its own skills directory and frontmatter
//! conventions). This verb writes ready-to-place adapters into a
//! directory the user chooses — generic `SKILL.md`, per-harness variants
//! with frontmatter, and an `AGENTS.md` snippet — generated from the
//! binary so they cannot drift from the verbs, exactly like `man` and
//! `completions`. Publication follows the `man` verb's discipline:
//! occupied destinations refuse the whole set unless `--force`.
//!
//! The body below is the generic adapter. `docs/guides/agent-skill.md`
//! in the repository mirrors it for readers; when the body changes,
//! change both.

use std::path::Path;

use crate::error::{Error, IoContext, Result};

const BODY: &str = r#"# Quarantine — the qshelf skill for LLM agents

**One sentence: if you are wondering whether you may delete something, you may
not — run `qshelf put` instead, keep working, and report it at close-out.**

Born from a real incident (2026-08-15): a reviewer agent inferred a repo `.env`
was disposable test output and deleted the only copy. The inference was wrong,
the validation was bundled with the deletion, and git-ignored had been read as
"safe to delete." Rule and tool exist so that chain is now impossible.

Canonical procedure: `QUARANTINE.md` in the qshelf repository (the laws in
prose, the five-step hand procedure, the database flows). Short form, embedded
in the binary: `qshelf --llm-guide`. Machine rules: `qshelf laws`. Platform
proof: `qshelf doctor`.

## The decision tree

1. **Clearly authorized, validated, and yours** (you created it this session,
   or the task explicitly names it for deletion) → act, alone, per your
   harness's destructive-action rules.
2. **ANY doubt** — about provenance, ownership, disposability, or whether a
   log line really means what it seems to → **`qshelf put`. No approval
   needed. Work continues.** Doubt is not a reason to stop OR to ask; it is
   the reason the shelf exists.
3. **Genuinely irreversible AND genuinely the owner's** (protected classes going
   to FINAL deletion, mass deletes, history rewrites) → the owner's explicit
   word.

Never say "you approve, I take no responsibility" — approval is not a
liability dump. Judgment is yours; the shelf makes judgment safe.

## The commands, exactly

```bash
# Set a file aside (the verb you will use 95% of the time):
qshelf put /abs/path/to/file --reason "one honest sentence of WHY" --task <slug>

# A directory (explicit flag required — moves the whole tree):
qshelf put /abs/path/to/dir --dir --reason "..." --task <slug>

# See what is shelved:            Inspect the vault:      The laws:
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
# Machine-readable pages: list / status / query / report / doctor accept
# --json; status --disk adds the largest-items breakdown.

# Verified whole-database copy into db/ (source never moved or written):
qshelf db <file> --reason "..."

# Keep it shelved deliberately after review:
qshelf hold <ITEM>

# FINAL deletion — ONLY with the owner's actual words as attestation:
qshelf close <ITEM> --outcome deleted --approved "<owner's words, verbatim>"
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
   things live (.env, databases, local state). Believe it.
3. **`--reason` is mandatory honesty**: one sentence, what doubt triggered
   this. It is read by humans later. Never boilerplate.
4. **The attestation is sacred**: `--approved` takes THE OWNER'S words.
   Writing an attestation yourself without their explicit instruction is
   forbidden — the gate is friction plus an audit record, and the audit
   must be true.
5. **Report every quarantine at close-out** — a "Quarantined" section: item
   id, original path, reason, restore command. Prefer generating it:
   `qshelf report --since <DATE>` emits exactly that section from the
   manifests, so it cannot drift from the vault. A silent quarantine is a
   silent failure.
6. **Never quarantine**: session transcripts, actively written logs
   (compress rotated logs instead), or anything as a way to HIDE it from
   the owner.
7. **Databases: whole-file copies via `qshelf db`, everything else manual.**
   `qshelf db <file> --reason "..."` (or `--pg <database>`) puts a verified
   copy in `db/` with provenance in INDEX.md — the source is never moved or
   written. For tables/rows/key-value stores: the hand flows in the
   procedure §3 (rename with `zzq_` prefix, copy aside, dump — never DROP
   under doubt). A live database you do not own: copy-out only, touch
   nothing.
8. **In tests**: NEVER touch the real vault. Set `QSHELF_ROOT` to a dedicated
   scratch vault outside temp and outside the repository — the laws refuse
   both, on every OS.
9. **Secret hygiene composes**: quarantining a secret-bearing file never
   prints its contents — the tool guarantees this; so must your prose.
   Name, path, size, hash only.

## The three-layer mental model

- **Judgment (yours):** WHETHER to set aside, and the honest reason.
- **Mechanics (the tool's):** validation → move → manifest → ledger → warn.
  Done atomically and correctly every time; that's why hand-mv is forbidden.
- **Authority (the owner's):** anything leaving the vault for good.

## Where everything lives

- Procedure + vault layout + DB rules: `QUARANTINE.md` in the qshelf
  repository (read it once per session before your first quarantine)
- The vault: `~/.quarantine/` (inbox → held/closed lifecycle = directory moves)
- The tool: `qshelf` on PATH · `qshelf --llm-guide` for the embedded short form

## Quick self-check before ANY destructive command

- [ ] Did I create this file this session, or does the task name it explicitly?
- [ ] Is it (or could it be) a protected class?
- [ ] Am I inferring disposability from a log line or git-ignore status? → put
- [ ] Is my destructive command alone in its call, validated first?
- [ ] If ANY box above gave pause: `qshelf put` + reason + keep working.
"#;

const FRONTMATTER_DESCRIPTION: &str = "Setting files aside safely with qshelf instead of deleting them. Use BEFORE any delete, overwrite, truncation, or cleanup of a file you did not create this session, and ALWAYS when a destructive path touches protected classes (.env, credentials, keys, configs, databases, state, logs, backups, user-created files) or anything git-ignored or untracked. Triggers on delete, remove, rm, clean up, cleanup, overwrite, purge, stale, leftover, disposable, temp file, .env, quarantine.";

/// One adapter file to write: path relative to the target directory,
/// and its full content.
fn adapters() -> Vec<(String, String)> {
    let frontmatter =
        format!("---\nname: quarantine\ndescription: {FRONTMATTER_DESCRIPTION}\n---\n\n");
    vec![
        ("SKILL.md".to_string(), BODY.to_string()),
        (
            "claude/SKILL.md".to_string(),
            format!("{frontmatter}{BODY}"),
        ),
        ("codex/SKILL.md".to_string(), format!("{frontmatter}{BODY}")),
        ("muse/SKILL.md".to_string(), format!("{frontmatter}{BODY}")),
        (
            "AGENTS.md".to_string(),
            format!(
                "# Quarantine (qshelf)\n\n{BODY}\n\n---\n\nPlacement: copy `claude/`, `codex/` or `muse/` \
                 next to your harness's skills directory (for example \
                 `~/.claude/skills/quarantine/`, `~/.codex/skills/quarantine/`), \
                 or merge the section above into your project's `AGENTS.md`. \
                 Generated by `qshelf skill`; regenerate after upgrading qshelf \
                 rather than editing by hand.\n"
            ),
        ),
    ]
}

/// Write every adapter into `dir` (created if missing), following the
/// `man` verb's discipline: decide read-only first (an existing file or
/// a directory at a destination refuses, and without `--force` any
/// occupied destination refuses the whole set before anything is
/// written), then publish file by file — `create_new` without
/// `--force`, staged temp-plus-rename with it.
pub fn write_skills(dir: &Path, force: bool) -> Result<()> {
    use std::io::Write as _;

    std::fs::create_dir_all(dir).ctx(format!("creating skill directory {}", dir.display()))?;
    let files = adapters();

    let mut occupied: Vec<String> = Vec::new();
    for (relative, _) in &files {
        let path = dir.join(relative);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => {
                return Err(Error::env(format!(
                    "{} is a directory — refusing to replace it with a skill file",
                    path.display()
                )));
            }
            Ok(_) => occupied.push(relative.clone()),
            Err(_) => {}
        }
    }
    if !force && !occupied.is_empty() {
        return Err(Error::env(format!(
            "{} skill file(s) already exist in {} ({}) — refusing to overwrite; nothing was written. `qshelf skill --force {}` regenerates the whole set",
            occupied.len(),
            dir.display(),
            occupied.join(", "),
            dir.display()
        )));
    }

    let mut published: Vec<std::path::PathBuf> = Vec::new();
    for (relative, content) in &files {
        let path = dir.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ctx(format!("creating {}", parent.display()))?;
        }
        let outcome: Result<()> = if force {
            // Stage beside the destination, then rename over: a failure
            // mid-write leaves the previous file intact.
            let staged = path.with_extension(format!("new-{}", std::process::id()));
            let write_result = (|| -> Result<()> {
                let mut out = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&staged)
                    .ctx(format!("staging {}", staged.display()))?;
                out.write_all(content.as_bytes())
                    .ctx(format!("writing {}", staged.display()))?;
                Ok(())
            })();
            match write_result {
                Ok(()) => {
                    std::fs::rename(&staged, &path).ctx(format!("replacing {}", path.display()))
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&staged);
                    Err(e)
                }
            }
        } else {
            (|| -> Result<()> {
                let mut out = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .ctx(format!(
                        "writing {} (refusing to overwrite)",
                        path.display()
                    ))?;
                out.write_all(content.as_bytes())
                    .ctx(format!("writing {}", path.display()))?;
                Ok(())
            })()
        };
        match outcome {
            Ok(()) => published.push(path),
            Err(e) => {
                // Without --force, removing this run's files restores
                // the directory as it was. With --force, already-swapped
                // files are complete new copies; report, do not undo.
                if !force {
                    for done in &published {
                        let _ = std::fs::remove_file(done);
                    }
                }
                return Err(e);
            }
        }
        println!("wrote {}", dir.join(relative).display());
    }
    println!("{} skill file(s) in {}", published.len(), dir.display());
    Ok(())
}
