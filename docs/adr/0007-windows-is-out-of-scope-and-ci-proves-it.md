# 0007 — Windows is out of scope, and CI measures the claim

- **Status:** Superseded by [0009](0009-platform-tiers-and-os-crates.md)
- **Date:** 2026-08-18
- **Supersedes:** nothing. **Superseded by:** 0009 (2026-12-09)

## Context

qshelf had no CI at all until 0.2.3. Adding it forced a question the repo had
answered only in prose: which platforms is this tool *for*?

The existing claim lived in one README sentence — "Supported platform: Linux.
Other Unixes compile and fall back to a documented, non-atomic no-replace path;
they are untested." Windows was not mentioned at all, which reads as an
oversight rather than a decision. Meanwhile the source settles it accidentally:
nine modules `use std::os::unix::…` with **zero `cfg` guards** between them, so
the crate does not type-check on Windows and never has.

The deeper issue is that qshelf is not an ordinary CLI where a port is a
portability chore. Its guarantees *are* kernel primitives:

| guarantee | the primitive it rests on |
|---|---|
| a move that cannot clobber an existing item | `renameat2(RENAME_NOREPLACE)` |
| a target that cannot be swapped for a symlink mid-validation | `O_NOFOLLOW` |
| a vault no other user can read | `0700` / `0600` modes |
| identity that survives a rename | `(dev, inode)` from `MetadataExt` |
| an atomic move preserving bytes, mtime and permissions | `rename(2)` |

Windows has partial analogues (`MoveFileEx` without `REPLACE_EXISTING`,
`FILE_FLAG_OPEN_REPARSE_POINT`, the file index from
`GetFileInformationByHandle`) and no clean equivalent for others — most
importantly, "private to one user" becomes an ACL problem rather than three
octal digits, and ACL inheritance can hand a quarantined secret to a group the
operator never considered.

## Decision

**Windows is explicitly unsupported, this is recorded as a design decision, and
CI asserts it rather than trusting the sentence.**

The `windows-platform-claim` job in `.github/workflows/ci.yml` runs on
`windows-latest` and passes **only when the build fails**, and only when it
fails *for the documented reason* (`std::os::unix` unresolved). A separate step
requires the README to still carry the phrase `Windows is not supported`.

CI covers **Linux** (the supported platform) and **macOS** (which until now
exercised the "other Unixes" fallback claim exactly never).

## Alternatives rejected

1. **Port qshelf to Windows.** Rejected for this release, not forever. The work
   is not the syntax — it is deciding what "private vault" means under ACLs and
   what a no-replace move means without `renameat2`. Shipping a Windows binary
   before answering those would put a weaker guarantee behind an identical
   command name, which is precisely the failure mode this tool exists to
   prevent. A port is a task with its own ADR, not a CI matrix entry.
2. **Add a Windows job and let it fail.** A permanently red gate teaches
   everyone to ignore the dashboard, and a red CI is indistinguishable from a
   real regression.
3. **Add a Windows job with `continue-on-error: true`.** Worse than nothing: it
   renders green while proving nothing, which is quality theater.
4. **Omit Windows from CI entirely and say so in the README.** The honest
   minimum, and the obvious choice — rejected because a prose claim nobody
   executes is exactly the class of defect the 0.2.1 round was spent removing
   ("claims that were in the documents but not in the bytes"). It would also
   stay silent on the two moments a human most needs to look: when a
   dependency change makes the crate accidentally half-compile on Windows, and
   when someone lands a real port.

## Consequences

- The platform claim is now **executable**. It goes red the day it stops being
  true in either direction, which is when it should.
- A future porter gets a built-in checklist: the job tells them exactly what
  must change (the code, this ADR, the README paragraph, and the job itself).
- CI spends one Windows runner per run on a build that is meant to fail. That
  is a genuine cost — a minute or two of a runner nobody watches — accepted
  because the alternative is an unverified sentence.
- The job is deliberately strict about *why* the build fails. An unexpected
  failure reason (a broken dependency, a runner image change) would otherwise
  hide behind the expected one and the gate would keep reporting green while
  measuring nothing.
- macOS moves from "untested by anyone" to "tested every push". Its first runs
  may legitimately go red; that is new information about a claim the README has
  been making since v0.1.0, not a regression introduced by this ADR.
