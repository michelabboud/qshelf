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
    /// Identity of the target as seen through the handle below.
    pub identity: crate::platform::FileId,
    /// An open handle to the target, held for as long as this `Validation`
    /// lives. The kernel cannot recycle an inode a descriptor still holds, so
    /// while this exists a file created at the same path is provably a
    /// different file — which is what makes the identity check in
    /// [`crate::movefs::move_path`] able to detect a swap at all. Remembering
    /// dev+inode without the pin would not: a delete-then-create in the same
    /// directory very often reuses the freed inode.
    _pin: std::sync::Arc<crate::platform::Handle>,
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

    // Same faithfulness problem, Windows spelling: a name NTFS would
    // alter (trailing dot/space) or refuse (reserved device name,
    // forbidden characters) cannot be recorded and later restored to the
    // same name. Always `None` on Unix.
    if let Some(name) = target.file_name()
        && let Some(reason) = crate::platform::illegal_name_reason(name)
    {
        return Err(Error::refused(laws::NAME_ILLEGAL, &target).with_detail(reason));
    }
    // Ancestor components too: a reserved or dot-stripped directory name
    // above the leaf would make the recorded path name a different place
    // than the one validated. Always `None` on Unix.
    for component in target.components() {
        if let std::path::Component::Normal(name) = component
            && let Some(reason) = crate::platform::illegal_name_reason(name)
        {
            return Err(Error::refused(laws::NAME_ILLEGAL, &target).with_detail(reason));
        }
    }

    refuse_forbidden_locations(&target, vault)?;

    if meta.is_dir() && !allow_dir {
        return Err(Error::refused(laws::DIR_NEEDS_FLAG, &target)
            .with_detail("re-run with --dir if you mean the whole tree"));
    }

    // Hashing comes last among the checks: there is no point reading a
    // multi-gigabyte tree that a location law was going to refuse anyway.
    let entries = hash::describe(&target)?;

    // L5, un-deferred: the same law applies to names INSIDE a tree. A lossy
    // record makes two distinct entries indistinguishable in the document a
    // human reads in the worst hour — measured: `x\xff.txt` and `x\xfe.txt`
    // both recorded as `x<FFFD>.txt`, same rel, different hash. The bytes
    // round-trip, but the manifest cannot tell them apart, and the law's own
    // rationale ("recording it would silently rename the very file the
    // manifest promises to restore") applies to members exactly as it does to
    // the top level.
    if let Some(bad) = hash::first_non_utf8_name(&target)? {
        return Err(
            Error::refused(laws::NAME_MUST_BE_UTF8, &target).with_detail(format!(
                "it contains {}, whose name is not valid UTF-8 — use the hand procedure in \
                 QUARANTINE.md §2 for this tree",
                bad.display()
            )),
        );
    }
    if let Some(bad) = hash::first_illegal_name(&target)? {
        return Err(Error::refused(laws::NAME_ILLEGAL, &target).with_detail(format!(
            "it contains {}, whose name is not legal on this filesystem — use the hand procedure in QUARANTINE.md §2 for this tree",
            bad.display()
        )));
    }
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

    // Pin the target. Opening a directory read-only is legal on Linux and is
    // what keeps a tree's identity as well as a file's.
    let pin = crate::platform::open_handle_no_follow(&target).ctx(format!(
        "opening {} to pin its identity for the move",
        target.display()
    ))?;
    let identity = crate::platform::identity_of_handle(&pin)
        .map_err(|e| Error::io(format!("reading the identity of {}", target.display()), e))?;

    Ok(Validation {
        identity,
        _pin: std::sync::Arc::new(pin),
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
pub fn resolve(raw: &Path) -> Result<PathBuf> {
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
    let parent = crate::platform::canonicalize(parent).map_err(|_| {
        Error::refused(laws::TARGET_MUST_EXIST, &absolute)
            .with_detail("the containing directory does not exist")
    })?;
    Ok(parent.join(name))
}

/// Resolve a DESTINATION — a path whose leaf may not exist yet — to the same
/// canonical form `put` resolves its target to, then apply every location law.
///
/// This is the whole of B1's fix, and it is one function rather than a second
/// copy of the checks. v0.2.0 made `--to` absolute and then compared it
/// textually with `starts_with`, so `work/../vault/x` and a symlinked parent
/// walked straight through every law: measured landing a payload inside the
/// vault root and under an operator's own deny prefix, while the item was
/// marked `restored`.
///
/// The leaf is deliberately NOT resolved (a symlink there is refused, not
/// followed); the parent is canonicalised, walking up until an existing
/// ancestor is found so that a destination two directories deep still resolves.
pub fn resolve_destination(raw: &Path) -> Result<PathBuf> {
    let absolute = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        std::env::current_dir()
            .ctx("reading the current directory to resolve a destination")?
            .join(raw)
    };

    // Pass one: settle `.` and `..` lexically, walking down from the root and
    // canonicalising each existing ancestor as we pass it. Canonicalising as we
    // go is what catches a SYMLINKED parent — `work/vaultlink/x` where
    // `vaultlink` points into the vault reads as an ordinary path and would
    // otherwise sail past a textual prefix check.
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        use std::path::Component;
        match component {
            // The prefix IS the drive on Windows; seeding from "/" would
            // resolve a D:\\ original onto the current drive.
            Component::Prefix(prefix) => {
                resolved = PathBuf::from(prefix.as_os_str());
            }
            Component::RootDir => {
                resolved.push(component.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                resolved.push(name);
                // Follow an existing symlink component immediately, so the
                // next `..` pops from where the link really points.
                if let Ok(canonical) = crate::platform::canonicalize(&resolved) {
                    resolved = canonical;
                }
            }
        }
    }

    // Pass two: canonicalise the deepest existing ancestor, in case a
    // component above the leaf became reachable only after the lexical pass.
    let mut existing = resolved.clone();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name.to_os_string());
                existing = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut out = crate::platform::canonicalize(&existing).unwrap_or(existing);
    for name in tail.iter().rev() {
        out.push(name);
    }
    Ok(out)
}

/// Every location-based law, applied to a path that need not exist.
///
/// `put` uses this on its target; `restore` uses it on the destination, because
/// a law that forbids taking a file *from* somewhere and permits handing it
/// back *to* the same place is not a law. It is deliberately free of any
/// existence check so it can judge a destination that is not there yet.
pub fn refuse_forbidden_locations(target: &Path, vault: &Vault) -> Result<()> {
    let vault_root =
        crate::platform::canonicalize(vault.root()).unwrap_or_else(|_| vault.root().into());
    if crate::platform::paths_equal_folded(target, &vault_root) {
        return Err(Error::refused(laws::NOT_VAULT_ROOT, target));
    }
    if crate::platform::path_starts_with_folded(target, &vault_root) {
        return Err(Error::refused(laws::NOT_IN_VAULT, target));
    }

    for temp_root in crate::platform::temp_roots() {
        let canonical_temp =
            crate::platform::canonicalize(&temp_root).unwrap_or_else(|_| temp_root.clone());
        if crate::platform::path_starts_with_folded(target, &canonical_temp)
            || crate::platform::path_starts_with_folded(target, &temp_root)
        {
            return Err(Error::refused(laws::NOT_IN_TMP, target));
        }
    }

    if target
        .components()
        .any(|c| crate::platform::component_eq(c.as_os_str(), ".git"))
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
        if crate::platform::component_eq(pair[0], ".claude")
            && TRANSCRIPT_DIRS
                .iter()
                .any(|d| crate::platform::component_eq(pair[1], d))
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
    if let Some(home) = crate::platform::home_dir() {
        let home = crate::platform::canonicalize(&home).unwrap_or(home);
        for dir in TRANSCRIPT_DIRS {
            if crate::platform::path_starts_with_folded(target, &home.join(".claude").join(dir)) {
                return Err(Error::refused(laws::NO_TRANSCRIPTS, target)
                    .with_detail(format!("~/.claude/{dir} is a session store")));
            }
        }
    }

    for prefix in Vault::extra_deny_prefixes() {
        let prefix = crate::platform::canonicalize(&prefix).unwrap_or(prefix);
        if crate::platform::path_starts_with_folded(target, &prefix) {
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
        crate::platform::create_symlink(&dir.join("real.txt"), &dir.join("link.txt")).unwrap();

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

/// Proof that a read-only inspection happened, and what it found.
///
/// This is Rule 32 as a type rather than as a convention (Q12). The struct has
/// a private field, so it **cannot be constructed outside this module**, and
/// [`crate::movefs::move_path`] consumes one BY VALUE — so a caller cannot
/// move a path it has not had validated, cannot reuse an authorisation, and
/// cannot pass a hand-made entry list.
///
/// v0.2.0 claimed this and did not have it: `move_path` took `&[PayloadEntry]`,
/// a `pub` struct with `pub` fields, so `move_path(&s, &d, &[], opts)`
/// compiled. The guarantee held only because there happened to be two call
/// sites.
#[derive(Debug)]
pub struct MoveAuthorization {
    pub(crate) source: PathBuf,
    pub(crate) entries: Vec<PayloadEntry>,
    pub(crate) identity: crate::platform::FileId,
    /// Unconstructable outside this module. The whole point.
    _sealed: (),
}

impl MoveAuthorization {
    pub fn source(&self) -> &Path {
        &self.source
    }

    /// Test-only constructor, compiled out of every non-test build.
    ///
    /// Its existence is what lets `movefs`'s own unit tests exercise the mover
    /// directly; because it is `#[cfg(test)]`, production code — and even the
    /// integration tests, which link the library as an external crate — still
    /// cannot forge one.
    #[cfg(test)]
    pub fn for_test(
        source: &Path,
        entries: Vec<PayloadEntry>,
        identity: crate::platform::FileId,
    ) -> Self {
        MoveAuthorization {
            source: source.to_path_buf(),
            entries,
            identity,
            _sealed: (),
        }
    }
}

impl Validation {
    /// Turn an evaluated validation into permission to move exactly this file.
    pub fn authorize_move(&self) -> MoveAuthorization {
        MoveAuthorization {
            source: self.target.clone(),
            entries: self.entries.clone(),
            identity: self.identity,
            _sealed: (),
        }
    }
}

/// The restore path's authorisation.
///
/// **Honest limit, stated rather than papered over:** unlike
/// [`Validation::authorize_move`], this constructor cannot *prove* its inputs
/// came from an inspection — it is given a manifest's entry list by its caller.
/// What it does enforce is that the payload is opened and pinned here, and that
/// its on-disk shape is re-derived and compared against those entries inside
/// this function, so the verification cannot be skipped by the caller. That is
/// weaker than `put`'s guarantee and it has exactly one caller
/// (`cmd::restore`). ADR 0002 and ARCHITECTURE.md say so in those words.
pub fn authorize_restore(source: &Path, entries: &[PayloadEntry]) -> Result<MoveAuthorization> {
    let pin = crate::platform::open_handle_no_follow(source).ctx(format!(
        "opening {} to pin it before restoring",
        source.display()
    ))?;
    let identity = crate::platform::identity_of_handle(&pin)
        .map_err(|e| Error::io(format!("reading the identity of {}", source.display()), e))?;

    // The comparison happens HERE, not at the call site, so no caller can
    // obtain an authorisation without it having been made.
    let actual = hash::describe(source)?;
    crate::movefs::verify_entries(entries, &actual, laws::PAYLOAD_INTEGRITY)?;

    Ok(MoveAuthorization {
        source: source.to_path_buf(),
        entries: entries.to_vec(),
        identity,
        _sealed: (),
    })
}

/// Permission to destroy a payload, obtainable only by passing the integrity
/// check inside this constructor.
///
/// `close --outcome deleted` used to call `remove_dir_all` directly after
/// turning a hash mismatch into warning text. Now the verification is the only
/// door to the type that the deletion requires, so "delete without verifying"
/// is not an expressible program.
#[derive(Debug)]
pub struct DeletionAuthorization {
    pub(crate) payload: PathBuf,
    pub(crate) verified: String,
    /// The entries the payload was proven to be, carried so that
    /// [`crate::movefs::delete_payload`] can re-check them IMMEDIATELY before
    /// destroying anything. R7: v0.2.1's token carried only a path, so
    /// anything that changed between the check and the `remove_dir_all` was
    /// destroyed unvalidated — a window a concurrent lane can hit by accident.
    pub(crate) entries: Vec<PayloadEntry>,
    _sealed: (),
}

impl DeletionAuthorization {
    pub fn payload(&self) -> &Path {
        &self.payload
    }
    /// What the verification concluded, for the manifest.
    pub fn verified(&self) -> &str {
        &self.verified
    }

    /// What the payload was proven to be.
    pub fn entries(&self) -> &[PayloadEntry] {
        &self.entries
    }
}

/// Verify a payload against its manifest and, only on success, hand back
/// permission to destroy it.
pub fn authorize_payload_deletion(
    payload: &Path,
    entries: &[PayloadEntry],
    item_name: &str,
) -> Result<DeletionAuthorization> {
    let actual = hash::describe_payload_dir(payload).map_err(|e| {
        Error::refused_str(laws::PAYLOAD_INTEGRITY, item_name).with_detail(format!(
            "its payload could not be read ({e}), so it cannot be shown to be what was \
             approved — nothing was deleted"
        ))
    })?;
    crate::movefs::verify_entries(entries, &actual, laws::PAYLOAD_INTEGRITY)?;
    Ok(DeletionAuthorization {
        payload: payload.to_path_buf(),
        verified: "payload matched its manifest at deletion time".to_string(),
        entries: entries.to_vec(),
        _sealed: (),
    })
}
