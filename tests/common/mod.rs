//! Test harness.
//!
//! Two hard rules, because this is a test suite for a tool that moves files:
//!
//! 1. **Nothing outside the harness's own directory is ever touched.** Every
//!    test gets a uniquely named base directory, `QSHELF_ROOT` points inside
//!    it, and the real `~/.quarantine` is never in scope.
//! 2. **Source files never live in `/tmp`, and vaults never live in RAM.**
//!    `qshelf put` refuses `/tmp` by law, and since the 2026-12-10 review
//!    the vault law refuses to create a vault on a RAM-backed filesystem
//!    (and warns about an existing one). So vault bases go beside the
//!    checkout (`disk_base` below: neither repo nor temp, writable in a
//!    checkout-shaped CI workspace — a base inside the repo trips
//!    `vault-root-in-repo`, as report 0006 measured), and `/dev/shm` serves
//!    only as the *other* filesystem of a cross-device test, holding the
//!    source workspace — which is what makes a *real* EXDEV test possible.

#![allow(dead_code)] // each test binary uses a different subset of the harness

use std::path::{Path, PathBuf};
use std::process::Command;

/// Marker that must appear in any path this harness deletes.
const MARKER: &str = "qshelf-it-";

pub struct TestVault {
    /// Everything the harness owns lives under here.
    base: PathBuf,
    /// `QSHELF_ROOT` for the child process.
    pub root: PathBuf,
    /// Where test source files live — outside the vault, outside `/tmp`.
    pub work: PathBuf,
}

impl TestVault {
    /// Vault and workspace on the same filesystem: moves are `rename(2)`.
    pub fn new(name: &str) -> Self {
        let base = base_dir(name, Some(disk_base()));
        Self::build(base.clone(), base.join("vault"), base.join("work"))
    }

    /// Vault and workspace on *different* filesystems, so `rename(2)` really
    /// returns `EXDEV` and the copy-verify fallback is exercised for real.
    ///
    /// Returns `None` when the machine has only one filesystem available to
    /// the harness — the caller must then say so out loud rather than pass.
    pub fn cross_device(name: &str) -> Option<Self> {
        let ram = ram_dir()?;
        let disk = disk_base();
        std::fs::create_dir_all(&ram).ok()?;
        std::fs::create_dir_all(&disk).ok()?;
        // First identity word: device on Unix, volume serial on Windows —
        // equality is all the cross-device check needs.
        let (ram_dev, disk_dev) = (
            qshelf::platform::identity_of_path(&ram).ok()?.words()[0],
            qshelf::platform::identity_of_path(&disk).ok()?.words()[0],
        );
        if ram_dev == disk_dev {
            return None;
        }
        // The vault on disk (never in RAM, by law); the source workspace on
        // the RAM filesystem, so every put and restore crosses devices.
        let base = base_dir(name, Some(disk));
        let work = base_dir(name, Some(ram)).join("work");
        Some(Self::build(base.clone(), base.join("vault"), work))
    }

    fn build(base: PathBuf, root: PathBuf, work: PathBuf) -> Self {
        std::fs::create_dir_all(&work).expect("creating the harness workspace");
        // Owner-only from the start: a root created at the inherited
        // default would make qshelf tighten it and warn, on every test.
        qshelf::platform::create_dir_mode(&root, 0o700, true)
            .expect("creating the harness vault root");
        // A real vault carries the sentinel that says it is one. Tests that
        // are specifically ABOUT adoption create their own roots without it.
        std::fs::write(root.join(".qshelf-vault"), "layout-version: 1\n")
            .expect("marking the harness vault root as a vault");
        TestVault { base, root, work }
    }

    /// A `qshelf` invocation pointed at this vault, with colour off so output
    /// assertions see exactly what a pipe or CI would see.
    pub fn qshelf(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_qshelf"));
        cmd.env("QSHELF_ROOT", &self.root)
            .env("NO_COLOR", "1")
            .env("QSHELF_IDENTITY", "test-lane")
            .env_remove("QSHELF_FORCE_EXDEV")
            .env_remove("QSHELF_DENY_PREFIXES")
            .env_remove("QSHELF_TEST_FILESYSTEM")
            .current_dir(&self.work);
        cmd
    }

    /// Run `qshelf` with the given arguments.
    pub fn run<I, S>(&self, args: I) -> Out
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let output = self
            .qshelf()
            .args(args)
            .output()
            .expect("running the qshelf binary");
        Out {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// Run `qshelf` with extra environment variables set for this one run.
    pub fn run_env<I, S>(&self, envs: &[(&str, &str)], args: I) -> Out
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let mut cmd = self.qshelf();
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let output = cmd.args(args).output().expect("running the qshelf binary");
        Out {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// Run `qshelf` with `input` piped to its stdin. `review` is the verb
    /// whose interface stdin is; the same path serves a terminal and a
    /// script, so tests drive it exactly as a lane would.
    pub fn run_with_input<I, S>(&self, args: I, input: &str) -> Out
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        use std::io::Write;
        let mut child = self
            .qshelf()
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("running the qshelf binary");
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
        let output = child.wait_with_output().expect("waiting for qshelf");
        Out {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// Create a file in the workspace and return its absolute path.
    pub fn write(&self, rel: &str, contents: &str) -> PathBuf {
        let path = self.work.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("creating a workspace subdirectory");
        }
        std::fs::write(&path, contents).expect("writing a workspace file");
        path
    }

    pub fn state_dir(&self, state: &str) -> PathBuf {
        self.root.join(state)
    }

    /// Item directory names in a state, sorted.
    pub fn items(&self, state: &str) -> Vec<String> {
        let dir = self.state_dir(state);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// The one item in a state; panics if there is not exactly one.
    pub fn only_item(&self, state: &str) -> String {
        let items = self.items(state);
        assert_eq!(
            items.len(),
            1,
            "expected exactly one item in {state}: {items:?}"
        );
        items.into_iter().next().unwrap()
    }

    pub fn item_dir(&self, state: &str, item: &str) -> PathBuf {
        self.state_dir(state).join(item)
    }

    pub fn manifest(&self, state: &str, item: &str) -> String {
        std::fs::read_to_string(self.item_dir(state, item).join("MANIFEST.md"))
            .expect("reading a manifest")
    }

    pub fn index(&self) -> String {
        std::fs::read_to_string(self.root.join("INDEX.md")).unwrap_or_default()
    }

    /// Ledger rows only — the header prose is not a row.
    pub fn index_rows(&self) -> Vec<String> {
        self.index()
            .lines()
            .filter(|l| l.starts_with("2") && l.contains(" · "))
            .map(|l| l.to_string())
            .collect()
    }

    pub fn payload_path(&self, state: &str, item: &str, name: &str) -> PathBuf {
        self.item_dir(state, item).join("payload").join(name)
    }
}

impl Drop for TestVault {
    fn drop(&mut self) {
        // Only ever remove a directory this harness named. Belt and braces for
        // a suite that exists to prove deletions are careful.
        // In cross-device mode the workspace lives under its own base on the
        // other filesystem, so that base is cleaned up too.
        let work_base = self.work.parent().map(Path::to_path_buf);
        for dir in [Some(self.base.clone()), work_base].into_iter().flatten() {
            let named = dir
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(MARKER));
            if named {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
}

pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    #[track_caller]
    pub fn assert_ok(&self) -> &Self {
        assert_eq!(
            self.code, 0,
            "expected success, got {}\nstdout:\n{}\nstderr:\n{}",
            self.code, self.stdout, self.stderr
        );
        self
    }

    /// Assert the command refused (exit 2) citing a specific law id.
    #[track_caller]
    pub fn assert_refused(&self, law_id: &str) -> &Self {
        assert_eq!(
            self.code, 2,
            "expected a refusal (exit 2), got {}\nstdout:\n{}\nstderr:\n{}",
            self.code, self.stdout, self.stderr
        );
        assert!(
            self.stderr.contains(&format!("law: {law_id}")),
            "expected the refusal to cite `{law_id}`, got:\n{}",
            self.stderr
        );
        // The refusal itself is exactly one line. Vault warnings may precede
        // it, which is why this counts refusals rather than stderr lines.
        assert_eq!(
            self.stderr
                .lines()
                .filter(|l| l.starts_with("refused:"))
                .count(),
            1,
            "a refusal is one line, and there is exactly one:\n{}",
            self.stderr
        );
        self
    }

    /// Assert an integrity failure (exit 3) citing a law.
    #[track_caller]
    pub fn assert_integrity(&self, law_id: &str) -> &Self {
        assert_eq!(
            self.code, 3,
            "expected an integrity failure (exit 3), got {}\nstdout:\n{}\nstderr:\n{}",
            self.code, self.stdout, self.stderr
        );
        assert!(
            self.stderr.contains(law_id),
            "expected `{law_id}` in:\n{}",
            self.stderr
        );
        self
    }

    /// The tool must never print file contents (Rule 29, secret hygiene).
    #[track_caller]
    pub fn assert_never_leaks(&self, secret: &str) -> &Self {
        assert!(
            !self.stdout.contains(secret) && !self.stderr.contains(secret),
            "the tool printed payload contents:\nstdout:\n{}\nstderr:\n{}",
            self.stdout,
            self.stderr
        );
        self
    }

    #[track_caller]
    pub fn last_stdout_line(&self) -> &str {
        self.stdout
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("")
    }
}

/// The RAM-backed filesystem used as the far side of a cross-device test.
/// `None` where there is none (macOS, Windows): those tests then say so.
fn ram_dir() -> Option<PathBuf> {
    let shm = Path::new("/dev/shm");
    shm.is_dir().then(|| shm.to_path_buf())
}

/// Where vault bases live: the user's cache directory (`$XDG_CACHE_HOME`
/// or `~/.cache`; `%LOCALAPPDATA%` on Windows), under `qshelf-it-bases`.
/// Neither repo nor temp nor RAM, so every vault law is satisfied by the
/// location itself. Not a sibling of the checkout: a stray `.git` in any
/// ancestor of the checkout (measured on a developer box, 2026-12-10) makes
/// that look like a repository and trips `vault-root-in-repo`.
/// `QSHELF_IT_BASE` overrides it; the checkout's sibling is the last resort.
fn disk_base() -> PathBuf {
    let env_dir = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = env_dir("QSHELF_IT_BASE") {
        return dir;
    }
    let cache = if cfg!(windows) {
        env_dir("LOCALAPPDATA")
    } else {
        env_dir("XDG_CACHE_HOME").or_else(|| env_dir("HOME").map(|h| h.join(".cache")))
    };
    if let Some(cache) = cache {
        return cache.join("qshelf-it-bases");
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .map(|parent| parent.join(".qshelf-it-bases"))
        .unwrap_or_else(|| manifest.join("target/it"))
}

fn repo_target() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/it")
}

/// A base directory unique to this test name, this process, and this run.
fn base_dir(name: &str, preferred: Option<PathBuf>) -> PathBuf {
    let parent = preferred.unwrap_or_else(repo_target);
    let unique = format!("{MARKER}{name}-{}", std::process::id());
    let path = parent.join(unique);
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("creating a harness base directory");
    path
}

/// Create a symlink the way this OS spells it (file vs directory links on
/// Windows). Panics on failure: on the Unixes this always works, and on
/// Windows CI it works on current runner images.
pub fn make_symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) {
    qshelf::platform::create_symlink(target.as_ref(), link.as_ref())
        .expect("creating a test symlink");
}

/// The system temp root as the not-in-tmp law sees it (canonical).
pub fn temp_root() -> PathBuf {
    for root in qshelf::platform::temp_roots() {
        if let Ok(c) = qshelf::platform::canonicalize(&root) {
            return c;
        }
        if root.exists() {
            return root;
        }
    }
    qshelf::platform::temp_roots()[0].clone()
}
