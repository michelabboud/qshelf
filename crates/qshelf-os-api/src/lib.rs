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
    /// A rename through a source handle held with DELETE access and no
    /// share-delete (`FileRenameInfo`, `ReplaceIfExists = FALSE`): the
    /// filesystem checks the destination name is free and renames under
    /// its own directory lock, so an occupied name is refused atomically
    /// and never replaced, and no second lane can rename the same source
    /// meanwhile. Windows only (on NTFS, which the vault requires).
    FilesystemNoReplace,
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

/// What one entry of a tree looked like at one moment, read without
/// following symlinks: the evidence a bounded removal compares against
/// immediately before it unlinks anything.
///
/// `rel` is the component chain below the tree's root (empty for the root
/// itself), so the stamp is independent of where the tree is mounted.
/// For directories only `id` and `is_dir` are compared — a directory's
/// times change whenever an entry inside it is added or removed, which the
/// removal itself does; a directory that gained an entry is caught by
/// `rmdir` refusing it instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryStamp {
    pub rel: Vec<std::ffi::OsString>,
    pub is_dir: bool,
    pub id: FileId,
    pub size: u64,
    pub mtime_ns: i128,
    pub ctime_ns: i128,
}

impl EntryStamp {
    /// Whether `now` is the same entry, unchanged, as far as a removal
    /// needs to know: same identity and kind, and for anything that is not
    /// a directory, same size, mtime and change time.
    pub fn still_matches(&self, now: &EntryStamp) -> bool {
        if self.id != now.id || self.is_dir != now.is_dir {
            return false;
        }
        self.is_dir
            || (self.size == now.size
                && self.mtime_ns == now.mtime_ns
                && self.ctime_ns == now.ctime_ns)
    }

    /// The entry's path below the root, `/`-separated, for messages.
    pub fn display_rel(&self) -> String {
        if self.rel.is_empty() {
            return ".".to_string();
        }
        self.rel
            .iter()
            .map(|c| c.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
    }
}

/// Extra metadata a cross-filesystem copy may not carry, recorded so its
/// loss is never silent (U11). Presence only: the values themselves are
/// either copied where the platform can, or named in a warning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryExtras {
    /// Extended attribute names, `security.*`/`system.*` included.
    pub xattrs: Vec<String>,
    /// Whether the entry carries an access control list beyond its mode.
    pub acl: bool,
    /// Hard-link count when it is greater than one (a copy splits them).
    pub hard_links: Option<u64>,
    /// Whether the file's allocated size is smaller than its length (a
    /// sparse file is copied dense).
    pub sparse: bool,
}

impl EntryExtras {
    pub fn is_empty(&self) -> bool {
        self.xattrs.is_empty() && !self.acl && self.hard_links.is_none() && !self.sparse
    }

    /// One-cell rendering for the manifest: `xattrs=a,b; acl; links=2;
    /// sparse`. Empty when there is nothing to say.
    pub fn render(&self) -> String {
        let mut parts = Vec::new();
        if !self.xattrs.is_empty() {
            parts.push(format!("xattrs={}", self.xattrs.join(",")));
        }
        if self.acl {
            parts.push("acl".to_string());
        }
        if let Some(n) = self.hard_links {
            parts.push(format!("links={n}"));
        }
        if self.sparse {
            parts.push("sparse".to_string());
        }
        parts.join("; ")
    }

    /// Inverse of [`EntryExtras::render`]. Unknown parts are ignored, so a
    /// newer qshelf's cell never makes an older manifest unreadable.
    pub fn parse(cell: &str) -> EntryExtras {
        let mut out = EntryExtras::default();
        for part in cell.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            if let Some(list) = part.strip_prefix("xattrs=") {
                out.xattrs = list
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            } else if part == "acl" {
                out.acl = true;
            } else if let Some(n) = part.strip_prefix("links=") {
                out.hard_links = n.parse().ok();
            } else if part == "sparse" {
                out.sparse = true;
            }
        }
        out
    }
}

/// Whether a filesystem type name (as reported by the OS: Linux
/// `vfat`, macOS `msdos`, Windows `FAT32`/`exFAT`, BSD `msdosfs`) is in
/// the FAT family — no ACLs, no stable file identity, so the vault
/// cannot live there (see the `vault-filesystem-unsupported` law).
/// Comparison is case-insensitive and ignores surrounding whitespace;
/// the name spellings are the complication, not the capitalisation.
/// A FUSE subtype naming FAT (`fuse.exfat`, `fuseblk.exfat`) counts too;
/// a bare `fuseblk` does not say what is behind it and is reported by
/// [`is_network_or_virtual`] as unknown instead.
pub fn is_fat_family(fs_name: &str) -> bool {
    let upper = fs_name.trim().to_ascii_uppercase();
    let base = upper
        .strip_prefix("FUSEBLK.")
        .or_else(|| upper.strip_prefix("FUSE."))
        .unwrap_or(&upper);
    matches!(
        base,
        "FAT" | "FAT12" | "FAT16" | "FAT32" | "VFAT" | "EXFAT" | "MSDOS" | "MSDOSFS" | "UMSDOS"
    )
}

/// Block-backed FUSE types may carry a driver subtype. The driver name
/// alone does not establish the filesystem stored on the device.
pub fn is_fuse_block(fs_name: &str) -> bool {
    fs_name
        .trim()
        .split('.')
        .next()
        .is_some_and(|base| base.eq_ignore_ascii_case("fuseblk"))
}

/// Whether a filesystem type name is held in memory: its contents are
/// gone at the next reboot, so a vault — the only copy of what it holds —
/// must not be created there.
pub fn is_ram_backed(fs_name: &str) -> bool {
    matches!(
        fs_name.trim().to_ascii_lowercase().as_str(),
        "tmpfs" | "ramfs"
    )
}

/// Whether a filesystem type name is a network share, a host-passthrough
/// mount or a FUSE filesystem: the type name says nothing about what
/// really stores the bytes (a WSL `drvfs`/`9p` mount of an exFAT USB
/// drive looks exactly like one of NTFS), so qshelf can neither confirm
/// nor refuse it and says so instead of guessing.
pub fn is_network_or_virtual(fs_name: &str) -> bool {
    let lower = fs_name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "nfs"
            | "nfs4"
            | "cifs"
            | "smb3"
            | "smbfs"
            | "9p"
            | "drvfs"
            | "fuse"
            | "fuseblk"
            | "virtiofs"
    ) || lower.starts_with("fuse.")
        || lower.starts_with("fuseblk.")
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
            "ext4", "xfs", "btrfs", "apfs", "hfs", "NTFS", "ReFS", "tmpfs", "zfs", "", "fuseblk",
        ] {
            assert!(!is_fat_family(name), "{name} must not read as FAT family");
        }
    }

    #[test]
    fn a_fuse_subtype_naming_fat_is_fat() {
        for name in ["fuse.exfat", "fuseblk.exfat", "FUSE.vfat"] {
            assert!(is_fat_family(name), "{name} must read as FAT family");
        }
    }
}

#[cfg(test)]
mod fs_class_tests {
    use super::*;

    #[test]
    fn fuse_block_driver_subtypes_are_distinct_from_network_fuse() {
        for name in ["fuseblk", " FUSEBLK.NTFS ", "fuseblk.exfat"] {
            assert!(is_fuse_block(name));
        }
        for name in ["fuse.sshfs", "fuseblkx", "ntfs"] {
            assert!(!is_fuse_block(name));
        }
    }

    #[test]
    fn ram_backed_filesystems_are_named() {
        assert!(is_ram_backed("tmpfs"));
        assert!(is_ram_backed(" RAMFS "));
        assert!(!is_ram_backed("ext4"));
        assert!(!is_ram_backed("9p"));
    }

    #[test]
    fn network_and_passthrough_filesystems_are_unknown() {
        for name in [
            "nfs",
            "nfs4",
            "cifs",
            "smb3",
            "9p",
            "drvfs",
            "fuseblk",
            "fuse.sshfs",
        ] {
            assert!(is_network_or_virtual(name), "{name}");
        }
        for name in ["ext4", "apfs", "NTFS", "tmpfs", "vfat"] {
            assert!(!is_network_or_virtual(name), "{name}");
        }
    }

    #[test]
    fn extras_round_trip_through_their_cell() {
        let extras = EntryExtras {
            xattrs: vec!["user.a".into(), "security.selinux".into()],
            acl: true,
            hard_links: Some(3),
            sparse: true,
        };
        assert_eq!(EntryExtras::parse(&extras.render()), extras);
        assert!(EntryExtras::parse("").is_empty());
        assert!(EntryExtras::parse("future-thing=1").is_empty());
    }

    #[test]
    fn a_stamp_ignores_directory_times_but_not_file_times() {
        let base = EntryStamp {
            rel: vec![],
            is_dir: true,
            id: FileId::from_words([1, 2, 0]),
            size: 0,
            mtime_ns: 1,
            ctime_ns: 1,
        };
        let touched = EntryStamp {
            mtime_ns: 9,
            ctime_ns: 9,
            ..base.clone()
        };
        assert!(base.still_matches(&touched), "directory times are noise");
        let file = EntryStamp {
            is_dir: false,
            ..base.clone()
        };
        let written = EntryStamp {
            is_dir: false,
            ..touched
        };
        assert!(!file.still_matches(&written), "a file's ctime is evidence");
    }
}

/// Whether the running filesystem family treats names case-insensitively
/// by default: Windows always (NTFS default), macOS by default (APFS).
/// Informational only since F8 — the deny checks below fold case on every
/// OS, because a Linux mount can be case-insensitive too (WSL `/mnt/c`,
/// ext4 `casefold`) and a compile-time answer cannot know which one a path
/// is on. Folding where the filesystem does not can only refuse more,
/// which is the safe direction for a law that refuses.
pub const CASE_INSENSITIVE_NAMES: bool = cfg!(any(windows, target_os = "macos"));

fn fold(s: &str) -> String {
    s.to_lowercase()
}

/// Compare one path component with an expected name, folding case. `.GIT`
/// on a case-insensitive filesystem *is* `.git`, and a law written with an
/// exact compare says otherwise (ADR 0009). Folded on every OS (F8).
pub fn component_eq(component: &OsStr, expected: &str) -> bool {
    fold(&component.to_string_lossy()) == fold(expected)
}

/// `path.starts_with(prefix)` with case folding. Prefix components are
/// compared whole (a `C:` prefix stays `C:`), matching `Path::starts_with`
/// semantics. Folded on every OS (F8) — used only by deny checks.
pub fn path_starts_with_folded(path: &Path, prefix: &Path) -> bool {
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

/// Whole-path equality with case folding. Folded on every OS (F8) —
/// used only by deny checks.
pub fn paths_equal_folded(a: &Path, b: &Path) -> bool {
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
    /// F8: a Linux path can sit on a case-insensitive mount (WSL `/mnt/c`,
    /// ext4 casefold), where `.GIT` is `.git`. The deny checks fold on every
    /// OS; this test replaced one that asserted Linux did NOT fold, which
    /// was the bypass itself.
    fn component_compare_folds_on_every_os() {
        assert!(component_eq(OsStr::new(".GIT"), ".git"));
        assert!(component_eq(OsStr::new(".git"), ".git"));
        assert!(!component_eq(OsStr::new(".gitx"), ".git"));
        assert!(path_starts_with_folded(
            Path::new("/HOME/u/.Claude/projects/x"),
            Path::new("/home/u/.claude/projects")
        ));
        assert!(paths_equal_folded(Path::new("/Vault"), Path::new("/vault")));
    }

    #[test]
    fn folded_prefix_matches_component_wise() {
        let path = PathBuf::from("/vault/inbox/item");
        assert!(path_starts_with_folded(&path, Path::new("/vault")));
        assert!(!path_starts_with_folded(&path, Path::new("/vault/inbox2")));
    }
}
