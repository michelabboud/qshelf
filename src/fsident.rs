//! Compatibility names for the filesystem-identity primitives.
//!
//! The implementation moved to the per-OS crates (`qshelf-os-unix`,
//! `qshelf-os-windows`) in 0.4.0; this module keeps the names the rest of
//! the binary crate already uses, now resolved through
//! [`crate::platform`]. New code should call `crate::platform` directly.

pub use crate::platform::{
    DirHandle, Handle, identity_at, open_parent, remove_at, rename_at, rename_noreplace,
    rename_noreplace_at,
};
pub use qshelf_os_api::{FileId, NoReplaceMethod, RenameOutcome};

/// The pre-0.4.0 name for [`FileId`]. The struct it used to denote
/// (`{dev, ino}`) was Unix-shaped; the type is now opaque across OSes.
pub type FileIdentity = FileId;
