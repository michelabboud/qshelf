# 0006 — macOS: the concurrency suite refuses. Resolved.

- **Date:** 2026-08-18 · **Status:** RESOLVED 2026-12-09. Paused 2026-10-03 at
  Michel's word; resumed 2026-12-09 at Michel's word ("all approved please
  go ahead"). Lead 1 confirmed and fixed; lead 2 refuted by the lanes
  passing on macOS CI. The macOS jobs are green, debug and release.
- **Found by:** the CI added in 0.2.3, on its first two pushes
- **Affects:** macOS only. Linux is unaffected and fully green.

## Resolved (2026-12-09)

**Lead 1 was the cause, exactly as suspected.** With lane stderr piped (the
diagnostic this report prescribed), the macOS log named
`vault-root-in-repo`: no `/dev/shm`, harness fallback `target/it/…` inside
the checkout, tool correctly refusing its own test vaults. Fix:
`ram_base()` falls back to the OS temp directory where it escapes both the
`/tmp` law and the repo (macOS `$TMPDIR` qualifies; Linux `/tmp` does not,
and is rejected there).

**Lead 2 did not materialise.** Both concurrency tests pass on macOS once
the vaults exist — the claim-and-verify fallback holds under the racing
lanes, whose destinations never collide (atomic `mkdir` allocates distinct
item directories). The `MUST be refused` rows in "What would settle it"
below were therefore never reached; the lanes themselves are the refutation.

Follow-on platform assumptions surfaced one per CI round and were fixed as
measured: `temp_dir()` is not `/tmp` on macOS (four tmp-law tests now use
literal `/tmp`); macOS filesystems cannot create invalid-UTF-8 names
(three creation tests gated to Linux, debts precedent); the restore
landing-path assertion compared unresolved `/var/...` against the resolved
`/private/var/...` print (now canonical-to-canonical); the real-device
EXDEV test panics by design on single-filesystem machines (gated to Linux,
forced variant covers macOS); and the Q4 `openat` mode passed as `mode_t`
(`u16` on macOS, E0617 — now a `u32`).

## Paused

On 2026-10-03 Michel said: "pause the macos version for now."

The finding stays as measured below. Nothing in it is withdrawn, fixed, or hidden.

- No chase of the two leads, no change to what the macOS job runs, no removal of macOS from CI.
- The three options further down stay the menu for the day this resumes.
- `main` stays knowingly red on macOS only. Restricting that job to the lib suite was the move this report refused, and a pause is not that move.
- Linux work is not gated on this finding.

## What is measured

`.github/workflows/ci.yml` runs the suite on `ubuntu-latest` and
`macos-latest`, debug and release. After the 0.3.0 fixes:

| suite | ubuntu | macos |
|---|---|---|
| lib (unit) | 90/90 ✅ | **90/90 ✅** |
| `tests/concurrency.rs` | ✅ | **2 failed** |
| every other integration suite | ✅ | ✅ |

The two failures, identically in debug and release:

```
concurrent_status_updates_do_not_lose_rows
  tests/concurrency.rs:96 — assertion `left == right` failed:
  expected success, got 2      left: 2   right: 0

concurrent_puts_produce_distinct_items_and_intact_ledger_rows
  tests/concurrency.rs:48 — lane 0 failed:      (empty stderr)
```

**Exit code 2 is a refusal**, not a crash — the child `qshelf` decided not to
act and cited a law. So this is not a corruption or a panic: under concurrency
on macOS, `put` declines. The vault is not at risk; the tool is being *more*
conservative than expected, which is the correct direction to fail in.

## What is NOT yet known

Why. Two leads, neither confirmed — **stated as leads deliberately, because the
finder has no macOS box and a conclusion reached by reading is weaker than one
reached by probing**:

1. **The harness has no `/dev/shm` on macOS.** `tests/common/mod.rs` puts its
   base directory on `/dev/shm` — RAM-backed, and a genuinely different
   filesystem from the repo, which is what makes the EXDEV test real — and
   falls back to `target/` where it is absent. macOS has no `/dev/shm`, so
   every macOS run takes the fallback, which no one has ever exercised under
   concurrent lanes. If the fallback puts the vault and the workspace on the
   *same* device where the test expects otherwise, or lands somewhere the
   validation refuses, that alone would produce a refusal.
2. **The no-replace method differs.** `renameat2(RENAME_NOREPLACE)` is
   `#[cfg(target_os = "linux")]`; macOS takes the claim-and-verify fallback,
   which is **not atomic** by design and documented as such. Concurrency is
   precisely where a non-atomic no-replace would start refusing: two lanes
   racing for the same destination, one of them correctly declining. If this is
   the cause, the *code is behaving as documented* and the *test* encodes an
   atomicity assumption only Linux satisfies — the same shape as the
   `same_filesystem_moves_are_renames` defect fixed in 0.3.0.

Lead 2 would mean the suite is asserting a Linux-only guarantee. Lead 1 would
mean the harness is misplacing its files. They are distinguishable in one macOS
run that prints the refusal's law and the chosen base directory — the refusal
text is already emitted, and CI currently discards child stderr.

## Why this is left open rather than guessed at

The obvious move — restrict the macOS job to the lib suite so the dashboard
goes green — would convert a real finding into a comfortable one. The README
has claimed since v0.1.0 that "other Unixes compile and fall back to a
documented, non-atomic no-replace path; they are untested". CI has now
converted *untested* into **measured, and not working under concurrency**. That
is worth more than a green tick.

## The decision, when this resumes

1. **Chase it** — one CI round that surfaces the refusal's law and the resolved
   base directory, which almost certainly names the cause outright. Cheap, and
   it either fixes a test or reveals a genuine macOS behaviour gap.
2. **Tier macOS explicitly** — run only the lib suite there, with the
   limitation stated in the README and this report linked, and supersede
   [ADR 0007](../adr/0007-windows-is-out-of-scope-and-ci-proves-it.md) to record
   a three-tier platform policy (Linux supported · macOS partial · Windows out).
3. **Drop macOS from CI** and revert the README to the honest "untested" — the
   status quo ante, having learned something real.

Recommended: **1**, then decide between 2 and 3 with the answer in hand. The
run is nearly free and the ambiguity above is what makes 2 and 3 hard to choose
between.

## Meanwhile

`main` is **red on macOS only**, deliberately and with a known cause. That stays
true while the pause is in force. Linux — the supported platform — is green on
every job, as is the Windows platform claim.
