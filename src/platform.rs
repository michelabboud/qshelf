//! The platform facade: every OS-specific filesystem primitive qshelf
//! uses, behind one surface.
//!
//! The implementation lives in a per-OS crate — `qshelf-os-unix` on
//! Linux/macOS (`renameat2` where the kernel has it, the fd-relative
//! claim-and-verify fallback elsewhere) and `qshelf-os-windows` on
//! Windows (held handles, `CREATE_NEW` claims, `MoveFileEx`, DACL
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
    FileId, NoReplaceMethod, PortableMode, RenameOutcome, component_eq, is_fat_family,
    path_starts_with_folded, paths_equal_folded,
};
