# 0019. Require a unique physical name for state changes

## Context

An exact path identifies a directory, but Markdown, undo commands and
the SQLite catalog use a key shared across states. Deleting a payload
when the closed destination is occupied can leave an incomplete item.

## Decision

Check every state even for exact paths. Refuse conflicting directories
and report a move during lookup separately. Check the destination before
mutation and keep the final no-replace move.

## Alternatives rejected

Selecting a single directory by path would still update ambiguous
records. Automatically renaming a duplicate could invalidate references
to preserved evidence.

## Consequences

Operators must reconcile duplicates offline before retrying. A concurrent
writer can still occupy a destination after preflight. This check cannot
make a multi-step filesystem operation atomic.

## Status

Accepted for 0.5.10.
