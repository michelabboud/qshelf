//! Honest size accounting for the read-only verbs (`status`, `list`,
//! `review`).
//!
//! `hash::disk_size` answered one question badly in three ways: it summed
//! every hard link of a file as if each were a separate copy, and it
//! dropped unreadable subtrees silently, so a payload the operator could
//! not fully see was reported as smaller than it is with nothing said.
//! This walker fixes both:
//!
//! - **Hard links count once.** A file with more than one link is keyed by
//!   its identity (device + inode on Unix, volume + file index on Windows),
//!   and every later link to an identity already counted adds nothing. One
//!   walker can measure several items, so a link shared *between* items is
//!   counted once across the whole page, the way `du` counts it.
//! - **Unreadable entries are counted, not hidden.** Every entry that could
//!   not be stated, and every directory that could not be listed, raises
//!   `unreadable`; the verbs print the number beside the size.
//!
//! The size is the **apparent** size (the bytes the files hold). Allocated
//! size — blocks on disk, which differs for sparse and compressed files —
//! needs a per-OS call that belongs in the platform crates (ADR 0009 keeps
//! `std::os::*` out of this crate); until the facade grows one, the verbs
//! say "apparent" rather than pretend.
//!
//! Errors never fail the verb: a size column must never be the reason an
//! operator cannot see their vault. Iterative, like `hash::walk`, so a deep
//! tree cannot overflow the stack of a read-only listing.

use std::collections::HashSet;
use std::path::Path;

/// What one measurement found.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    /// Apparent bytes, each hard-linked file counted once.
    pub bytes: u64,
    /// Entries (files or directories) that could not be stated or listed;
    /// their bytes are not in `bytes`.
    pub unreadable: u64,
}

impl Usage {
    pub fn add(&mut self, other: Usage) {
        self.bytes += other.bytes;
        self.unreadable += other.unreadable;
    }
}

/// Measures paths, remembering multi-linked files across calls.
#[derive(Default)]
pub struct Walker {
    seen: HashSet<crate::platform::FileId>,
}

impl Walker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Size of everything under `path` (or of `path` itself, for a file).
    /// A `path` that does not exist measures zero and is not unreadable —
    /// an item without a payload directory simply holds nothing.
    pub fn measure(&mut self, path: &Path) -> Usage {
        let mut usage = Usage::default();
        let mut stack = vec![path.to_path_buf()];
        let mut first = true;
        while let Some(current) = stack.pop() {
            let meta = match std::fs::symlink_metadata(&current) {
                Ok(meta) => meta,
                Err(e) if first && e.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) => {
                    usage.unreadable += 1;
                    continue;
                }
            };
            first = false;
            if meta.is_dir() {
                match std::fs::read_dir(&current) {
                    Ok(children) => {
                        for child in children {
                            match child {
                                Ok(child) => stack.push(child.path()),
                                Err(_) => usage.unreadable += 1,
                            }
                        }
                    }
                    Err(_) => usage.unreadable += 1,
                }
            } else if meta.is_file() && self.first_sighting(&current) {
                usage.bytes += meta.len();
            }
            // Symlinks and special files hold no payload bytes of their own.
        }
        usage
    }

    /// True the first time a file's identity is met. Single-link files skip
    /// the identity lookup (the common case costs no extra call); a file
    /// whose identity cannot be read is counted rather than dropped.
    fn first_sighting(&mut self, path: &Path) -> bool {
        if crate::platform::link_count(path) <= 1 {
            return true;
        }
        match crate::platform::identity_of_path(path) {
            Ok(id) => self.seen.insert(id),
            Err(_) => true,
        }
    }
}

/// One-shot measurement, for a verb that sizes a single path.
pub fn usage(path: &Path) -> Usage {
    Walker::new().measure(path)
}

/// `" (N unreadable entries not counted)"`, or nothing when every entry was
/// read — the suffix every verb appends to a size it could not complete.
pub fn unreadable_note(usage: &Usage) -> String {
    match usage.unreadable {
        0 => String::new(),
        1 => " (1 unreadable entry not counted)".to_string(),
        n => format!(" ({n} unreadable entries not counted)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("size-tests-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_hard_linked_file_counts_once_within_and_across_measurements() {
        let dir = scratch("hardlink");
        std::fs::write(dir.join("a"), vec![0u8; 1000]).unwrap();
        std::fs::hard_link(dir.join("a"), dir.join("b")).unwrap();
        std::fs::write(dir.join("c"), vec![0u8; 24]).unwrap();

        let mut walker = Walker::new();
        let usage = walker.measure(&dir);
        assert_eq!(usage.bytes, 1024, "two links to 1000 bytes are 1000 bytes");
        assert_eq!(usage.unreadable, 0);
        // The same inode met again through another path adds nothing.
        assert_eq!(walker.measure(&dir.join("b")).bytes, 0);
        // A fresh walker counts it again — the dedupe is per page, not global.
        assert_eq!(usage_of(&dir.join("b")), 1000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn usage_of(path: &Path) -> u64 {
        usage(path).bytes
    }

    #[test]
    fn a_missing_path_is_empty_not_unreadable() {
        let dir = scratch("missing");
        let usage = usage(&dir.join("nope"));
        assert_eq!(usage, Usage::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_unreadable_note_is_silent_only_when_everything_was_read() {
        assert_eq!(unreadable_note(&Usage::default()), "");
        assert!(
            unreadable_note(&Usage {
                bytes: 0,
                unreadable: 1
            })
            .contains("1 unreadable entry")
        );
        assert!(
            unreadable_note(&Usage {
                bytes: 0,
                unreadable: 3
            })
            .contains("3 unreadable entries")
        );
    }
}
