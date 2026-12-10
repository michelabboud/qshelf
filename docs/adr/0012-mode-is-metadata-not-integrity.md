# 0012 — A file's mode is metadata to restore, not part of the integrity gate

- **Status:** Accepted (reverses the mode check added in 0.5.0)
- **Date:** 2026-12-10
- **Source:** review of v0.5.0 (findings F3, U3, U11; platform hook 2)

## Context

0.5.0 recorded each entry's mode in the manifest and refused a restore with
`payload-integrity` (exit 3) when the mode had changed. `chmod -R go-rwx` on
the vault — ordinary housekeeping for a directory full of secrets — made
every restore fail. Separately, a cross-filesystem copy silently dropped
extended attributes, ACLs, hard links and sparseness, and Windows needs a
place to record each entry's security descriptor.

## Decision

1. The integrity gate is **content, kind and size** (and the symlink target).
   A mode difference is reported as drift, and `restore` re-applies the
   recorded mode to the landed entries (files first, then directories
   deepest first).
2. The manifest gains an optional **entry-metadata table** (`rel`,
   `security`, `extras`), written only when an entry has something to
   record: the platform's opaque security record (`capture_security`; SDDL
   on Windows, nothing on Unix) and the presence of xattrs, an ACL, extra
   hard links or sparseness. Old manifests load with it empty; readers that
   predate it skip its three-column rows.
3. The copy path copies extended attributes where the platform can (Linux
   and macOS; Linux POSIX ACLs ride along as `system.posix_acl_*`), warns by
   name about any it cannot, and warns when hard links are split or a sparse
   file is written in full.

## Alternatives rejected

- **Keep mode in the gate.** It confuses housekeeping with corruption, and a
  tool that refuses to hand files back after a `chmod` is the wrong default.
- **Copy every metadata kind faithfully.** Needs new dependencies (ACL
  libraries) or privileges (`security.*` labels); recording presence and
  warning is honest within the existing dependency budget (ADR 0003).

## Consequences

- A payload whose bytes are intact restores after any mode change.
- macOS ACLs are outside the xattr namespace and are not detected (known
  miss); Windows alternate data streams belong to lane C.
