# Report 0008 — `windows-sys` for the `qshelf-os-windows` crate

**Date:** 2026-12-09 · **Crates:** `windows-sys 0.101` (+ `windows-link`),
features `Win32_Foundation`, `Win32_Storage_FileSystem`, `Win32_Security`,
`Win32_Security_Authorization`, `Win32_System_WindowsProgramming`,
`Win32_System_SystemInformation` · **Decision:** adopt, inside
`crates/qshelf-os-windows` only.

## What it is

Microsoft's generated Win32 bindings for Rust: raw FFI declarations for the
Win32 API, with no logic of its own. It is the binding crate the Rust
ecosystem standardises on.

## Why this was a short vetting

`windows-sys 0.101.0` was **already in qshelf's tree transitively** before
this change — via `clap_builder → anstream → anstyle-query/anstyle-wincon`
(Cargo.lock). Making it direct in the Windows crate adds no new crate to
the resolved graph; it only names the Win32 features qshelf's own code
needs (`CreateFileW`, `MoveFileExW`, `GetFileInformationByHandle`, the
security-descriptor and SDDL functions) instead of inheriting whatever subset
clap happened to enable. `cargo audit` covers the whole graph either way and
stays clean.

## Risk read

- **Surface:** bindings only — there is no code to audit beyond trusting the
  generator, which is the same trust every other Windows Rust binary in the
  tree (clap itself) already places.
- **Linking:** `windows-link` links the import libraries of the Windows SDK
  that ship with the MSVC toolchain; on `windows-latest` CI that is the
  native `rustc` target, so no new build-time machinery appears.
- **Containment:** the dependency exists only behind
  `cfg(windows)` in `crates/qshelf-os-windows`. Linux and macOS builds never
  compile it, and the binary crate cannot name a Win32 API directly — that
  is ADR 0009's rule, enforced by the crate split rather than by review
  vigilance.

## Verdict

Adopt `windows-sys 0.101` as a direct dependency of `qshelf-os-windows`.
No other new crates enter the tree with the Windows port.
