# 0013 — Windows deletes, secures and renames through held handles

- **Status:** Accepted
- **Date:** 2026-12-10
- **Supersedes:** the Windows column of [0009](0009-platform-tiers-and-os-crates.md)'s
  tier table (no-replace move, anti-swap parent, identity, private vault),
  its long-path bullet, and its claim that Win32 has no handle-relative
  rename or unlink. The rest of 0009 stands.
- **Source:** review of v0.5.0, Windows platform findings W1–W10.

## Context

ADR 0009 described the Windows tier as path-based under a held parent,
"because Win32 has no handle-relative rename or unlink". That was wrong:
`SetFileInformationByHandle` with `FileRenameInfo` renames through a handle
(relative to a held directory handle, through `RootDirectory`), and with
`FileDispositionInfo`/`FileDispositionInfoEx` it deletes through a handle.
Building on the wrong premise left four real gaps:

- **Payloads kept their old access (W1).** A same-volume `MoveFileEx` keeps
  a file's DACL, including entries inherited from where it lived
  (`Users: Read` from `C:\`). Every user holds "bypass traverse checking",
  so the vault folder's owner-only DACL stopped others listing it but not
  opening a payload whose path they knew.
- **Tree deletion resolved names by path (W3), one entry at a time (W7).**
  A directory opened with `FILE_SHARE_DELETE` could be renamed away and
  replaced between its check and the deletes beneath it, and a sharing
  violation halfway left a half-deleted tree.
- **The no-replace claim proved nothing (W9).** The `CREATE_NEW`
  placeholder was created, re-verified, deleted, and then `MoveFileEx`
  without `REPLACE_EXISTING` was called — which already refuses an occupied
  name atomically. The placeholder could leak on error paths.
- **Long paths depended on a registry policy (W5).** The longPathAware
  manifest is honoured only when `LongPathsEnabled` is on.

## Decision

1. **Deletion is by handle, all entries held before any is deleted.** The
   tree is stamped through no-follow handles. Removal then opens every
   stamped entry with `DELETE` access — directories without
   `FILE_SHARE_DELETE`, so none can be renamed or replaced while names
   beneath it are resolved — and checks each one's identity and stamp
   through its own handle. Only then is each deleted, deepest first,
   through that same handle with `FileDispositionInfoEx`
   (`DELETE | POSIX_SEMANTICS | IGNORE_READONLY_ATTRIBUTE`), falling back
   to `FileDispositionInfo` where the extended class is not supported. A
   name redirected through a junction opens a different object and fails
   its identity check; an entry someone holds without share-delete fails
   its open. Either way nothing has been removed yet. This is Windows's
   `remove_verified_at`, the same bounded contract as ADR 0010.
2. **Every payload entry is secured in the vault.** Right after the move
   (rename and copy paths), each entry gets the owner-only DACL explicitly
   and protected, through a no-follow handle opened `MAXIMUM_ALLOWED`, so
   the write is exactly that entry's and propagates nowhere. Before the
   move, the entry's DACL is captured as SDDL into the manifest's
   entry-metadata table. Restore re-applies it: a protected DACL whole, an
   unprotected one as its explicit entries with the destination parent's
   inheritable entries merged in. A record that cannot be applied leaves
   the entry inheriting from its destination, with a loud warning. The
   owner is not recorded: a move keeps it, and setting another owner needs
   a privilege.
3. **The no-replace move renames through an exclusively held source
   handle**, reported as `FilesystemNoReplace`. The source is opened with
   DELETE access and without `FILE_SHARE_DELETE`, then renamed through that
   handle (`FileRenameInfo`, `ReplaceIfExists = FALSE`); the filesystem
   checks the name and renames under its own directory lock. Holding the
   source is the part that matters: plain `MoveFileEx` opens its source
   sharing delete, so two lanes can each open one item, the first rename
   it into place, and the second rename the same object onto the name it
   already has — which Windows reports as success. Both lanes "won"
   (measured on windows-latest; this paragraph was corrected the same day,
   before the branch merged, when CI showed it).
4. **Every Win32 path is absolute and `\\?\`-prefixed** (`\\?\UNC\` for a
   share) after `GetFullPathNameW`, as std does. Paths beyond 260
   characters work whether or not the policy is on. An embedded NUL is
   refused.
5. **Vault directories and owner-only files are created with their DACL**
   in `SECURITY_ATTRIBUTES`, never created loose and tightened after.
6. **Identity is `FILE_ID_INFO`**: a 64-bit volume serial and a 128-bit
   file id, so ReFS ids fit. It falls back to the 64-bit index where a
   filesystem does not answer that class.

## Alternatives rejected

- **Inherit-only payload DACLs** (remove the explicit entries and let the
  vault folder's DACL flow down). Correct in steady state, but inheritance
  is recomputed by a propagation walk, and that walk is a tree traversal
  nobody verified. An explicit, protected DACL per entry, through a
  no-follow handle, is exact and local.
- **`SetNamedSecurityInfoW` for restore.** It merges parent inheritance,
  but it resolves the path (following a final link) and propagates into
  existing children. `SetSecurityInfo` on a no-follow `MAXIMUM_ALLOWED`
  handle merges the parent's entries without either.
- **`MoveFileEx` without `REPLACE_EXISTING`.** Atomic against an occupied
  name, but not against a second lane renaming the same source onto itself
  (above). The `CREATE_NEW` placeholder of 0.5.0 hid that by accident; an
  exclusively held source handle prevents it by construction.
- **Refusing sources with alternate data streams on the copy path**
  instead of copying them. `CopyFileExW` (with `COPY_FILE_FAIL_IF_EXISTS`
  and `COPY_FILE_COPY_SYMLINK`) carries streams, attributes and times and
  never overwrites. Refusing would make every downloaded file (which
  carries `Zone.Identifier`) unmovable across volumes.

## Consequences

- A deletion holds one handle per entry until it finishes. Very large
  trees cost handles and memory, not correctness.
- Restore can no longer silently hand back a file locked to the owner;
  restoring a file that had other users' access gives that access back,
  recomputed for its destination.
- The Windows ledger fingerprint uses the wider identity, so after an
  upgrade each manifest is re-read once. The ledger is derived, so nothing
  is lost.
- What stays path-resolved: the rename's destination name (a full path in
  `FileRenameInfo`, under a held destination folder), and `set_owner_only`
  for the vault's own folders, which `SetNamedSecurityInfoW` sets by path.
  Both act on paths qshelf created and pins.
