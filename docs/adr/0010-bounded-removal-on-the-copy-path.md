# 0010 — The copy path removes only what it verified, through one held parent

- **Status:** Accepted
- **Date:** 2026-12-10
- **Source:** review of v0.5.0 (findings F1/U1, U2, U4)

## Context

On `EXDEV`, `put` and `restore` copy, verify the copy, re-hash the source,
publish the copy, then remove the source. v0.5.0 removed the source with a
recursive fd-relative delete of **whatever the tree held by then**. A re-hash
of a large tree takes minutes; anything appended or created in the source
after the re-hash looked at it was destroyed, and the command exited 0. The
identity check and the act also reopened the source's parent by path for each
step, while their comments said one descriptor was held.

## Decision

1. `move_path` opens the source's parent **once**; the identity check, the
   rename and the removal all act through that descriptor.
2. The copy path **stamps** the source (per entry: identity, kind, size,
   mtime, ctime; directories by identity only) before and after the re-hash.
   The stamps must agree, or the move is refused with nothing published.
3. After publication the source is removed by `remove_verified_at`: a first
   pass re-stamps everything and refuses before any unlink; a second pass
   removes in post-order, re-stamping each entry immediately before its
   `unlinkat`, and removes directories with plain `rmdir`, so a directory
   that gained an entry stays. Any refusal surfaces as the existing
   `Published` error ("copy published, source not removed").
4. The source is removed only after every copied directory and the
   destination's parent are flushed (`sync_dir_required`); a filesystem that
   cannot flush a directory at all (`EINVAL`/`ENOTSUP`) is accepted as having
   no stronger guarantee.
5. Payload deletion (`close --outcome deleted`) uses the same bounded removal.

## Alternatives rejected

- **Rename the source aside before copying** (a hidden sibling on its own
  filesystem), restoring the name on failure. It blocks new path-based writes,
  but a writer holding an open descriptor still writes into the moved inode,
  so the bounded check is needed anyway; and a crash mid-copy leaves the
  user's file under a hidden name nobody will look for.
- **Re-hash again just before removal.** Narrows the window from minutes to
  the length of a hash, which is still minutes on a large tree.
- **Unbounded removal plus documentation.** Silent loss is not acceptable for
  the one tool whose purpose is not losing files.

## Consequences

- No write or new file in the source is ever destroyed by the copy path: the
  outcome is a refusal, or a published copy plus a source that still holds
  the newer entries.
- A removal can stop partway (some verified entries gone, newer ones kept).
  Every removed entry was verified identical to the published copy.
- The irreducible remainder: the microseconds between an entry's re-stamp and
  its `unlinkat`, and a same-size write that lands within one timestamp tick
  on a filesystem with coarse timestamps. POSIX has no "unlink this inode if
  unchanged".
- Windows has a path-based implementation of the same contract until lane C
  makes it handle-based (`TODO(lane-c)` in `qshelf-os-windows`).
