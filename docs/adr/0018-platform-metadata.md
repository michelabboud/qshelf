# 0018 — Keep independent file evidence on ACL errors

## Context

A failed macOS ACL read used to discard independent information about
extended attributes, hard links and sparse files. Linux block-backed
FUSE drivers may supply a subtype in their mount name.

## Decision

Report an uncertain ACL separately and retain the available metadata.
Keep the strict metadata interface for existing callers. Treat a
missing path as an error. Apply the same opaque-volume check to the
base FUSE block driver and its subtypes, including the device probe
for FAT. Keep actual filesystem protections during simulated tests.

## Alternatives rejected

A default empty metadata record can hide copy losses. Assuming all
subtypes are safe would bypass the creation rule.

## Consequences

Operators still need to preserve ACL contents separately when crossing
filesystems. Existing vaults remain accessible. Doctor flags unsuitable
storage even when an existing vault can be opened.

## Status

Accepted 2026-12-30. Extends [0016](0016-opaque-local-mounts.md).
