# Architecture decision records

Every decision here passed at least one of the tests in global Rule 10: two or
more viable options with real trade-offs, expensive to reverse, a new
contributor would ask "why is it done this way?", or it rejects the obvious
choice. Decisions with one reasonable answer are not recorded.

ADRs are **never edited or deleted** — a decision that changes is superseded by
a new one, and the old record stays as history.

| # | Title | Status | Date |
|---|---|---|---|
| [0001](0001-vault-layout-as-lifecycle.md) | The vault layout IS the lifecycle, and v1 handles files only | Accepted | 2026-08-15 |
| [0002](0002-validation-before-mutation-is-a-type.md) | Validation-before-mutation is enforced by the type system | Accepted | 2026-08-15 |
| [0003](0003-two-dependencies-and-hand-rolled-utc.md) | Two dependencies, and a hand-rolled UTC formatter | Accepted | 2026-08-15 |
| [0004](0004-derived-ledger.md) | SQLite joins as a derived record; markdown stays the truth | Accepted | 2026-08-15 |
| [0005](0005-one-direction-warn.md) | The warning channel is outbound only, and inbound is unrepresentable | Accepted | 2026-08-15 |
| [0006](0006-hand-rolled-config-that-degrades.md) | Keep the hand-rolled config parser, and make rejection harmless | Accepted | 2026-08-15 |
| [0007](0007-windows-is-out-of-scope-and-ci-proves-it.md) | Windows is out of scope, and CI measures the claim | Accepted | 2026-08-18 |
| [0008](0008-dirfd-relative-destructive-steps.md) | Destructive steps are fd-relative (Q4 implemented) | Accepted | 2026-12-09 |
| [0009](0009-platform-tiers-and-os-crates.md) | Platform tiers: Linux, macOS and Windows, each in its own crate | Accepted | 2026-12-09 |
| [0010](0010-bounded-removal-on-the-copy-path.md) | The copy path removes only what it verified, through one held parent | Accepted | 2026-12-10 |
| [0011](0011-vault-filesystem-law-binds-creation.md) | The vault filesystem law binds creation, not every open | Accepted | 2026-12-10 |
| [0012](0012-mode-is-metadata-not-integrity.md) | A file's mode is metadata to restore, not part of the integrity gate | Accepted | 2026-12-10 |
| [0013](0013-windows-acts-through-held-handles.md) | Windows deletes, secures and renames through held handles | Accepted (supersedes part of 0009) | 2026-12-10 |
| [0014](0014-retention.md) | Rolling inbox retention | Accepted | 2026-12-29 |
| [0015](0015-manual-inventory.md) | Manual inventory | Amended by 0017 | 2026-12-29 |
| [0016](0016-opaque-local-mounts.md) | Opaque mounts | Extended by 0018 | 2026-12-29 |
| [0017](0017-catalog-identity.md) | Catalog identity | Accepted | 2026-12-30 |
| [0018](0018-platform-metadata.md) | Platform metadata | Accepted | 2026-12-30 |

## Format

Numbered `NNNN-slug.md`, with Context / Decision / Alternatives rejected (and
why) / Consequences / Status. Written at decision time, not at close-out.
