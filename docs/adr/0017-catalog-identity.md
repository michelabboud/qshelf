# 0017 — Identify inventories consistently

## Context

A manual inventory in one state can share a directory name with an
unreadable manifest in another state. Earlier code interpreted the
second item as moved and left its previous SQLite row in place.
Doctor and status also derived different expected Markdown names.

## Decision

Give each digest-bound inventory its own key with state and name.
Escape an ordinary Unix item beginning with the inventory prefix as
`./@inventory:…`. Keep the bare inventory key read-only. Resolve legacy
Markdown spellings only when unambiguous. Doctor and status share the
same comparison. Before treating a failed read as a concurrent move,
confirm the old directory disappeared and the catalog identity matches.

## Alternatives rejected

Using just the basename collapses distinct items. Silently renaming
directories would invalidate saved paths and instructions. Rewriting
historical Markdown during status would mutate the evidence being checked.

## Consequences

No automatic move, rewrite or schema change. A legacy collision may
need explicit names in the operator's index. A matching inventory never
substitutes for the original operational manifest.

## Status

Accepted 2026-12-30. Amends [0015](0015-manual-inventory.md).
