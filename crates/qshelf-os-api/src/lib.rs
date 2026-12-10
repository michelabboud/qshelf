//! OS-neutral types for qshelf's per-OS crates.
//!
//! The binary crate depends on `qshelf-os-unix` or `qshelf-os-windows`
//! (selected by target in `src/platform.rs`); both implement the same
//! function surface over the types defined here. No raw fd, errno, Win32
//! error code, or mode bit crosses this boundary — per-OS error
//! classification (EXDEV vs ERROR_NOT_SAME_DEVICE, EEXIST vs
//! ERROR_ALREADY_EXISTS) happens inside the OS crates.

use std::ffi::OsStr;
use std::path::Path;

/// A file's identity: the thing about a file that a path cannot tell you.
///
/// Opaque by design. On Unix it is `(device, inode)`; on Windows it is
/// `(volume serial, 128-bit file index)`. Nothing persists a `FileId` (the
/// ledger and manifests carry none), so the representation may differ per
/// OS without a data migration — vaults are single-OS anyway (ADR 0009).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId([u64; 3]);

impl FileId {
    /// Build from OS words. Unix: `[dev, ino, 0]`. Windows:
    /// `[volume serial, file index low, file index high]`.
    pub const fn from_words(words: [u64; 3]) -> Self {
        FileId(words)
    }

    pub const fn words(&self) -> [u64; 3] {
        self.0
    }
}

impl std::fmt::Display for FileId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "file-id {}:{}:{}", self.0[0], self.0[1], self.0[2])
    }
}

/// What a no-replace rename did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameOutcome {
    /// The rename happened, and the destination was provably empty.
    Renamed,
    /// Something already occupied the destination. Nothing was changed.
    Occupied,
    /// The source and destination are on different filesystems/volumes.
    CrossDevice,
}

/// How the no-replace guarantee was obtained, for honest reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoReplaceMethod {
    /// `renameat2(RENAME_NOREPLACE)` — the kernel guarantees it, atomically.
    /// Linux only.
    Kernel,
    /// An `O_EXCL` placeholder held open, re-verified immediately before an
    /// ordinary `rename` over it. Not atomic. macOS and other Unixes.
    ClaimAndVerify,
    /// A `CREATE_NEW` placeholder held and re-verified, deleted, and the
    /// source moved into place with `MoveFileEx` (which has no NOREPLACE
    /// flag). The delete-then-move step is a fail-safe race window: a
    /// competitor who wins it makes the move refuse, never clobber.
    /// Windows only.
    WindowsClaim,
}

/// A file's protection/permission summary, portable across OSes.
///
/// `bits` is the Unix mode where Unix has one. On Windows it is a
/// fabrication (`0o444` readonly, `0o666` otherwise, `0o700` when the DACL
/// is owner-only) good enough for messages and for the readonly bit, which
/// is the part Windows actually restores. Owner-only *access* on Windows
/// is a DACL property checked through the OS crates, not through `bits`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortableMode {
    pub bits: u32,
    pub readonly: bool,
}

impl PortableMode {
    /// Whether the Unix bits grant anything to group or world.
    pub fn grants_to_others(&self) -> bool {
        self.bits & 0o077 != 0
    }

    /// Whether this mode matches a recorded mode value (the manifest's
    /// `mode` column, written by `portable_mode_of` at quarantine time).
    /// Unix compares the recorded bits exactly; Windows compares only the
    /// readonly bit, the one attribute NTFS metadata carries.
    pub fn matches_recorded(&self, recorded_bits: u32) -> bool {
        if cfg!(windows) {
            self.readonly == (recorded_bits & 0o222 == 0)
        } else {
            self.bits == recorded_bits
        }
    }
}

/// Whether a filesystem type name (as reported by the OS: Linux
/// `vfat`, macOS `msdos`, Windows `FAT32`/`exFAT`, BSD `msdosfs`) is in
/// the FAT family — no ACLs, no stable file identity, so the vault
/// cannot live there (see the `vault-filesystem-unsupported` law).
/// Comparison is case-insensitive and ignores surrounding whitespace;
/// the name spellings are the complication, not the capitalisation.
pub fn is_fat_family(fs_name: &str) -> bool {
    let upper = fs_name.trim().to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "FAT" | "FAT12" | "FAT16" | "FAT32" | "VFAT" | "EXFAT" | "MSDOS" | "MSDOSFS"
    )
}

#[cfg(test)]
mod fat_family_tests {
    use super::is_fat_family;

    #[test]
    fn every_os_spelling_of_fat_is_refused() {
        for name in [
            "vfat", "VFAT", "FAT", "FAT12", "FAT16", "FAT32", "exFAT", "EXFAT", "msdos", "msdosfs",
            " fat32 ",
        ] {
            assert!(is_fat_family(name), "{name} must read as FAT family");
        }
    }

    #[test]
    fn acl_capable_filesystems_are_not_refused() {
        for name in [
            "ext4", "xfs", "btrfs", "apfs", "hfs", "NTFS", "ReFS", "tmpfs", "zfs", "",
        ] {
            assert!(!is_fat_family(name), "{name} must not read as FAT family");
        }
    }
}

/// Whether the running filesystem family treats names case-insensitively:
/// Windows always (NTFS default), macOS by default (APFS), Linux no.
pub const CASE_INSENSITIVE_NAMES: bool = cfg!(any(windows, target_os = "macos"));

fn fold(s: &str) -> String {
    if CASE_INSENSITIVE_NAMES {
        s.to_lowercase()
    } else {
        s.to_owned()
    }
}

/// Compare one path component with an expected name, folding case where the
/// filesystem does. `.GIT` under a case-insensitive filesystem *is* `.git`,
/// and a law written with an exact compare says otherwise (ADR 0009).
pub fn component_eq(component: &OsStr, expected: &str) -> bool {
    fold(&component.to_string_lossy()) == fold(expected)
}

/// `path.starts_with(prefix)` with case folding on case-insensitive
/// filesystems. Prefix components are compared whole (a `C:` prefix stays
/// `C:`), matching `Path::starts_with` semantics.
pub fn path_starts_with_folded(path: &Path, prefix: &Path) -> bool {
    if !CASE_INSENSITIVE_NAMES {
        return path.starts_with(prefix);
    }
    let mut rest = path.components();
    for want in prefix.components() {
        match rest.next() {
            Some(got)
                if fold(&got.as_os_str().to_string_lossy())
                    == fold(&want.as_os_str().to_string_lossy()) => {}
            _ => return false,
        }
    }
    true
}

/// Whole-path equality with case folding on case-insensitive filesystems.
pub fn paths_equal_folded(a: &Path, b: &Path) -> bool {
    if !CASE_INSENSITIVE_NAMES {
        return a == b;
    }
    let ca: Vec<String> = a
        .components()
        .map(|c| fold(&c.as_os_str().to_string_lossy()))
        .collect();
    let cb: Vec<String> = b
        .components()
        .map(|c| fold(&c.as_os_str().to_string_lossy()))
        .collect();
    ca == cb
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn component_compare_folds_only_where_the_fs_does() {
        if CASE_INSENSITIVE_NAMES {
            assert!(component_eq(OsStr::new(".GIT"), ".git"));
        } else {
            assert!(!component_eq(OsStr::new(".GIT"), ".git"));
        }
        assert!(component_eq(OsStr::new(".git"), ".git"));
    }

    #[test]
    fn folded_prefix_matches_component_wise() {
        let path = PathBuf::from("/vault/inbox/item");
        assert!(path_starts_with_folded(&path, Path::new("/vault")));
        assert!(!path_starts_with_folded(&path, Path::new("/vault/inbox2")));
    }
}
