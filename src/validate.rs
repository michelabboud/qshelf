//! Phase one: validation, alone, before anything moves.
//!
//! Global Rule 32 and `QUARANTINE.md` §1 law 2 both say the same thing: the
//! read-only inspection runs first, its output is evaluated, and only then does
//! the destructive step run — as its own sole operation. The .env incident of
//! 2026-08-15 happened because inspection and deletion travelled in one command
//! block, so the evidence (a 956-byte file last modified six days earlier)
//! arrived after the `rm` had already run.
//!
//! Here that separation is structural rather than procedural: [`validate_put`]
//! cannot mutate anything — it takes no vault write handle and returns a
//! [`Validation`] — and the mover in [`crate::movefs`] cannot be called without
//! one. The compiler enforces the order that discipline failed to.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Error, IoContext, Result};
use crate::hash::{self, EntryKind, PayloadEntry};
use crate::laws;
use crate::timefmt;
use crate::vault::{self, Vault};

/// Directories under `.claude/` that are never quarantined.
/// `QUARANTINE.md` §1 law 6: "transcripts/sessions are NEVER quarantined or
/// removed (standing law)".
const TRANSCRIPT_DIRS: &[&str] = &["projects", "todos", "history"];

/// What `git` had to say about the target. Recorded because it is evidence;
/// never consulted for permission. "Git-ignored or untracked status never
/// proves that a file is generated or disposable" — Rule 32.
#[derive(Debug, Clone, Default)]
pub struct GitInfo {
    pub repo_root: Option<PathBuf>,
    /// Verbatim `git check-ignore -v` finding, or a plain-language statement of
    /// why there is none.
    pub check_ignore: String,
}

impl GitInfo {
    pub fn summary(&self) -> String {
        match &self.repo_root {
            Some(root) => format!("{} (repo: {})", self.check_ignore, root.display()),
            None => self.check_ignore.clone(),
        }
    }
}

/// The evaluated result of phase one. Holding one of these means the target has
/// been inspected and found permissible; it does not mean anything has moved.
#[derive(Debug, Clone)]
pub struct Validation {
    /// Absolute, `..`-free path of the target — the exact literal that will be
    /// moved, and the restore destination.
    pub target: PathBuf,
    pub kind: EntryKind,
    /// Total content bytes (recursive for a directory).
    pub size: u64,
    pub mtime_unix: i64,
    /// Hash of the file itself; `None` for a directory, whose per-file hashes
    /// live in `entries`.
    pub sha256: Option<String>,
    pub entries: Vec<PayloadEntry>,
    pub git: GitInfo,
    /// Advisory findings that do not refuse the quarantine but must be seen.
    pub notes: Vec<String>,
}

impl Validation {
    pub fn file_name(&self) -> String {
        self.target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The hash line for the manifest head: a single hash for a file, or a
    /// pointer to the per-entry table for a tree.
    pub fn manifest_hash(&self) -> String {
        match &self.sha256 {
            Some(h) => h.clone(),
            None => format!(
                "(tree of {} entries — see the payload manifest below)",
                self.entries.len()
            ),
        }
    }
}

/// Run every read-only check and every refusal. Mutates nothing, anywhere.
pub fn validate_put(raw: &Path, allow_dir: bool, vault: &Vault) -> Result<Validation> {
    let target = resolve(raw)?;

    let meta = std::fs::symlink_metadata(&target)
        .map_err(|_| Error::refused(laws::TARGET_MUST_EXIST, &target))?;

    if meta.file_type().is_symlink() {
        return Err(Error::refused(laws::NO_SYMLINKS, &target)
            .with_detail("quarantine the file it points at, or remove the link with rm"));
    }

    // Every record this tool writes is text. A name that is not valid UTF-8
    // would be recorded lossily — U+FFFD in place of the real bytes — and the
    // payload would then be restored to a DIFFERENT path from the one it came
    // from, silently, while the original path stayed empty. Refusing is the
    // honest answer; the hand procedure in QUARANTINE.md §2 still works, since
    // `mv` does not care what the bytes mean.
    if target.file_name().is_some_and(|n| n.to_str().is_none()) {
        return Err(Error::refused(laws::NAME_MUST_BE_UTF8, &target)
            .with_detail("use the hand procedure in QUARANTINE.md §2 for this one"));
    }

    refuse_forbidden_locations(&target, vault)?;

    if meta.is_dir() && !allow_dir {
        return Err(Error::refused(laws::DIR_NEEDS_FLAG, &target)
            .with_detail("re-run with --dir if you mean the whole tree"));
    }

    // Hashing comes last among the checks: there is no point reading a
    // multi-gigabyte tree that a location law was going to refuse anyway.
    let entries = hash::describe(&target)?;
    let (kind, size, sha256) = if meta.is_dir() {
        (EntryKind::Dir, hash::total_size(&entries), None)
    } else {
        (
            EntryKind::File,
            meta.len(),
            Some(hash::sha256_file(&target)?),
        )
    };

    let mtime_unix = meta
        .modified()
        .map(timefmt::to_unix)
        .unwrap_or_else(|_| timefmt::now_unix());

    Ok(Validation {
        kind,
        size,
        mtime_unix,
        sha256,
        entries,
        git: inspect_git(&target),
        notes: advisories(&target, &meta),
        target,
    })
}

/// Make the path absolute and `..`-free without resolving the final component.
///
/// The parent is canonicalised (so `a/../b/x` and symlinked parents are settled
/// exactly once, here) but the leaf is left alone, because a symlinked leaf is
/// something we must *see* in order to refuse it.
fn resolve(raw: &Path) -> Result<PathBuf> {
    let absolute = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        std::env::current_dir()
            .ctx("reading the current directory to resolve a relative target")?
            .join(raw)
    };

    let name = absolute
        .file_name()
        .ok_or_else(|| {
            Error::refused(laws::TARGET_MUST_EXIST, &absolute)
                .with_detail("a target must name something, not just a directory path")
        })?
        .to_os_string();
    let parent = absolute
        .parent()
        .ok_or_else(|| Error::refused(laws::TARGET_MUST_EXIST, &absolute))?;
    let parent = std::fs::canonicalize(parent).map_err(|_| {
        Error::refused(laws::TARGET_MUST_EXIST, &absolute)
            .with_detail("the containing directory does not exist")
    })?;
    Ok(parent.join(name))
}

/// Every location-based law, applied to a path that need not exist.
///
/// `put` uses this on its target; `restore` uses it on the destination, because
/// a law that forbids taking a file *from* somewhere and permits handing it
/// back *to* the same place is not a law. It is deliberately free of any
/// existence check so it can judge a destination that is not there yet.
pub fn refuse_forbidden_locations(target: &Path, vault: &Vault) -> Result<()> {
    let vault_root = std::fs::canonicalize(vault.root()).unwrap_or_else(|_| vault.root().into());
    if target == vault_root {
        return Err(Error::refused(laws::NOT_VAULT_ROOT, target));
    }
    if target.starts_with(&vault_root) {
        return Err(Error::refused(laws::NOT_IN_VAULT, target));
    }

    let tmp = std::fs::canonicalize("/tmp").unwrap_or_else(|_| PathBuf::from("/tmp"));
    if target.starts_with(&tmp) || target.starts_with("/tmp") {
        return Err(Error::refused(laws::NOT_IN_TMP, target));
    }

    if target
        .components()
        .any(|c| c.as_os_str() == std::ffi::OsStr::new(".git"))
    {
        return Err(Error::refused(laws::NOT_IN_GIT_DIR, target));
    }

    // The transcript law is a STANDING exclusion, so it must not depend on the
    // environment being intact. Matching on the component pair rather than on
    // `$HOME` means it still fires when HOME is unset (agents routinely run
    // with sanitised environments) and when a component of the home path is a
    // symlink, either of which would slip past a `starts_with($HOME/...)`.
    let components: Vec<&std::ffi::OsStr> = target.components().map(|c| c.as_os_str()).collect();
    for pair in components.windows(2) {
        if pair[0] == std::ffi::OsStr::new(".claude")
            && TRANSCRIPT_DIRS
                .iter()
                .any(|d| pair[1] == std::ffi::OsStr::new(d))
        {
            return Err(
                Error::refused(laws::NO_TRANSCRIPTS, target).with_detail(format!(
                    ".claude/{} is a session store",
                    pair[1].to_string_lossy()
                )),
            );
        }
    }
    // Belt and braces: the same law via a canonicalised home, which also covers
    // a session store relocated outside a `.claude` directory.
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        let home = PathBuf::from(home);
        let home = std::fs::canonicalize(&home).unwrap_or(home);
        for dir in TRANSCRIPT_DIRS {
            if target.starts_with(home.join(".claude").join(dir)) {
                return Err(Error::refused(laws::NO_TRANSCRIPTS, target)
                    .with_detail(format!("~/.claude/{dir} is a session store")));
            }
        }
    }

    for prefix in Vault::extra_deny_prefixes() {
        let prefix = std::fs::canonicalize(&prefix).unwrap_or(prefix);
        if target.starts_with(&prefix) {
            return Err(Error::refused(laws::DENIED_PREFIX, target)
                .with_detail(format!("prefix: {}", prefix.display())));
        }
    }
    Ok(())
}

/// Ask git about the target. Never fatal: a machine without git, or a target
/// outside every repository, is a perfectly ordinary situation.
fn inspect_git(target: &Path) -> GitInfo {
    let Some(parent) = target.parent() else {
        return GitInfo {
            repo_root: None,
            check_ignore: "not evaluated (target has no parent directory)".into(),
        };
    };
    let Some(repo_root) = vault::repo_root(parent) else {
        return GitInfo {
            repo_root: None,
            check_ignore: "not evaluated (target is not inside a git repository)".into(),
        };
    };

    let output = Command::new("git")
        .arg("-C")
        .arg(&repo_root)
        .arg("check-ignore")
        .arg("-v")
        .arg("--")
        .arg(target)
        .output();

    let check_ignore = match output {
        Ok(out) if out.status.success() => {
            let rule = String::from_utf8_lossy(&out.stdout).trim().to_string();
            format!("IGNORED by `{rule}` — informational only, never authorization")
        }
        Ok(out) if out.status.code() == Some(1) => {
            "not ignored by git (tracked or untracked)".to_string()
        }
        Ok(out) => format!(
            "git check-ignore failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(e) => format!("git check-ignore could not be run: {e}"),
    };

    GitInfo {
        repo_root: Some(repo_root),
        check_ignore,
    }
}

/// Non-refusing findings the operator must nevertheless see.
fn advisories(target: &Path, meta: &std::fs::Metadata) -> Vec<String> {
    let mut notes = Vec::new();
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let looks_like_a_log = name.ends_with(".log")
        || name.contains(".log.")
        || target
            .components()
            .any(|c| matches!(c.as_os_str().to_str(), Some("logs" | "log")));
    if looks_like_a_log {
        notes.push(
            "this looks like a log file — global Rule 28 and QUARANTINE.md §1 law 6 say an ACTIVE log is never moved; confirm nothing is writing to it"
                .to_string(),
        );
    }

    let secret_shaped = name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".key")
        || name.ends_with(".pem")
        || name.contains("secret")
        || name.contains("token")
        || name.contains("credential");
    if secret_shaped {
        notes.push(
            "this looks secret-bearing — its contents are never printed, and the vault stays 0700 (Rule 29)"
                .to_string(),
        );
    }

    if meta.len() == 0 && meta.is_file() {
        notes.push("the target is empty (0 bytes)".to_string());
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::laws::Law;

    fn law_of(err: &Error) -> Law {
        err.law().expect("expected a law-bearing refusal")
    }

    #[test]
    fn resolve_flattens_dot_dot_without_touching_a_symlinked_leaf() {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target/validate-tests");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("real.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(dir.join("real.txt"), dir.join("link.txt")).unwrap();

        let resolved = resolve(&dir.join("sub/../link.txt")).unwrap();
        assert_eq!(resolved, dir.join("link.txt"));
        assert!(
            std::fs::symlink_metadata(&resolved)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the leaf must stay a symlink so the law can refuse it"
        );
    }

    #[test]
    fn a_missing_parent_refuses_with_the_existence_law() {
        let err = resolve(Path::new("/nonexistent-qshelf-dir/child")).unwrap_err();
        assert_eq!(law_of(&err).id, laws::TARGET_MUST_EXIST.id);
    }

    #[test]
    fn advisories_flag_logs_secrets_and_empty_files() {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target/validate-notes");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let env_file = dir.join(".env");
        std::fs::write(&env_file, b"TOKEN=x").unwrap();
        let notes = advisories(&env_file, &std::fs::metadata(&env_file).unwrap());
        assert!(notes.iter().any(|n| n.contains("secret-bearing")));

        let log = dir.join("service.log");
        std::fs::write(&log, b"").unwrap();
        let notes = advisories(&log, &std::fs::metadata(&log).unwrap());
        assert!(notes.iter().any(|n| n.contains("Rule 28")));
        assert!(notes.iter().any(|n| n.contains("0 bytes")));
    }

    #[test]
    fn git_inspection_is_never_fatal_outside_a_repository() {
        let info = inspect_git(Path::new("/etc/hostname"));
        assert!(info.repo_root.is_none());
        assert!(info.check_ignore.contains("not inside a git repository"));
    }
}
