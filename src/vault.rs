//! The vault: its layout, its states, and how items are named and found.
//!
//! The layout *is* the lifecycle (ADR 0001): an item's directory tells you its
//! state, and changing state is a `rename(2)` of that directory. There is no
//! status field anywhere that can disagree with where the bytes actually are.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, IoContext, Result};
use crate::laws;

/// Directory permissions for everything the vault owns: owner only.
/// `QUARANTINE.md` §2 — "exists at `~/.quarantine/`, all `0700`".
pub const VAULT_MODE: u32 = 0o700;

/// Environment variable that relocates the vault. Exists so tests never touch
/// the real vault, and so an operator can point at an alternative volume.
pub const ROOT_ENV: &str = "QSHELF_ROOT";

/// Colon-separated extra path prefixes that `put` must refuse. Additive only —
/// it can never switch a built-in law off.
pub const DENY_ENV: &str = "QSHELF_DENY_PREFIXES";

/// Test/diagnostic hook: report this filesystem type for the vault root
/// instead of asking the OS, so the filesystem law can be exercised end to
/// end without a FAT stick or a tmpfs. **It can only make qshelf more
/// careful:** it is honoured only when it names a filesystem the law
/// refuses or warns about (FAT family, RAM-backed, network or passthrough),
/// so no value of it can talk qshelf into trusting a filesystem.
pub const TEST_FILESYSTEM_ENV: &str = "QSHELF_TEST_FILESYSTEM";

/// How long a losing lane waits for a racing rename to finish before it
/// believes what it sees: `SETTLE_POLLS` checks `SETTLE_INTERVAL` apart.
/// A cross-directory Windows rename unlinks before it links, and the macOS
/// and Windows claim dance briefly leaves an empty placeholder, so for a
/// moment both sides of a won race can look intact.
const SETTLE_POLLS: u32 = 20;
const SETTLE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(10);

/// Poll `done` through the settle window; whether it became true.
fn settle(mut done: impl FnMut() -> bool) -> bool {
    for _ in 0..SETTLE_POLLS {
        if done() {
            return true;
        }
        std::thread::sleep(SETTLE_INTERVAL);
    }
    done()
}

/// The filesystem type the vault law judges `path` by.
fn vault_filesystem(path: &Path) -> Option<String> {
    let actual = crate::platform::filesystem_name(path);
    // A warning-only test value must never downgrade a real refusal.
    if actual.as_deref().is_some_and(|fs| {
        crate::platform::is_fat_family(fs)
            || crate::platform::is_ram_backed(fs)
            || crate::platform::opaque_local_volume(fs)
    }) {
        return actual;
    }
    if let Some(forced) = std::env::var_os(TEST_FILESYSTEM_ENV) {
        let forced = forced.to_string_lossy().into_owned();
        if crate::platform::is_fat_family(&forced)
            || crate::platform::is_ram_backed(&forced)
            || crate::platform::is_network_or_virtual(&forced)
        {
            return Some(forced);
        }
    }
    actual
}

/// The strong, versioned sentinel that marks a directory as a qshelf vault.
///
/// Adoption of a NON-EMPTY directory requires this file and nothing else.
/// Generic names — `config.toml`, `db/`, `ledger.db` — are not evidence: any
/// application directory might hold one, and mistaking one for a vault let
/// v0.2.0 chmod and populate a stranger's directory.
pub const SENTINEL_FILE: &str = ".qshelf-vault";

/// Layout version this qshelf speaks. Bumped only by a change to what the
/// vault directory means, never by a code change that leaves the layout alone.
pub const LAYOUT_VERSION: u32 = 1;

/// Written into a fresh sentinel.
pub const SENTINEL_CONTENT: &str = "\
# This directory is a qshelf quarantine vault.
# qshelf refuses to adopt a non-empty directory without this file.
layout-version: 1
";

/// The lifecycle states, which are exactly the vault's subdirectories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Inbox,
    Held,
    Closed,
    Db,
}

impl State {
    pub const ALL: [State; 4] = [State::Inbox, State::Held, State::Closed, State::Db];

    pub fn dir_name(self) -> &'static str {
        match self {
            State::Inbox => "inbox",
            State::Held => "held",
            State::Closed => "closed",
            State::Db => "db",
        }
    }

    /// The word this state writes into the INDEX ledger.
    pub fn index_status(self) -> &'static str {
        match self {
            State::Inbox => "inbox",
            State::Held => "held",
            // `closed` is not an INDEX status word: a closed item is either
            // `restored` or `deleted`, and the verb that closes it says which.
            State::Closed => "closed",
            State::Db => "inbox",
        }
    }
}

/// A quarantine item: one directory, one manifest, one payload.
#[derive(Debug, Clone)]
pub struct Item {
    pub name: String,
    pub state: State,
    pub dir: PathBuf,
}

const INVENTORY_PREFIX: &str = "@inventory:";

/// A legacy Unix directory can have the exact spelling of an inventory
/// key. Give that physical item an explicit, pasteable form. The slash
/// can never be part of a basename, so this encoding is injective.
pub(crate) fn physical_key(name: &str) -> String {
    if name.starts_with(INVENTORY_PREFIX) {
        format!("./{name}")
    } else {
        name.to_owned()
    }
}

impl Item {
    pub fn manifest_path(&self) -> PathBuf {
        self.dir.join("MANIFEST.md")
    }

    /// A separate catalog entry may describe a legacy multi-path recovery.
    /// Never use this pair for restore or deletion.
    pub(crate) fn index_source(&self) -> (String, PathBuf) {
        let original = self.manifest_path();
        let inventory = self.dir.join("INVENTORY.md");
        let plain = |p: &Path| {
            fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
                && crate::platform::link_count(p) == 1
        };
        if matches!(self.state, State::Held | State::Db)
            && plain(&inventory)
            && plain(&original)
            && let Ok(raw) = fs::read_to_string(&original)
            && !raw
                .lines()
                .any(|line| line.trim_start().starts_with("- original path:"))
            && crate::manifest::Manifest::load(&original).is_err()
            && let Ok(hash) = crate::hash::sha256_file(&original)
            && let Ok(text) = fs::read_to_string(&inventory)
            && text.lines().next() == Some(format!("# qshelf inventory {hash}").as_str())
        {
            return (
                format!("{INVENTORY_PREFIX}{}:{}", self.state.dir_name(), self.name),
                inventory,
            );
        }
        (physical_key(&self.name), original)
    }

    pub fn payload_dir(&self) -> PathBuf {
        self.dir.join("payload")
    }

    /// True when the payload directory is absent or contains nothing — the
    /// shape of an item whose goods have been restored or approval-deleted.
    pub fn payload_is_empty(&self) -> Result<bool> {
        let payload = self.payload_dir();
        if !payload.exists() {
            return Ok(true);
        }
        let mut entries = fs::read_dir(&payload).ctx(format!("reading {}", payload.display()))?;
        Ok(entries.next().is_none())
    }
}

#[derive(Debug, Clone)]
pub struct Vault {
    root: PathBuf,
    /// Warnings raised while opening the vault (loose permissions tightened, a
    /// root inside a git repository). Surfaced by the caller rather than
    /// printed here, so library code stays quiet.
    warnings: Vec<String>,
}

impl Vault {
    /// Resolve the root, then assert the layout exists with the right modes.
    ///
    /// This runs on every invocation, including read-only ones: a vault that
    /// half-exists is worse than one that does not exist, and the cost is four
    /// `mkdir` calls that almost always no-op.
    pub fn open() -> Result<Self> {
        let root = Self::resolve_root()?;
        let mut vault = Vault {
            root,
            warnings: Vec::new(),
        };
        vault.ensure_layout()?;
        Ok(vault)
    }

    /// Where the vault *would* be, resolved from `QSHELF_ROOT` or `$HOME`.
    ///
    /// Pure resolution: this creates nothing and touches no filesystem state
    /// beyond the checks it needs. `open()` is what builds the layout. Public
    /// so surfaces that must render on a machine where the vault cannot be
    /// created — the front door, like `laws` — can still say where it looked.
    pub fn resolve_root() -> Result<PathBuf> {
        if let Some(raw) = std::env::var_os(ROOT_ENV) {
            let path = PathBuf::from(&raw);
            if path.as_os_str().is_empty() {
                return Err(Error::env(format!("{ROOT_ENV} is set but empty")));
            }
            if !crate::platform::is_fully_qualified(&path) {
                return Err(Error::env(format!(
                    "{ROOT_ENV} must be an absolute path (got {})",
                    path.display()
                )));
            }
            return Ok(path);
        }
        let home = crate::platform::home_dir().ok_or_else(|| {
            Error::env(format!(
                "HOME (USERPROFILE on Windows) is unset, so the default vault path cannot be resolved — set {ROOT_ENV}"
            ))
        })?;
        Ok(home.join(".quarantine"))
    }

    /// Is this root safe to treat as a vault?
    ///
    /// `ensure_layout` chmods the root to 0700 and creates five entries inside
    /// it, on EVERY invocation — including read-only ones like `status`. A
    /// mistyped `QSHELF_ROOT=/home` would therefore lock every other user out
    /// of their home directory and litter it, without anyone asking for a
    /// destructive operation at all. So a root is only adopted if it is `/`-
    /// safe, is not a home directory, and is either absent, empty, or already
    /// recognisably a vault.
    pub(crate) fn check_root_is_adoptable(&self) -> Result<()> {
        self.adoptability().map(|_| ())
    }

    /// Where a vault may live, and what it may not be created on.
    ///
    /// F2: the filesystem law (FAT family; RAM-backed) is ENFORCED only when
    /// this command would create the vault — root absent or empty. v0.5.0
    /// enforced it on every open, so a vault a 0.4.x qshelf had already
    /// filled on an exFAT stick could no longer even be restored from. An
    /// existing vault on such a filesystem gets a loud warning instead, and
    /// every verb keeps working: refusing to hand back what is already
    /// shelved protects nothing.
    fn filesystem_law(&self, canonical: &Path, creating: bool) -> Result<Vec<String>> {
        let mut warnings = Vec::new();
        let Some(fs_name) = vault_filesystem(canonical) else {
            return Ok(warnings);
        };
        let hazard = if crate::platform::is_fat_family(&fs_name) {
            Some(format!(
                "a filesystem of type {fs_name}, which has no access control lists and no \
                 stable file identity — use NTFS, ext4, APFS or another ACL-capable filesystem"
            ))
        } else if crate::platform::is_ram_backed(&fs_name) {
            Some(format!(
                "a filesystem of type {fs_name}, which is held in memory and emptied at the \
                 next reboot — a vault there is a deletion with extra steps"
            ))
        } else if crate::platform::opaque_local_volume(&fs_name) {
            Some(format!(
                "an opaque {fs_name} mount. The backing filesystem could be FAT or exFAT. \
                 Use a native local disk, or run qshelf on Windows to check a Windows drive"
            ))
        } else {
            None
        };
        match hazard {
            Some(why) if creating => {
                return Err(Error::refused(laws::VAULT_FILESYSTEM, &self.root)
                    .with_detail(format!("the vault would live on {why}")));
            }
            Some(why) => warnings.push(format!(
                "THIS VAULT LIVES ON {why}. qshelf no longer creates vaults there; this one \
                 already exists, so every verb still works — restore or move its items to a \
                 vault on a suitable filesystem"
            )),
            None if creating && crate::platform::is_network_or_virtual(&fs_name) => {
                warnings.push(format!(
                    "creating the vault on a mount of type {fs_name}. qshelf cannot see the \
                     backing filesystem. Check its support for access control and stable file \
                     identity with `qshelf doctor`"
                ));
            }
            None => {}
        }
        Ok(warnings)
    }

    fn adoptability(&self) -> Result<Vec<String>> {
        // Structural refusals first — these hold no matter what the directory
        // contains, because they are about WHERE a vault may live at all.
        if self.root.parent().is_none() {
            return Err(Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root)
                .with_detail("the filesystem root is not a vault"));
        }
        if let Some(home) = crate::platform::home_dir()
            && crate::platform::paths_equal_folded(&self.root, &home)
        {
            return Err(Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root)
                .with_detail("a home directory is not a vault"));
        }

        // QUARANTINE.md §1 law 4, applied to the vault itself rather than only
        // to its targets. v0.2.0 refused to TAKE a file from /tmp but would
        // happily PUT one into a /tmp-rooted vault, which is worse: the source
        // is removed and the only copy sits somewhere a reboot eats.
        //
        // R1: resolved through the SAME function a restore destination uses.
        // The old `canonicalize().unwrap_or(raw)` silently degraded to a
        // lexical check whenever the root did not exist yet — which is the
        // normal case when creating a vault — so `..` and a symlinked parent
        // walked straight through. This is fable's B1 disease in its last den.
        let canonical =
            crate::validate::resolve_destination(&self.root).unwrap_or_else(|_| self.root.clone());
        // The lexical home/root refusals above are spelling-sensitive in
        // effect (`$HOME/..`, a symlinked home); recheck on the canonical
        // form the temp and repo laws already use.
        if canonical.parent().is_none() {
            return Err(Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root)
                .with_detail("the filesystem root is not a vault"));
        }
        if let Some(home) = crate::platform::home_dir() {
            let home = crate::platform::canonicalize(&home).unwrap_or(home);
            if crate::platform::paths_equal_folded(&canonical, &home) {
                return Err(Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root)
                    .with_detail("a home directory is not a vault"));
            }
        }
        for temp_root in crate::platform::temp_roots() {
            let canonical_temp =
                crate::platform::canonicalize(&temp_root).unwrap_or_else(|_| temp_root.clone());
            if crate::platform::path_starts_with_folded(&canonical, &canonical_temp)
                || crate::platform::path_starts_with_folded(&canonical, &temp_root)
            {
                return Err(Error::refused(laws::VAULT_ROOT_IN_TMP, &self.root));
            }
        }
        // Likewise the repo rule: a vault inside a repository is a vault git
        // can see, commit, and clean. v0.2.0 only warned.
        if let Some(repo) = repo_root(&canonical) {
            return Err(Error::refused(laws::VAULT_ROOT_IN_REPO, &self.root)
                .with_detail(format!("it is inside the repository at {}", repo.display())));
        }

        // A dangling parent symlink reaches `create_dir_all` and surfaces a raw
        // `File exists (os error 17)`. Safe, but off-contract: this codebase's
        // rule is that a refusal cites the law it enforces.
        if let Some(parent) = canonical.parent()
            && std::fs::symlink_metadata(parent).is_ok()
            && !parent.exists()
        {
            return Err(
                Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root).with_detail(format!(
                    "its parent {} is a symlink pointing at nothing — qshelf will not create a \
                     vault through a broken link",
                    parent.display()
                )),
            );
        }

        let mut names = Vec::new();
        match fs::read_dir(&self.root) {
            // Absent: we are about to create it.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::io(format!("reading {}", self.root.display()), e)),
            Ok(entries) => {
                for entry in entries {
                    let entry =
                        entry.ctx(format!("reading an entry of {}", self.root.display()))?;
                    names.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
        // Absent or empty: this command would CREATE the vault.
        let creating = names.is_empty();
        let warnings = self.filesystem_law(&canonical, creating)?;
        if creating {
            return Ok(warnings);
        }

        // A NON-EMPTY directory is adopted only on strong evidence.
        //
        // v0.2.0 accepted any single generic marker — `config.toml`, `db/`,
        // `ledger.db` — so pointing QSHELF_ROOT at an application directory
        // that happened to contain one of those names let even `status` chmod
        // it to 0700, create five entries in it, and add qshelf's DDL to an
        // unrelated SQLite file. One familiar name is not proof.
        if names.iter().any(|n| n == SENTINEL_FILE) {
            return self.check_sentinel(&canonical).map(|()| warnings);
        }

        // Vaults created before v0.2.1 have no sentinel, and refusing them all
        // would take every existing vault in the fleet offline — including the
        // real one, and including `restore`. So a COMPLETE legacy layout is
        // accepted as evidence in its own right: the ledger plus all four
        // state directories together. That combination is not something an
        // unrelated directory has by accident, which is the property the
        // single-marker rule lacked.
        // R2: by TYPE, not by name. `db` as a *file* used to pass this check,
        // after which `ensure_dir` chmodded the root and created the missing
        // directories before failing — so `status` against a non-vault did
        // mutate something, contradicting its own test's name.
        let index_is_a_file = canonical
            .join("INDEX.md")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file());
        let states_are_directories = State::ALL.iter().all(|state| {
            canonical
                .join(state.dir_name())
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir())
        });
        if index_is_a_file && states_are_directories {
            return Ok(warnings);
        }

        Err(
            Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root).with_detail(format!(
                "it holds {} entries, has no `{SENTINEL_FILE}` sentinel, and is not a complete \
                 pre-0.2.1 vault layout (INDEX.md plus inbox/ held/ closed/ db/). qshelf will \
                 not take over a directory it cannot recognise. If this really is a vault: \
                 printf 'layout-version: {LAYOUT_VERSION}\\n' > {}/{SENTINEL_FILE}",
                names.len(),
                self.root.display()
            )),
        )
    }

    /// Validate the sentinel by TYPE and CONTENT, not by name.
    ///
    /// R2: v0.2.1 accepted any directory entry called `.qshelf-vault` —
    /// junk, a directory, a symlink, an unreadable file, a version from the
    /// future. A name is not evidence, which was the whole lesson of the
    /// single-marker rule it replaced.
    fn check_sentinel(&self, canonical: &Path) -> Result<()> {
        let path = canonical.join(SENTINEL_FILE);

        // No-follow: a symlink named like a sentinel is not a sentinel, and
        // following one would let a link decide what this directory is.
        let meta = std::fs::symlink_metadata(&path).map_err(|e| {
            Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root)
                .with_detail(format!("its `{SENTINEL_FILE}` could not be examined: {e}"))
        })?;
        if !meta.is_file() {
            return Err(
                Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root).with_detail(format!(
                    "its `{SENTINEL_FILE}` is a {}, not a regular file",
                    kind_name(&meta)
                )),
            );
        }

        let text = std::fs::read_to_string(&path).map_err(|e| {
            Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root)
                .with_detail(format!("its `{SENTINEL_FILE}` could not be read: {e}"))
        })?;
        let version = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("layout-version:"))
            .and_then(|v| v.trim().parse::<u32>().ok());

        match version {
            Some(v) if v == LAYOUT_VERSION => Ok(()),
            Some(v) if v < LAYOUT_VERSION => Ok(()),
            Some(v) => Err(
                Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root).with_detail(format!(
                    "its sentinel declares layout version {v}, and this qshelf speaks \
                     {LAYOUT_VERSION} — a newer qshelf made this vault; upgrade rather than \
                     writing into it"
                )),
            ),
            // v0.2.1 treated an unparseable sentinel as "a human wrote it" and
            // adopted. A file that says nothing is not a statement.
            None => Err(
                Error::refused(laws::VAULT_ROOT_UNSAFE, &self.root).with_detail(format!(
                    "its `{SENTINEL_FILE}` carries no `layout-version:` line, so it does not \
                     say what it is. Write one: printf 'layout-version: {LAYOUT_VERSION}\\n' > {}",
                    path.display()
                )),
            ),
        }
    }

    fn ensure_layout(&mut self) -> Result<()> {
        let warnings = self.adoptability()?;
        self.warnings.extend(warnings);
        self.ensure_dir(&self.root.clone())?;
        for state in State::ALL {
            self.ensure_dir(&self.root.join(state.dir_name()))?;
        }

        // The sentinel is what makes this directory adoptable next time. It
        // is written last of the structural entries and never rewritten, so a
        // vault an operator has annotated keeps their words.
        let sentinel = self.root.join(SENTINEL_FILE);
        if std::fs::symlink_metadata(&sentinel).is_err() {
            let upgrading = self.index_path().exists();
            // R2: `create_new` is O_EXCL, and O_NOFOLLOW refuses to write
            // through a symlink someone left at the name. A sentinel is the
            // thing that establishes trust in a directory; creating it must
            // not be the step that trusts something.
            use std::io::Write as _;
            match crate::platform::create_file_excl_owner_only(&sentinel) {
                Ok(mut file) => {
                    file.write_all(SENTINEL_CONTENT.as_bytes())
                        .ctx(format!("writing {}", sentinel.display()))?;
                }
                // Another lane won the race and wrote it; that is fine.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    return Err(Error::io(format!("creating {}", sentinel.display()), e));
                }
            }
            if upgrading {
                self.warnings.push(format!(
                    "wrote {} — this vault predates v0.2.1 and is now marked as a vault, so \
                     qshelf can recognise it without guessing from directory names",
                    sentinel.display()
                ));
            }
        }

        // README.md and INDEX.md are never rewritten if present — they may
        // carry an operator's own notes and a ledger we must not touch.
        //
        // F5: created with O_EXCL. The old `if !exists { fs::write }` let two
        // first runs race: the second's truncating write could wipe a row the
        // first had already appended. The loser now finds the file and leaves
        // it alone.
        let index = self.index_path();
        self.create_if_absent(&index, DEFAULT_INDEX)?;
        let readme = self.root.join("README.md");
        self.create_if_absent(&readme, DEFAULT_README)?;

        if in_git_repo(&self.root) {
            self.warnings.push(format!(
                "vault root {} is inside a git repository — QUARANTINE.md §1 law 4 says the vault lives outside every repo",
                self.root.display()
            ));
        }
        Ok(())
    }

    /// Write `contents` to a NEW owner-only file at `path`; an existing file
    /// (or anything else at the name) is left exactly as it is.
    fn create_if_absent(&self, path: &Path, contents: &str) -> Result<()> {
        use std::io::Write as _;
        match crate::platform::create_file_excl_owner_only(path) {
            Ok(mut file) => file
                .write_all(contents.as_bytes())
                .ctx(format!("writing {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(Error::io(format!("creating {}", path.display()), e)),
        }
    }

    /// Create the directory 0700 if missing; tighten it if it exists with bits
    /// set for anyone but the owner. Quarantined files are frequently secrets;
    /// a group-readable vault is a leak waiting to happen.
    fn ensure_dir(&mut self, path: &Path) -> Result<()> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => match crate::platform::owner_only_ok(path) {
                Ok(true) => Ok(()),
                Ok(false) => {
                    crate::platform::set_owner_only(path, true)
                        .ctx(format!("tightening {} to 0700", path.display()))?;
                    self.warnings.push(format!(
                        "tightened {} to 0700 (the vault is owner-only)",
                        path.display()
                    ));
                    Ok(())
                }
                Err(e) => Err(Error::io(
                    format!("checking the permissions of {}", path.display()),
                    e,
                )),
            },
            Ok(_) => Err(Error::env(format!(
                "{} exists but is not a directory — the vault layout cannot be asserted",
                path.display()
            ))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                crate::platform::create_dir_mode(path, VAULT_MODE, true)
                    .ctx(format!("creating {} with mode 0700", path.display()))
            }
            Err(e) => Err(Error::io(format!("stat {}", path.display()), e)),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A vault handle that touches nothing: no layout assertion, no
    /// tightening, no sentinel. For read-only surfaces that must inspect
    /// the root the way it lies (`doctor`).
    pub(crate) fn at_root(root: PathBuf) -> Self {
        Vault {
            root,
            warnings: Vec::new(),
        }
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn index_path(&self) -> PathBuf {
        self.root.join("INDEX.md")
    }

    /// The lock file guarding INDEX.md. A dedicated file rather than INDEX.md
    /// itself, because updating a status rewrites the ledger and a rewrite
    /// swaps the inode a competing lock would be holding.
    pub fn index_lock_path(&self) -> PathBuf {
        self.root.join(".index.lock")
    }

    pub fn state_dir(&self, state: State) -> PathBuf {
        self.root.join(state.dir_name())
    }

    /// Every item in a state, sorted by name (which sorts by date, then
    /// system, then task, then sequence).
    pub fn items_in(&self, state: State) -> Result<Vec<Item>> {
        let dir = self.state_dir(state);
        let mut items = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(items),
            Err(e) => return Err(Error::io(format!("reading {}", dir.display()), e)),
        };
        for entry in entries {
            let entry = entry.ctx(format!("reading an entry of {}", dir.display()))?;
            // `symlink_metadata`, not `is_dir()`: a symlink placed in a state
            // directory would otherwise be treated as an item, and `close
            // --outcome deleted` would follow it out of the vault.
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            items.push(Item {
                name,
                state,
                dir: entry.path(),
            });
        }
        items.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(items)
    }

    /// Find an item by directory name across every state.
    ///
    /// Accepts a bare name (`2026-08-15_repo_task_01`) or an exact vault path, so an operator can paste a path straight out of a `list` line.
    pub fn find_item(&self, needle: &str) -> Result<Item> {
        self.find_item_observed(needle, || {})
    }

    fn find_item_observed(&self, needle: &str, after_first: impl Fn()) -> Result<Item> {
        if needle.chars().any(char::is_control) {
            return Err(Error::refused_str(
                laws::ITEM_NAME_INVALID,
                needle.escape_debug().to_string(),
            ));
        }
        let requested = needle.trim_end_matches('/');
        let name = Path::new(requested)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| requested.to_owned());
        // `Path::new("..").file_name()` is None, so the fallback above would
        // otherwise hand back the literal `..` — and `inbox/..` IS a directory,
        // which would make the vault root itself look like an item to every
        // verb including the deleting one.
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return Err(Error::refused_str(laws::ITEM_NAME_INVALID, name));
        }
        // A pasted inventory key must never authorize a physical item.
        // Allow an explicit ./name or an exact path inside this vault
        // for legacy directories. Never redirect a path to another state.
        let exact = State::ALL
            .iter()
            .any(|&state| self.state_dir(state).join(&name) == Path::new(requested));
        let explicit_name = needle.strip_prefix("./") == Some(name.as_str());
        let bare = requested == name && !name.starts_with(INVENTORY_PREFIX);
        if !exact && !explicit_name && !bare {
            return Err(Error::refused_str(laws::ITEM_NAME_INVALID, needle));
        }
        let mut found: Option<Item> = None;
        for state in State::ALL {
            let dir = self.state_dir(state).join(&name);
            // Do not resolve an ambiguous short name by state order.
            // An inaccessible state cannot establish uniqueness either.
            match fs::symlink_metadata(&dir) {
                Ok(meta) if meta.is_dir() => {
                    if let Some(first) = &found {
                        match fs::symlink_metadata(&first.dir) {
                            Ok(meta) if meta.is_dir() => return Err(
                                Error::refused_str(laws::ITEM_NAME_INVALID, name).with_detail(
                                    "multiple states match this name, resolve the conflict before retrying",
                                ),
                            ),
                            Err(e) if e.kind() != std::io::ErrorKind::NotFound =>
                                return Err(Error::io(format!("checking {}", first.dir.display()), e)),
                            _ => return Err(Error::refused_str(laws::ITEM_STATE, name)
                                .with_detail("another actor moved the item during lookup, retry")),
                        }
                    }
                    after_first();
                    found = Some(Item {
                        name: name.clone(),
                        state,
                        dir,
                    });
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(Error::io(format!("checking {}", dir.display()), e)),
            }
        }
        found
            .filter(|item| !exact || item.dir == Path::new(requested))
            .ok_or_else(|| Error::refused_str(laws::ITEM_MUST_EXIST, name))
    }

    /// Refuse known collisions before changing the manifest or payload.
    /// The final no-replace move still handles later racing occupants.
    pub(crate) fn check_destination(&self, item: &Item, state: State) -> Result<()> {
        let dest = self.state_dir(state).join(&item.name);
        match fs::symlink_metadata(&dest) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::io(format!("checking {}", dest.display()), e)),
            Ok(_) => Err(self.explain_if_vanished(
                item,
                state,
                Error::refused_str(laws::ITEM_STATE, &item.name)
                    .with_detail(format!("destination {} is occupied", dest.display())),
            )),
        }
    }

    /// Claim a fresh item directory under `inbox/`.
    ///
    /// The sequence is the first two-digit number not already used by *any*
    /// state — an item that moved to `held/` must not have its name reused, or
    /// the INDEX ledger would have two rows meaning different things. The claim
    /// itself is `mkdir`, which is atomic: two lanes racing for `_01` cannot
    /// both win, and the loser simply takes `_02`.
    pub fn allocate_item_dir(&self, date: &str, system: &str, task: &str) -> Result<Item> {
        let prefix = format!("{date}_{system}_{task}_");
        let mut taken = std::collections::HashSet::new();
        for state in State::ALL {
            for item in self.items_in(state)? {
                if let Some(seq) = item.name.strip_prefix(&prefix) {
                    taken.insert(seq.to_string());
                }
            }
        }

        for n in 1..=99_u32 {
            let seq = format!("{n:02}");
            if taken.contains(&seq) {
                continue;
            }
            let name = format!("{prefix}{seq}");
            let dir = self.state_dir(State::Inbox).join(&name);
            match crate::platform::create_dir_mode(&dir, VAULT_MODE, false) {
                Ok(()) => {
                    crate::platform::create_dir_mode(&dir.join("payload"), VAULT_MODE, false)
                        .ctx(format!("creating {}/payload", dir.display()))?;
                    return Ok(Item {
                        name,
                        state: State::Inbox,
                        dir,
                    });
                }
                // Lost the race for this sequence: take the next one.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Error::io(format!("creating {}", dir.display()), e)),
            }
        }
        Err(Error::env(format!(
            "all 99 sequence numbers for {prefix}NN are taken — give this quarantine a distinct --task slug"
        )))
    }

    /// Move an item directory into another state. This is the state change.
    ///
    /// Two lanes acting on the same item is an operator error rather than a
    /// data hazard — `rename(2)` makes it safe, and the loser simply finds
    /// nothing to move. What it used to produce, though, was a bare
    /// "No such file or directory", which reads like a bug in the tool. The
    /// failure is unchanged; only the explanation is.
    pub fn move_to(&self, item: &Item, state: State) -> Result<Item> {
        let dest = self.state_dir(state).join(&item.name);
        if dest.exists() {
            return Err(Error::env(self.explain_occupied(item, state, &dest)));
        }
        // Q4: fd-relative (Unix) between the two held state directories,
        // so a swapped state-dir component cannot redirect the move; and
        // NO-REPLACE, so the dest-exists check above is only a fast path:
        // two lanes racing the same item cannot both move it into an
        // occupied destination (measured on Windows, where a plain
        // MoveFileEx let both lanes report success).
        let outcome = (|| {
            let (src_parent, src_name) = crate::fsident::open_parent(&item.dir)?;
            let (dst_parent, dst_name) = crate::fsident::open_parent(&dest)?;
            crate::fsident::rename_noreplace_at(&src_parent, &src_name, &dst_parent, &dst_name)
        })();
        match outcome {
            Ok((crate::platform::RenameOutcome::Renamed, _)) => Ok(Item {
                name: item.name.clone(),
                state,
                dir: dest,
            }),
            Ok((crate::platform::RenameOutcome::Occupied, _)) => {
                Err(Error::env(self.explain_occupied(item, state, &dest)))
            }
            Ok((crate::platform::RenameOutcome::CrossDevice, _)) => Err(Error::env(format!(
                "{} and {} are on different filesystems — state directories share one by construction, so one of them was replaced",
                item.dir.display(),
                dest.display()
            ))),
            Err(e) => {
                // Any failure once the source has vanished — or the
                // destination has become a real item — is a won race,
                // whatever the OS called it (Windows answers a losing
                // concurrent MoveFileEx with ERROR_ACCESS_DENIED as
                // readily as with NOT_FOUND; measured flaky on
                // windows-latest). Because a cross-directory Windows
                // rename unlinks before it links, a loser can also fail
                // while the winner is still mid-rename with both sides
                // momentarily intact — so give the winner a brief settle
                // window before reporting the raw error. Only a failure
                // that stays unexplained through the window is ours.
                if settle(|| !item.dir.exists() || dest.join("MANIFEST.md").exists()) {
                    Err(Error::env(self.explain_vanished(item, state)))
                } else {
                    Err(Error::io(
                        format!("moving {} to {}", item.dir.display(), dest.display()),
                        e,
                    ))
                }
            }
        }
    }

    /// Why the destination of a state change is occupied, read-only.
    ///
    /// Three readings. Both sides real items (both carry a manifest): two
    /// different items share a name — refuse to merge. The source gone:
    /// another lane got there first — explain the race. A destination with
    /// no manifest while the source is still here: during a racing lane's
    /// rename that is its claim placeholder (macOS and Windows build one),
    /// so the race is given the settle window to resolve; F4: if the source
    /// is STILL here afterwards, the directory is not a race at all, and
    /// the move is refused naming it. v0.5.0 reported that case as "already
    /// moved", telling the operator a move had happened that had not.
    fn explain_occupied(&self, item: &Item, intended: State, dest: &Path) -> String {
        let merge = || {
            format!(
                "{} already exists — refusing to merge two items",
                dest.display()
            )
        };
        if item.dir.exists() && dest.join("MANIFEST.md").exists() {
            return merge();
        }
        settle(|| !item.dir.exists() || dest.join("MANIFEST.md").exists());
        if !item.dir.exists() {
            return self.explain_vanished(item, intended);
        }
        if dest.join("MANIFEST.md").exists() {
            return merge();
        }
        format!(
            "{} is occupied by a directory with no MANIFEST.md, and {} is still in {}/ — \
             refusing to move it there. Nothing was changed. Inspect {} by hand: qshelf did \
             not make it and will not move anything onto it",
            dest.display(),
            item.name,
            item.state.dir_name(),
            dest.display()
        )
    }

    /// If `e` was caused by the item's directory disappearing mid-operation,
    /// replace it with an explanation. Otherwise pass it through untouched.
    ///
    /// The window is wider than the `rename` itself: a losing lane can also die
    /// while writing the outcome into a manifest whose directory has just been
    /// moved away, and `No such file or directory` reads like a bug in the tool
    /// wherever it surfaces.
    pub fn explain_if_vanished(&self, item: &Item, intended: State, e: Error) -> Error {
        if item.dir.exists() {
            return e;
        }
        Error::env(self.explain_vanished(item, intended))
    }

    /// Work out what most likely happened to an item that was there a moment
    /// ago, and say so. Read-only: it looks, it does not touch.
    fn explain_vanished(&self, item: &Item, intended: State) -> String {
        let found = State::ALL
            .iter()
            .find(|s| **s != item.state && self.state_dir(**s).join(&item.name).is_dir());

        match found {
            Some(now) if *now == intended => format!(
                "{} is already in {}/ — another actor moved it there while this command was running. \
                 Inspect the manifest to verify the outcome before retrying.",
                item.name,
                now.dir_name()
            ),
            Some(now) => format!(
                "{} is no longer in {}/ — another actor moved it to {}/ while this command was \
                 running. Nothing was changed here. Re-read it with `qshelf list --{}` and decide again.",
                item.name,
                item.state.dir_name(),
                now.dir_name(),
                now.dir_name()
            ),
            None => format!(
                "{} vanished from {}/ while this command was running, and is not in any other state. \
                 Another actor almost certainly moved or removed it — nothing was changed here. \
                 The manifests on disk are the record; check {} before assuming anything.",
                item.name,
                item.state.dir_name(),
                self.root.display()
            ),
        }
    }

    /// Operator-supplied additional refusal prefixes.
    pub fn extra_deny_prefixes() -> Vec<PathBuf> {
        std::env::var_os(DENY_ENV)
            .map(|raw| {
                raw.to_string_lossy()
                    .split(crate::platform::deny_separator())
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// A human word for what a directory entry is, for refusal messages.
fn kind_name(meta: &std::fs::Metadata) -> &'static str {
    if meta.is_dir() {
        "directory"
    } else if meta.file_type().is_symlink() {
        "symlink"
    } else if meta.is_file() {
        "regular file"
    } else {
        "special file"
    }
}

/// Is `path` (or any ancestor) a git working tree? Used only for warnings and
/// for naming an item after its repository — never as authorization.
pub fn in_git_repo(path: &Path) -> bool {
    let mut current = Some(path);
    while let Some(dir) = current {
        if dir.join(".git").exists() {
            return true;
        }
        current = dir.parent();
    }
    false
}

/// The nearest ancestor containing `.git`, i.e. the repository root.
pub fn repo_root(path: &Path) -> Option<PathBuf> {
    let mut current = Some(path);
    while let Some(dir) = current {
        if dir.join(".git").exists() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

/// Reduce arbitrary text to a path-safe slug: lowercase, `[a-z0-9-]`, no
/// runs of separators, bounded length. Item directory names are parsed by
/// splitting on `_`, so slugs must never contain one.
pub fn slugify(input: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true; // suppresses a leading dash
    for ch in input.chars() {
        let mapped = if ch.is_ascii_alphanumeric() {
            ch.to_ascii_lowercase()
        } else {
            '-'
        };
        if mapped == '-' {
            if last_dash {
                continue;
            }
            last_dash = true;
        } else {
            last_dash = false;
        }
        out.push(mapped);
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    }
}

const DEFAULT_INDEX: &str = "\
# Quarantine ledger
*One line per item, append-only; update STATUS on review.*
*Format: `YYYY-MM-DD · <item-dir> · <original path> · <by> · STATUS(inbox|held|restored|deleted)`*

";

const DEFAULT_README: &str = "\
# ~/.quarantine — the fleet's set-aside vault

Procedure and laws: `qshelf laws`, `qshelf --llm-guide`, and
`QUARANTINE.md` in the qshelf repository.
Everything here is 0700, outside every repo, and survives reboots.

## Hierarchy = lifecycle

    inbox/    active quarantine — awaiting review at task close-out
    held/     reviewed and DELIBERATELY kept quarantined (still recoverable)
    closed/   finished — manifests only, payload gone (restored, or deleted
              with Michel's approval; the outcome is in the manifest)
    db/       database dumps/copies (big-file zone, same lifecycle states
              recorded in its manifests; live DBs are never MOVED here)

State changes are directory moves. Nothing auto-expires. An item nobody can
explain gets RESTORED, not deleted.

## Item naming

    YYYY-MM-DD_<system-or-repo>_<task-slug>_<seq>/
    ├── MANIFEST.md          # provenance, hash, reason, restore command, outcome
    └── payload/             # the moved goods

## The ledger

`INDEX.md` — append one line per item at quarantine time, update its status
word on review. The manifests are the truth; the index is the map.

*This file was created by `qshelf` because the vault had none. Edit freely —
qshelf never rewrites it.*
";

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_vault(name: &str) -> (Vault, PathBuf) {
        let root = std::env::current_dir()
            .unwrap()
            .join("target/vault-unit-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for state in State::ALL {
            fs::create_dir_all(root.join(state.dir_name())).unwrap();
        }
        (Vault::at_root(root.clone()), root)
    }

    #[test]
    fn preflight_reports_a_move_after_lookup() {
        let (vault, root) = scratch_vault("preflight-move");
        fs::create_dir(root.join("inbox/item")).unwrap();
        let item = vault.find_item("item").unwrap();
        fs::rename(&item.dir, root.join("closed/item")).unwrap();
        let error = vault
            .check_destination(&item, State::Closed)
            .unwrap_err()
            .to_string();
        assert!(error.contains("another actor"), "{error}");
        assert!(error.contains("verify the outcome"), "{error}");
        assert!(!error.contains("already happened"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lookup_reports_a_concurrent_move_instead_of_a_duplicate() {
        let (vault, root) = scratch_vault("lookup-move");
        fs::create_dir(root.join("inbox/item")).unwrap();
        let error = vault
            .find_item_observed("item", || {
                fs::rename(root.join("inbox/item"), root.join("held/item")).unwrap();
            })
            .unwrap_err()
            .to_string();
        assert!(error.contains("another actor"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }

    /// F4: a manifest-less directory at the destination while the item is
    /// still in place is NOT a won race. After the settle window it is
    /// refused by name, and nothing moves.
    #[test]
    fn an_occupant_without_a_manifest_is_refused_after_the_settle_window() {
        let (vault, root) = scratch_vault("f4-occupant");
        let item = Item {
            name: "2026-12-10_x_t_01".into(),
            state: State::Inbox,
            dir: root.join("inbox/2026-12-10_x_t_01"),
        };
        fs::create_dir_all(item.dir.join("payload")).unwrap();
        fs::write(item.manifest_path(), "- original path: /x\n").unwrap();
        fs::create_dir_all(root.join("held/2026-12-10_x_t_01")).unwrap();
        let started = std::time::Instant::now();
        let err = vault.move_to(&item, State::Held).unwrap_err().to_string();
        let waited = started.elapsed();
        assert!(err.contains("no MANIFEST.md"), "{err}");
        assert!(!err.contains("already in"), "{err}");
        assert!(item.dir.exists(), "nothing moved");
        assert!(
            waited >= SETTLE_INTERVAL * SETTLE_POLLS,
            "the settle window ran in full ({waited:?})"
        );
    }

    /// The other half of the window: a racing lane that finishes inside it
    /// is reported as the race it was.
    #[test]
    fn a_race_that_resolves_inside_the_settle_window_is_explained() {
        let (vault, root) = scratch_vault("f4-race");
        let item = Item {
            name: "2026-12-10_x_t_02".into(),
            state: State::Inbox,
            dir: root.join("inbox/2026-12-10_x_t_02"),
        };
        fs::create_dir_all(&item.dir).unwrap();
        let placeholder = root.join("held/2026-12-10_x_t_02");
        fs::create_dir_all(&placeholder).unwrap();
        // The "winner" completes its move 50 ms in: well inside 200 ms.
        let (src, dst) = (item.dir.clone(), placeholder.clone());
        let winner = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            fs::remove_dir(&dst).unwrap();
            fs::rename(&src, &dst).unwrap();
            fs::write(dst.join("MANIFEST.md"), "- original path: /x\n").unwrap();
        });
        let err = vault.move_to(&item, State::Held).unwrap_err().to_string();
        winner.join().unwrap();
        assert!(err.contains("already in held/"), "{err}");
    }

    /// F5: a second first-run never truncates an INDEX.md the first wrote.
    #[test]
    fn creating_the_index_never_overwrites_one_that_appeared() {
        let (vault, root) = scratch_vault("f5-index");
        let index = root.join("INDEX.md");
        fs::write(&index, "| row the other lane wrote |\n").unwrap();
        vault.create_if_absent(&index, DEFAULT_INDEX).unwrap();
        assert_eq!(
            fs::read_to_string(&index).unwrap(),
            "| row the other lane wrote |\n"
        );
    }

    #[test]
    fn slugs_are_path_safe_and_bounded() {
        assert_eq!(slugify("Gate 10 review", "adhoc"), "gate-10-review");
        assert_eq!(slugify("visual-forge-mcp", "adhoc"), "visual-forge-mcp");
        assert_eq!(slugify("../../etc/passwd", "adhoc"), "etc-passwd");
        assert_eq!(slugify("a__b", "adhoc"), "a-b", "underscores split names");
        assert_eq!(slugify("", "adhoc"), "adhoc");
        assert_eq!(slugify("///", "adhoc"), "adhoc");
        assert!(slugify(&"x".repeat(200), "adhoc").len() <= 40);
        let slug = slugify("Ünïcödé stuff", "adhoc");
        assert!(
            slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "{slug}"
        );
    }

    #[test]
    fn states_map_to_their_directories() {
        assert_eq!(State::Inbox.dir_name(), "inbox");
        assert_eq!(State::Held.dir_name(), "held");
        assert_eq!(State::Closed.dir_name(), "closed");
        assert_eq!(State::Db.dir_name(), "db");
    }
}
