# Backlog

Dated one-liners for everything deferred or spotted and not done. Each line
carries its date, its source and its status; a line leaves only by being done
or by Michel's word.

- 2026-12-10 · core lane (review of 0.5.0) · open — `docs/guides/usage.md` law table: `vault-filesystem-unsupported` now also covers RAM-backed roots, and applies at creation only (ADR 0011). The guide is another lane's file; update it at merge.
- 2026-12-10 · core lane · open — `SchemaState` gained `Unreadable` (permission/I/O/full disk); doctor and status should report it as "cannot read, fix the cause", never advise `reindex --drop`.
- 2026-12-10 · core lane · open — the copy path's required directory flush (U4) has no failure-injection test: a failing `fsync` on a directory needs a faulty filesystem. Covered by reading only.
- 2026-12-10 · core lane · open — known misses of the vault filesystem law: the Windows volume type behind a WSL `drvfs`/`9p` mount, FAT behind a bare `fuseblk`, and macOS ACLs (outside the xattr namespace). Warned about, not detected.
- 2026-12-10 · core lane · open — the Windows side of the new platform surface is minimal and marked `TODO(lane-c)`; lane C completes it.
