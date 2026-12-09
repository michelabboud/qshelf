//! Test harness.
//!
//! Two hard rules, because this is a test suite for a tool that moves files:
//!
//! 1. **Nothing outside the harness's own directory is ever touched.** Every
//!    test gets a uniquely named base directory, `QSHELF_ROOT` points inside
//!    it, and the real `~/.quarantine` is never in scope.
//! 2. **Source files never live in `/tmp`.** `qshelf put` refuses `/tmp` by
//!    law, so a harness that used the conventional temp directory could not
//!    test the happy path at all. Bases go under `/dev/shm` (RAM-backed, a
//!    different filesystem from the repo — which is what makes a *real* EXDEV
//!    test possible), then the OS temp directory where that escapes both the
//!    `/tmp` law and the repo (`ram_base` below; macOS has no `/dev/shm`), and
//!    only last to `target/` — a fallback inside the repo trips
//!    `vault-root-in-repo` on every run, as report 0006 measured.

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
        let base = base_dir(name, ram_base());
        Self::build(base.clone(), base.join("vault"), base.join("work"))
    }

    /// Vault and workspace on *different* filesystems, so `rename(2)` really
    /// returns `EXDEV` and the copy-verify fallback is exercised for real.
    ///
    /// Returns `None` when the machine has only one filesystem available to
    /// the harness — the caller must then say so out loud rather than pass.
    pub fn cross_device(name: &str) -> Option<Self> {
        let ram = ram_base()?;
        let disk = repo_target();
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
        let base = base_dir(name, Some(ram));
        let work = base_dir(name, Some(disk)).join("work");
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

fn ram_base() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // %TEMP% is forbidden vault territory by the temp law, and target/
        // inside the checkout is the repo. A sibling of the checkout is
        // neither, and is writable in a checkout-shaped CI workspace.
        if let Some(parent) = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent() {
            return Some(parent.join(".qshelf-it-bases"));
        }
    }
    let shm = Path::new("/dev/shm");
    if shm.is_dir() {
        return Some(shm.to_path_buf());
    }
    // No /dev/shm (macOS). The old fallback was `target/` inside the checkout,
    // which puts the vault inside a repository — and `vault-root-in-repo`
    // then correctly refuses every integration test there. That is report
    // 0006's macOS concurrency failure: both lanes in the CI log refused with
    // that law, naming the harness path under target/it. Lead 1, confirmed.
    //
    // The OS temp directory is the honest fallback where it escapes both
    // laws: macOS `$TMPDIR` is `/var/folders/.../T`, neither `/tmp` nor
    // inside the repo. Linux temp is `/tmp` itself, so it is rejected here
    // and the caller keeps the old last-resort behaviour.
    let temp = std::env::temp_dir();
    let canonical = std::fs::canonicalize(&temp).unwrap_or(temp.clone());
    let tmp = std::fs::canonicalize("/tmp").unwrap_or_else(|_| PathBuf::from("/tmp"));
    if canonical.starts_with(&tmp) || canonical.starts_with("/tmp") {
        return None;
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if canonical.starts_with(&manifest) {
        return None;
    }
    Some(temp)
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
