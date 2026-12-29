//! Content hashing and payload enumeration.
//!
//! Two jobs: hash one file, and describe a whole payload (a file or a tree) as
//! a deterministic list of entries. The entry list is what a manifest records
//! and what `restore` re-derives and compares — it is the evidence that the
//! bytes now in the vault are the bytes that were taken.
//!
//! Symlinks are described, never followed: a link's "content" is its target
//! string. Following them would let a payload's hash depend on files outside
//! the payload, which would make verification meaningless.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{Error, IoContext, Result};

/// Read buffer for streaming hashes. Large enough that syscall overhead is
/// irrelevant, small enough that a multi-gigabyte payload never inflates RSS.
const CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    /// Sockets, FIFOs, device nodes — recorded so their presence is not lost,
    /// but they have no content to hash.
    Other,
}

impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EntryKind::File => "file",
            EntryKind::Dir => "dir",
            EntryKind::Symlink => "symlink",
            EntryKind::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "file" => Some(EntryKind::File),
            "dir" => Some(EntryKind::Dir),
            "symlink" => Some(EntryKind::Symlink),
            "other" => Some(EntryKind::Other),
            _ => None,
        }
    }
}

/// One line of a payload description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadEntry {
    /// Path relative to the payload directory, `/`-separated. For a single
    /// quarantined file this is just its file name.
    pub rel: String,
    pub kind: EntryKind,
    /// Byte size for files; target length for symlinks; 0 for directories.
    pub size: u64,
    /// `Some` for files (content hash) and symlinks (hash of the target
    /// string); `None` for directories and special files.
    pub sha256: Option<String>,
    /// Portable mode bits recorded at quarantine time (`0`o600` style on
    /// Unix; the readonly fabrication on Windows), verified on the way
    /// back out. `None` only for manifests written before modes were
    /// recorded — verification then skips the mode check, as it always
    /// skipped it.
    pub mode: Option<u32>,
}

/// Stream a file through SHA-256.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).ctx(format!("opening {} to hash it", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; CHUNK];
    loop {
        let read = file
            .read(&mut buf)
            .ctx(format!("reading {} to hash it", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex(&hasher.finalize())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        // Writing into a String is infallible; the Result exists only because
        // `Write` is generic over failing sinks.
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Describe `root` as a sorted entry list.
///
/// `root` may be a file (one entry, named by its file name) or a directory
/// (one entry for the directory plus one per descendant). Sorting by `rel`
/// makes the result independent of readdir order, so two runs over the same
/// bytes always produce byte-identical manifests.
pub fn describe(root: &Path) -> Result<Vec<PayloadEntry>> {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| Error::env(format!("{} has no file name", root.display())))?;

    let meta = fs::symlink_metadata(root).ctx(format!("stat {}", root.display()))?;
    let mut out = Vec::new();

    if meta.is_dir() {
        out.push(PayloadEntry {
            rel: name.clone(),
            kind: EntryKind::Dir,
            size: 0,
            sha256: None,
            mode: Some(crate::platform::portable_mode_of(&meta).bits),
        });
        walk(root, &name, &mut out)?;
    } else {
        out.push(entry_for(root, name)?);
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

/// Describe the *contents* of a payload directory (entries relative to it).
/// This is the form `restore` re-derives to verify against a manifest.
pub fn describe_payload_dir(payload: &Path) -> Result<Vec<PayloadEntry>> {
    let mut out = Vec::new();
    for child in read_dir_sorted(payload)? {
        let name = child
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let meta = fs::symlink_metadata(&child).ctx(format!("stat {}", child.display()))?;
        if meta.is_dir() {
            out.push(PayloadEntry {
                rel: name.clone(),
                kind: EntryKind::Dir,
                size: 0,
                sha256: None,
                mode: Some(crate::platform::portable_mode_of(&meta).bits),
            });
            walk(&child, &name, &mut out)?;
        } else {
            out.push(entry_for(&child, name)?);
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

/// Depth-first walk with an explicit stack — no recursion, so a pathological
/// tree depth cannot blow the stack of a tool whose whole job is not to fail
/// halfway through.
fn walk(dir: &Path, prefix: &str, out: &mut Vec<PayloadEntry>) -> Result<()> {
    let mut stack = vec![(dir.to_path_buf(), prefix.to_string())];
    while let Some((current, current_rel)) = stack.pop() {
        for child in read_dir_sorted(&current)? {
            let name = child
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let rel = format!("{current_rel}/{name}");
            let meta = fs::symlink_metadata(&child).ctx(format!("stat {}", child.display()))?;
            if meta.is_dir() {
                out.push(PayloadEntry {
                    rel: rel.clone(),
                    kind: EntryKind::Dir,
                    size: 0,
                    sha256: None,
                    mode: Some(crate::platform::portable_mode_of(&meta).bits),
                });
                stack.push((child, rel));
            } else {
                out.push(entry_for(&child, rel)?);
            }
        }
    }
    Ok(())
}

fn entry_for(path: &Path, rel: String) -> Result<PayloadEntry> {
    let meta = fs::symlink_metadata(path).ctx(format!("stat {}", path.display()))?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let target = fs::read_link(path).ctx(format!("reading symlink {}", path.display()))?;
        let bytes = target.as_os_str().as_encoded_bytes().to_vec();
        return Ok(PayloadEntry {
            rel,
            kind: EntryKind::Symlink,
            size: bytes.len() as u64,
            sha256: Some(sha256_bytes(&bytes)),
            mode: Some(crate::platform::portable_mode_of(&meta).bits),
        });
    }
    if file_type.is_file() {
        return Ok(PayloadEntry {
            rel,
            kind: EntryKind::File,
            size: meta.len(),
            sha256: Some(sha256_file(path)?),
            mode: Some(crate::platform::portable_mode_of(&meta).bits),
        });
    }
    Ok(PayloadEntry {
        rel,
        kind: EntryKind::Other,
        size: 0,
        sha256: None,
        mode: Some(crate::platform::portable_mode_of(&meta).bits),
    })
}

fn read_dir_sorted(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).ctx(format!("reading directory {}", dir.display()))? {
        let entry = entry.ctx(format!("reading an entry of {}", dir.display()))?;
        paths.push(entry.path());
    }
    paths.sort();
    Ok(paths)
}

/// The first path under `root` whose file name is not valid UTF-8, if any.
///
/// Used by `validate_put` to refuse a tree it could only record lossily. A
/// separate walk rather than a flag on `describe`, because `describe` is also
/// used on payloads already in the vault — where refusing would strand goods
/// that are already ours.
pub fn first_non_utf8_name(root: &Path) -> Result<Option<PathBuf>> {
    let meta = fs::symlink_metadata(root).ctx(format!("stat {}", root.display()))?;
    if !meta.is_dir() {
        return Ok(None);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for child in read_dir_sorted(&dir)? {
            if child.file_name().is_some_and(|n| n.to_str().is_none()) {
                return Ok(Some(child));
            }
            if fs::symlink_metadata(&child).is_ok_and(|m| m.is_dir()) {
                stack.push(child);
            }
        }
    }
    Ok(None)
}

/// The first path under `root` whose file name is illegal on this OS
/// (NTFS reserved names and friends; always `None` on Unix).
pub fn first_illegal_name(root: &Path) -> Result<Option<PathBuf>> {
    let meta = fs::symlink_metadata(root).ctx(format!("stat {}", root.display()))?;
    if !meta.is_dir() {
        return Ok(None);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for child in read_dir_sorted(&dir)? {
            if child
                .file_name()
                .is_some_and(|n| crate::platform::illegal_name_reason(n).is_some())
            {
                return Ok(Some(child));
            }
            if fs::symlink_metadata(&child).is_ok_and(|m| m.is_dir()) {
                stack.push(child);
            }
        }
    }
    Ok(None)
}

/// Total byte size of an entry list (directories contribute nothing).
pub fn total_size(entries: &[PayloadEntry]) -> u64 {
    entries
        .iter()
        .filter(|e| e.kind == EntryKind::File)
        .map(|e| e.size)
        .sum()
}

/// Byte size of a path, for `status` and `list` accounting. Errors are
/// swallowed *per entry* on purpose: a size column must never be the reason
/// an operator cannot see their vault.
///
/// Iterative, like [`walk`]: this runs over every payload in the vault on
/// `status`/`list`, so a pathological depth must not be able to blow the
/// stack of a read-only listing (L6 — it used to recurse here).
pub fn disk_size(path: &Path) -> u64 {
    let mut total: u64 = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&current) else {
            continue;
        };
        if meta.is_dir() {
            if let Ok(children) = fs::read_dir(&current) {
                for child in children.flatten() {
                    stack.push(child.path());
                }
            }
        } else if !meta.file_type().is_symlink() {
            total += meta.len();
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target")
            .join("hash-tests")
            .join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn hashes_match_the_published_test_vectors() {
        let dir = scratch("vectors");
        let empty = dir.join("empty");
        File::create(&empty).unwrap();
        assert_eq!(
            sha256_file(&empty).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let abc = dir.join("abc");
        fs::write(&abc, b"abc").unwrap();
        assert_eq!(
            sha256_file(&abc).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn large_files_hash_across_chunk_boundaries() {
        let dir = scratch("chunks");
        let path = dir.join("big");
        let mut file = File::create(&path).unwrap();
        // Deliberately not a multiple of CHUNK, so the final short read counts.
        let block = vec![b'q'; 1000];
        for _ in 0..300 {
            file.write_all(&block).unwrap();
        }
        file.sync_all().unwrap();
        let streamed = sha256_file(&path).unwrap();
        let at_once = sha256_bytes(&fs::read(&path).unwrap());
        assert_eq!(streamed, at_once, "chunked read must equal one-shot hash");
    }

    #[test]
    fn describe_is_deterministic_and_records_symlinks_without_following_them() {
        let dir = scratch("tree");
        let tree = dir.join("payload-tree");
        fs::create_dir_all(tree.join("sub")).unwrap();
        fs::write(tree.join("a.txt"), b"aaa").unwrap();
        fs::write(tree.join("sub/b.txt"), b"bbb").unwrap();
        fs::write(dir.join("outside.txt"), b"secret outside the payload").unwrap();
        crate::platform::create_symlink(&dir.join("outside.txt"), &tree.join("link")).unwrap();

        let first = describe(&tree).unwrap();
        let second = describe(&tree).unwrap();
        assert_eq!(first, second, "describe must be order-independent");

        let rels: Vec<&str> = first.iter().map(|e| e.rel.as_str()).collect();
        assert_eq!(
            rels,
            vec![
                "payload-tree",
                "payload-tree/a.txt",
                "payload-tree/link",
                "payload-tree/sub",
                "payload-tree/sub/b.txt"
            ]
        );

        let link = first.iter().find(|e| e.rel.ends_with("link")).unwrap();
        assert_eq!(link.kind, EntryKind::Symlink);
        // The hash is of the target *path*, never the target's content.
        assert_eq!(
            link.sha256.as_deref(),
            Some(sha256_bytes(dir.join("outside.txt").as_os_str().as_encoded_bytes()).as_str())
        );
        assert_eq!(total_size(&first), 6, "3 + 3 bytes of real file content");
    }

    #[test]
    fn describe_of_a_single_file_is_one_entry_named_by_the_file() {
        let dir = scratch("single");
        let path = dir.join(".env");
        fs::write(&path, b"TOKEN=x").unwrap();
        let entries = describe(&path).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].rel, ".env");
        assert_eq!(entries[0].kind, EntryKind::File);
        assert_eq!(entries[0].size, 7);
    }

    /// L6: `disk_size` used to recurse where `walk` was deliberately made
    /// iterative. On a small stack a deep tree overflows the recursive form
    /// (the process aborts — that abort is the red this test exists to show);
    /// the iterative form walks on the heap and does not care about stack
    /// depth at all.
    #[test]
    fn disk_size_survives_a_deep_tree_on_a_small_stack() {
        let dir = scratch("deep-disk");
        let deep = dir.join("top");
        fs::write(dir.join("top.txt"), b"abc").unwrap();
        // Depth fits macOS PATH_MAX (1024) there; Linux gets the deeper tree
        // that overflows the recursive form on this stack size.
        #[cfg(target_os = "linux")]
        const DEPTH: usize = 1200;
        #[cfg(windows)]
        const DEPTH: usize = 60;
        #[cfg(not(any(target_os = "linux", windows)))]
        const DEPTH: usize = 400;
        let mut current = deep.clone();
        for _ in 0..DEPTH {
            current = current.join("d");
        }
        fs::create_dir_all(&current).unwrap();
        fs::write(current.join("leaf"), b"1234567").unwrap();
        let root = dir.clone();
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || disk_size(&root))
            .unwrap();
        assert_eq!(handle.join().unwrap(), 10, "3 + 7 bytes at both depths");
    }

    #[test]
    fn missing_path_is_an_io_error_not_a_panic() {
        let err = sha256_file(Path::new("/nonexistent/qshelf/probe")).unwrap_err();
        assert_eq!(err.exit_code(), crate::error::EXIT_ERROR);
    }
}
