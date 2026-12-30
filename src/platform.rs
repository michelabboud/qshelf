//! The platform facade: every OS-specific filesystem primitive qshelf
//! uses, behind one surface.
//!
//! The implementation lives in a per-OS crate — `qshelf-os-unix` on
//! Linux/macOS (`renameat2` where the kernel has it, the fd-relative
//! claim-and-verify fallback elsewhere) and `qshelf-os-windows` on
//! Windows (held handles, exclusive by-handle renames and deletes, DACL
//! owner-only access). Shared types live in `qshelf-os-api`. Nothing else
//! in this crate may name `std::os::unix`, `std::os::windows`, or `libc` —
//! that is the rule ADR 0009 records, and the reason a Windows build is a
//! config choice here rather than a port.

#[cfg(unix)]
pub use qshelf_os_unix::*;
#[cfg(windows)]
pub use qshelf_os_windows::*;
#[cfg(not(any(unix, windows)))]
compile_error!("qshelf supports Linux, macOS and other Unixes, and Windows");

pub use qshelf_os_api::{
    EntryExtras, EntryStamp, FileId, NoReplaceMethod, PortableMode, RenameOutcome, component_eq,
    is_fat_family, is_network_or_virtual, is_ram_backed, path_starts_with_folded,
    paths_equal_folded,
};

/// Local passthrough drivers can hide a FAT volume behind a generic
/// driver name. WSL reports Windows drives as drvfs or 9p with a drvfs
/// tag. The Linux probe normalizes the latter before this check.
pub(crate) fn opaque_local_volume(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case("drvfs") || qshelf_os_api::is_fuse_block(name)
}

// Windows reads the DACL with capture_security, outside extras_of.
#[cfg(windows)]
pub(crate) fn extras_with_acl_status(
    path: &std::path::Path,
) -> std::io::Result<(EntryExtras, Option<std::io::Error>)> {
    extras_of(path).map(|extras| (extras, None))
}

// Platform hooks implemented by the Unix and Windows crates:
//
// * `secure_payload(path) -> io::Result<()>` — hook 1, on every payload
//   entry right after it lands in the vault (`movefs::move_path`, both
//   paths, when `MoveOptions::into_vault`).
// * `capture_security(path) -> io::Result<Option<String>>` and
//   `restore_security(path, &str) -> io::Result<()>` — hook 2, an opaque
//   per-entry record in the manifest's entry-metadata table (`put`), put
//   back by `restore`.
// * `copy_file(src, dst) -> io::Result<()>` — hook 3, every file on the
//   cross-filesystem copy path (`movefs::copy_one`).
// * `is_ram_backed(fs)` / `is_network_or_virtual(fs)` — hook 4, OS-neutral
//   name classifiers from `qshelf-os-api` (the vault law; doctor).
// * `stamp_tree_at` / `remove_verified_at` / `sync_dir_required` — the
//   bounded removal and required flush behind F1 and U4.
// * `extras_of` / `xattr_names` / `copy_xattrs` — U11.
