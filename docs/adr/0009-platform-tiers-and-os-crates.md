# 0009 — Platform tiers: Linux, macOS and Windows, each in its own crate

- **Status:** Accepted
- **Date:** 2026-12-09
- **Supersedes:** [0007](0007-windows-is-out-of-scope-and-ci-proves-it.md) (the
  Windows refusal). **Amends:** [0008](0008-dirfd-relative-destructive-steps.md)
  (dirfd-relative steps are the Unix spelling; Windows has no equivalent).

## Context

ADR 0007 refused Windows for the right reason: qshelf's guarantees *are*
kernel primitives, and Windows offers weaker analogues for some of them, so
a Windows build would have shipped a weaker guarantee under the same name.
It also named the condition for changing that: a port is a task with its own
ADR, not a CI matrix entry. This is that ADR.

The port happened in two halves, and only the first is mechanical:

1. **The primitives move into per-OS crates.** `qshelf-os-api` holds the
   shared opaque types (`FileId`, `RenameOutcome`, `NoReplaceMethod`,
   `PortableMode`). `qshelf-os-unix` is the former `src/fsident.rs` plus the
   mode/path/env helpers, unchanged in behaviour. `qshelf-os-windows`
   implements the same function surface over Win32. The binary crate speaks
   only to `crate::platform`; naming an OS API outside the OS crates is now
   a review defect, not just a portability smell.
2. **The shared code learns Windows semantics.** Drive-letter handling in
   destination resolution (a `D:\` original must not resolve onto the
   current drive), case-folded law predicates (`.GIT` *is* `.git` on NTFS
   and on default APFS), the `;`-separated deny-prefix env var, a temp law
   stated over the platform's temp roots instead of the literal `/tmp`,
   NTFS-illegal names refused (`name-illegal-on-this-os`), and manifests
   that store the ordinary `C:\...` spelling rather than `\\?\C:\...`.

## Decision

**qshelf supports Linux, macOS and Windows, in three honest tiers.**
Every tier passes the same integration suite in CI; the tiers differ in
which kernel guarantee backs the no-replace move, and `MoveKind` says which
one each move used.

| Guarantee | Linux | macOS / other Unix | Windows |
|---|---|---|---|
| No-replace move | `renameat2(RENAME_NOREPLACE)`, atomic (`Kernel`) | `O_EXCL`/`mkdirat` claim held open, re-verified, ordinary `rename` over it (`ClaimAndVerify`) | `CREATE_NEW` claim held and re-verified, deleted, `MoveFileEx` into place (`WindowsClaim`) |
| Anti-symlink-swap parent | Held dirfd, `openat`/`fstatat`/`renameat` | Same | Held dir handle pins and refuses reparse points; names still resolve under its path (**wider residual window** — Win32 has no handle-relative rename) |
| Identity | `(dev, inode)` | `(dev, inode)` | Volume serial + 128-bit file index from a held handle |
| Private vault | `0700`/`0600` modes | `0700`/`0600` modes | Inheritance-blocked DACL granting the owner alone |
| Final-link refusal | `O_NOFOLLOW` | `O_NOFOLLOW` | `FILE_FLAG_OPEN_REPARSE_POINT`; junctions and symlinks both refuse at `put` |

Policy decisions this ADR settles:

- **Vaults are single-OS.** Manifests store OS-native original paths and
  the move kind that was used; a vault shared across OSes (dual-boot shared
  disk) is unsupported. Within one OS the manifest format is unchanged.
- **The temp law is the platform's own list**: `/tmp` on Unix;
  `%TMP%`, `%TEMP%`, the std temp directory and `%SystemRoot%\Temp` on
  Windows.
- **UNC and drive-relative vault roots are refused**, as are vaults on
  filesystems without ACLs/file indexes (FAT/exFAT identity is degenerate
  and there is no DACL to make private). NTFS (or ReFS) is the Windows
  vault filesystem.
- **Long paths** beyond 260 characters are a documented limitation on
  Windows unless the process is long-path-aware; qshelf does not ship a
  manifest resource for it yet.
- **Junctions on the EXDEV copy path** are recreated as directory
  symlinks: same target, stronger privilege requirement. The rename path
  (the common case) moves them untouched.

## Consequences

- CI runs the full suite on `windows-latest` (debug and release) and
  `cargo clippy -D warnings` there; the old negative-claim job is gone, and
  the release publishes `qshelf-<v>-x86_64-windows.zip` (`qshelf.exe`)
  beside the Linux and macOS artifacts.
- Two failure-injection tests stay Unix-only and say so in their names:
  an unreadable payload refusing deletion (mode bits have no Windows
  equivalent fixture) and source-removal failure after a published copy.
  They are honest gaps, not silent Windows passes; a DACL-denied fixture
  is future work.
- `windows-sys` becomes a direct dependency of `qshelf-os-windows`. It was
  already in the tree transitively via clap; see report 0008.
- The guarantee wording in the README now names the tier per OS instead of
  promising the Linux primitive everywhere. Writing Linux guarantees in
  prose on a Windows build is exactly the failure ADR 0007 existed to stop.
