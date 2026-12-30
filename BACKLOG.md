# Backlog

## Review corrections on 2026-12-30

0.5.10 addresses the catalog identity, drift, mount classification and ACL reporting findings. See ADRs 0017 and 0018.

## Disposition on 2026-12-29

1. The usage guide covers creation-only refusal and RAM-backed roots.
   ADR 0016 covers opaque local mounts.
2. Doctor and status distinguish an inaccessible ledger from damage.
   The doctor integration test covers both messages.
3. Required-directory flush failures are injected before and after publication.
4. WSL drive detection, opaque fuseblk refusal and native macOS ACL reporting
   are implemented. ACL restoration across filesystems remains manual.
5. Windows uses the platform crate and handle operations in ADR 0013.
   The earlier lane placeholder is gone.

## Original entries from 2026-12-10

Dated one-liners for everything deferred or spotted and not done. Each line
carries its date, its source and its status; a line leaves only by being done
or by Michel's word.

- 2026-12-10 · core lane (review of 0.5.0) · open — `docs/guides/usage.md` law table: `vault-filesystem-unsupported` now also covers RAM-backed roots, and applies at creation only (ADR 0011). The guide is another lane's file; update it at merge.
- 2026-12-10 · core lane · open — `SchemaState` gained `Unreadable` (permission/I/O/full disk); doctor and status should report it as "cannot read, fix the cause", never advise `reindex --drop`.
- 2026-12-10 · core lane · open — the copy path's required directory flush (U4) has no failure-injection test: a failing `fsync` on a directory needs a faulty filesystem. Covered by reading only.
- 2026-12-10 · core lane · open — known misses of the vault filesystem law: the Windows volume type behind a WSL `drvfs`/`9p` mount, FAT behind a bare `fuseblk`, and macOS ACLs (outside the xattr namespace). Warned about, not detected.
- 2026-12-10 · core lane · open — the Windows side of the new platform surface is minimal and marked `TODO(lane-c)`; lane C completes it.

## Review of the 0.5.10 candidate

2026-12-30, Astra 7875. High impact, uncommon legacy layout, addressed in 0.5.10.
Two states holding different payloads under one basename could make
the short form of a deletion request select the wrong item. Refuse
ambiguous names even with an exact path. Exercise both payloads.
Also keep a readable row beside a broken duplicate, preserve truncated
Markdown, update unambiguous legacy rows and print a usable undo command.
