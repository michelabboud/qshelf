# 0008 — Destructive steps are fd-relative (Q4, implemented)

- **Date:** 2026-12-09 · **Supersedes:** the deferral recorded in
  ARCHITECTURE's threat model (consequence 1) and PROGRESS item 9.
- **Context:** every destructive step used to be pathname-based after a
  pathname-based check. The window was documented at three sites and
  endorsed as deferred with evidence: closing it meant reimplementing
  recursive removal fd-relative in the tool that must be right on the worst
  day, for a remainder reachable only by an actor racing its own uid.

## Decision

Implement it, at Michel's word (2026-12-09, approving the full backlog).

- `fsident::rename_noreplace` now holds both parents
  (`openat(O_DIRECTORY|O_NOFOLLOW)`) and performs `renameat2` /
  claim-and-verify (`mkdirat` / `openat(O_EXCL)` + `renameat`) relative to
  them. `rename_noreplace_at` exposes the held-parent form for callers
  acting repeatedly inside one directory.
- `fsident::remove_at` removes a file, symlink, or tree relative to a held
  parent, iteratively and post-order. Classification is by `fstatat`
  (no-follow) before any open — opening a symlink `O_NOFOLLOW` without
  `O_PATH` fails `ELOOP`, so stat comes first (measured). Descent replays
  the component chain from the held ancestor per visit instead of holding
  one descriptor per level: depth costs time, not descriptors, and there is
  no fd-exhaustion depth on any platform.
- Call sites: `move_path` (via `rename_noreplace`), EXDEV publish and
  source removal, `delete_payload`, staging discard, and
  `Vault::move_to` (plain `renameat` between held state dirs).
  `verify_source_identity` reads identity by `fstatat` inside the held
  parent, so check and act share the anchor.

## Trade-offs accepted

- More unsafe libc surface (`openat`/`fstatat`/`fdopendir`/`readdir`/
  `unlinkat`/`renameat2`), each with a SAFETY note. `readdir`'s errno
  protocol differs by libc (`__errno_location` vs `__error`), cfg'd.
- Removal is O(depth) opens per entry in the worst case — slower than
  `remove_dir_all` on pathological trees, irrelevant at payload scale.
- The irreducible remainder is unchanged and stated in ARCHITECTURE: the
  terminal name lookup inside the held directory. No rename-by-inode
  exists; a same-uid racer swapping the final name in the last microseconds
  remains out of model.

## Evidence

- Existing hostile-input suites (fix_round, round3, review_regressions,
  exdev, concurrency) pass unchanged — 231 tests, debug and release.
- New `fsident` tests: a symlink inside the tree pointing outside is
  unlinked, never followed (victim byte-identical after); a symlink as the
  removal root is unlinked itself; a 400-deep tree removes on a 256 KiB
  stack thread.
