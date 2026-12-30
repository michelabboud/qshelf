# Progress

**Resumed, 2026-12-09:** the macOS pause (2026-10-03, Michel: "pause the macos version for now") was lifted at Michel's word in the 2026-12-09 backlog approval ("all approved please go ahead"). [Report 0006](docs/reports/0006-macos-concurrency-open-finding.md) is resolved: lead 1 confirmed in CI logs and fixed in the harness, lead 2 refuted by the lanes passing, and the follow-on platform assumptions (temp_dir-as-/tmp, non-UTF-8 creation, /var canonicalization, the `mode_t` compile) fixed as measured. The macOS CI jobs are green, debug and release.

**Current version** 0.5.10 (2026-12-30). See [catalog identities](docs/adr/0017-catalog-identity.md) and [platform metadata](docs/adr/0018-platform-metadata.md).

**Previous:** 0.5.9 (2026-12-29) covers opaque mounts, manual recovery inventories and directory flush regression tests. See ADRs 0015 and 0016.

**Previous:** 0.5.8 (2026-12-29) addresses Rust 1.101 lint failures in CI run 52496122465.

**Previous:** 0.5.7 (2026-12-29) adds reviewed retention batches through close. See ADR 0014.

**Previous:** 0.5.6 (2026-12-11) · **Status:** committed and pushed to `main`
(tag `checkpoint/0.5.6`), published on crates.io with its three platform crates.
0.5.6 makes the crates publishable and rewrites the README for crates.io
(plain lists, absolute links). Previous: **0.5.5** redesigns `--help` as a grouped long page
(agents first, exit codes last) and caps every help surface at 80 columns
via clap `wrap_help` (report 0010). Previous: **0.5.4** restores the banner
in `--help`. Previous: **0.5.3** makes
`--help` a compact 80-column reference page with detail moved to each verb's
help. Previous: **0.5.2** puts
`--llm-guide` first on the front door and at the top of `--help`, with an
Examples section. Previous: **0.5.1 released**
(tag `v0.5.1`, artifacts and SHA256SUMS published).
0.5.1 is the review release for 0.5.0: four Opus 5.5 reviewers (core, Unix,
Windows, commands) found one Windows blocker (payload access) and data-safety
issues on cross-filesystem moves; every finding is fixed with a test, built by
three hexe-orc lanes (Opus 5.5, Claude API) and integrated by foxymai. CI green
on Ubuntu, macOS and Windows, debug and release (Windows 313 tests). See CHANGELOG.
Previous: **0.5.0 released** (2026-12-09) — doctor, the FAT vault law, payload
modes, incremental reindex, `qshelf man`, release install scripts. Previous: **0.4.1 released and
tagged `v0.4.1`** (Linux x86_64, macOS arm64 + x86_64, and Windows x86_64
artifacts on the GitHub release; the earlier v0.4.0 tag's release run
failed a flaky Windows race test and was never published — 0.4.1
supersedes it). 0.4.0 adds `status --disk`,
`review --state held`, `qshelf completions` (clap_complete, report 0007),
`qshelf db` (verified SQLite/PostgreSQL copies into `db/`), and **Windows
support**: per-OS crates (`qshelf-os-api`/`-unix`/`-windows`), a platform
facade, DACL owner-only vaults, and a WindowsClaim no-replace tier
(ADR 0009 supersedes 0007; report 0008 vets `windows-sys`). CI now runs
the full suite on Linux, macOS and Windows, and the release adds an
x86_64 Windows zip. Last release: 0.3.8, tagged `v0.3.8` (Linux + macOS
arm64 artifacts).
0.3.8 fixes the macOS compile of the
Q4 fallback. 0.3.7 fixes status's endless-STALE
wording for unreadable manifests. 0.3.6 is the Q4 dirfd upgrade (ADR
0008). 0.3.5 adds `qshelf review`. 0.3.4 adds
`qshelf query` and
`qshelf report`, and fixes the manifest parser never reading its own
`task`/`system` line (every ledger row had both empty). 0.3.3 added
`restore --dry-run`, `--json`, and the L6 iterative walks, and resumed
the macOS work: report 0006 lead 1 confirmed in CI logs and fixed in the
harness. A release tag waits on a fully green CI run, macOS included.
Last release: 0.3.1, tagged `v0.3.1`. 0.3.1 put the banner on `--help` and wrote the macOS finding down.
0.3.0 is the release under it: dressed, and under CI. The CI added in 0.2.3 found two real test
defects on its very first push — a scheduler-dependent race in the warning
channel's test double, and a movefs assertion that hardcoded Linux — both fixed
in 0.3.0, which also gives the tool its front door and coloured help. Four rounds, each gated by two
independent instruments — one reading, one executing. Round 4 closed a blocker
both found, and two claims that were in the documents but not in the bytes.

0.2.3 is the release-hygiene round. `Cargo.toml` had never been bumped for
0.2.2, so every binary installed since then reported itself as `0.2.1` — in a
tool whose output is an audit trail, that contaminated the `by:` line of every
manifest it wrote. Nothing was watching, so the fix is not only the bump:
`.github/workflows/ci.yml` now gates `VERSION`, `Cargo.toml` and the git tag
against each other, and gates the changelog for a top-of-file entry with a link
reference. The class of defect is closed, not the instance.

CI runs fmt, clippy (`-D warnings`), the full suite in debug **and** release,
an MSRV job that reads `rust-version` from the manifest rather than hardcoding
it, `cargo audit`, and — per [ADR 0007](docs/adr/0007-windows-is-out-of-scope-and-ci-proves-it.md)
— a Windows job that passes only while the build correctly *fails* there.
macOS is now exercised on every push; the README has claimed since v0.1.0 that
other Unixes fall back to a non-atomic no-replace path, and nothing had ever
tested it.

## Where it stands

`qshelf` does the file half of `~/.claude/QUARANTINE.md` end to end: validate,
move, record, list, restore, hold, close, status. Every verb has tests for its
happy path and its refusals; the cross-filesystem fallback, the ledger lock and
the same-item race are tested against real filesystems and real concurrent
processes rather than mocks.

v0.2.0 added Michel's fourth verb — **warn**, the tool announcing itself,
outbound only and structurally incapable of carrying anything back — and a
**derived** SQLite index that no verb reads to make a decision and that
`qshelf reindex` rebuilds from the markdown. Both debts from v0.1.0's close-out
are paid, and paying the second one turned up two real concurrency defects that
only a multi-process test could reach.

| area | state |
|---|---|
| `put` (files) | done |
| `put` (directory trees, `--dir`) | done |
| `list`, `status`, `laws` | done |
| `restore` (incl. `--to`, integrity verification) | done |
| `hold`, `close`, approval enforcement | done |
| `EXDEV` copy-verify fallback | done, tested on a real cross-device pair |
| Concurrent ledger writes | done, tested with 8 racing processes |
| Hostile file names (newline, tab, pipe, spaces) | done, escaped and round-tripped |
| Non-UTF-8 names | refused with a law; hand procedure still applies |
| WARN channel (stderr, always) | done |
| WARN channel (telefox backend) | integration complete, **inert** — telefox has no CLI yet (report 0003) |
| `~/.quarantine/config.toml` | done, strict TOML subset that refuses what it cannot parse |
| Derived SQLite ledger + `reindex` | done, rebuild-identity proven by test |
| Same-item race explanations | done, 6 processes, 20 repeats |
| No-replace via `renameat2(RENAME_NOREPLACE)` | done, with a reported fallback |
| Source identity pinned through the destructive step | done |
| Vault-root safety (sentinel, /tmp, repo) | done, with a legacy upgrade path |
| Config degrades, never blocks a verb | done (ADR 0006) |
| Warn timeout | done, default 10s, configurable, and it covers the stdin write |
| Vault adoption by type and content | done, sentinel parsed and versioned |
| Staging ownership | done, created not guessed |
| Threat model | written (ARCHITECTURE) — the triage line for every finding |
| Database flows (`QUARANTINE.md` §3) | **not started** — deliberate, see ADR 0001 |

## Verification

Gates run on 0.2.1 at release, all clean: `cargo fmt --check`, `cargo clippy
--all-targets -- -D warnings`, `cargo test` (**191 tests**, 15 binaries),
`cargo audit` (60 crates). Round-3 and ledger suites repeated 10× each.

**Round 4 (release) closed the last blocker both instruments found** — a test
hook that shipped as an unconditional arbitrary-path truncating write, measured
destroying an unrelated file while the command exited 0 — plus two claims that
lived in the documents and not in the bytes: the per-directory `EXDEV` fsync
(added in round 2, silently removed by round 2's own rewrite, documented by
both rounds) and the `renameat`-relative destructive step in the threat model.
The first is now implemented; the second is now described as the deferral it
actually is.

**Round 3 adopted a law worth keeping: every fix ships with a test proven RED
against the pre-fix code.** It exists because two of round 2's defects were
sitting behind tests that passed — a test proving a check is *called* passes
whether or not the check *works*. `tests/round3.rs` carries one test per
finding and every one of them was watched to fail first.

An honesty correction from that round, recorded rather than quietly fixed: the
round-2 CHANGELOG claimed the `put` cleanup order had been inverted so
provenance dies last. It had not — the patch silently no-opped and the claim
shipped anyway. Both verify instruments caught it. It is fixed now, and the
struck-through claim is left in the CHANGELOG.

**v0.2.0 was reviewed by two independent instruments and both returned FIX
ROUND** — 5 critical findings from reading, 3 measured blockers from executing.
All 14 deduped items are fixed in v0.2.1, each with a regression test in
`tests/fix_round.rs` that passes hostile input rather than asserting a check
was called. The CHANGELOG lists every one.

Previously, on 0.2.0: `cargo test` (141 tests).

Previously, on 0.1.0: `cargo fmt --check`, `cargo clippy
--all-targets -- -D warnings`, `cargo test`, `cargo audit`. **98 tests** — 48
unit tests beside the code, 50 integration tests across seven binaries driving
the real binary in real temp vaults.

The tree also went through an adversarial safety review whose brief was to find
ways it could lose or corrupt data. Twelve findings were fixed and pinned with
regression tests (`tests/review_regressions.rs`); the CHANGELOG lists each. Two
were accepted as designed and documented rather than changed.

## Next, in rough priority order

The macOS version is paused (report 0006). It is not on this list.

None of the items below is committed work — it is the list of things that would earn a
next version, for Michel to pick from.

1. **Fill in the telefox `args` template** once telefox grows a CLI. No qshelf
   change is needed — write the template into `config.toml` and append the
   captured `--help` to `docs/reports/0003-telefox-fixture.md`.
   **Re-checked 2026-12-09: still blocked upstream.** telefox has no
   warn-sender binary (the facade crate is library-only; only
   telefox-selftest has a `main`). Nothing to capture yet.
2. ~~**`qshelf review`**~~ — **done in 0.3.5** (stdin-driven walk; restore,
   hold, leave, quit; no delete answer).
3. ~~**`qshelf query`**~~ — **done in 0.3.4** (by system, task, state,
   outcome, date window; `--json` too).
4. ~~**Close-out report output** — `qshelf report --since <date>`~~ —
   **done in 0.3.4**, from the manifests so it cannot drift.
5. ~~**Database flows (§3)**~~ — **done in 0.4.0** (approved 2026-12-09
   including the mai PostgreSQL nod; dump-only, never writes): `qshelf db`
   for SQLite online-backup and `pg_dump` copies into `db/`, verified in
   staging before publish, source untouched.
6. ~~**Vault size accounting and reporting**~~ — **done in 0.4.0**
   (`status --disk`, top-20 breakdown).
7. ~~**`--json`** on `list` and `status`~~ — **done in 0.3.3.**
8. ~~**A `restore --dry-run`**~~ — **done in 0.3.3.**
9. ~~**The Q4 dirfd upgrade**~~ — **done in 0.3.6** (ADR 0008): destructive
   steps are `renameat`/`unlinkat`-relative to held parents, with an
   iterative fd-relative tree removal. The terminal name lookup inside the
   held directory is the stated remainder.
10. ~~**L6:** `movefs::copy_tree` and `hash::disk_size` recursive~~ —
    **done in 0.3.3**, each with a small-stack deep-tree test that aborts
    the recursive form.

## History

- **2026-08-15** — v0.2.1 released: four rounds, eight instrument passes.
- **2026-08-15** — v0.2.0: warn, config, the derived ledger, `reindex`, and the
  two debts from v0.1.0's close-out paid. Untagged pending external review.
- **2026-08-15** — repository born; v0.1.0 designed, implemented, tested,
  documented, tagged, and installed. Same day as the `.env` deletion incident
  in `visual-forge-mcp` that motivated it, and the day Michel calibrated Rule
  32 to "in doubt, quarantine".

## 2026-12-29 qualification

The Linux workspace passed 357 tests under Rust 1.101 with strict Clippy.
Two independent reviewers examined the filesystem and inventory changes.
Reindex now retires the stale ordinary key on transition to manual inventory.
Regression coverage checks both directions and invalidation when notes change.
Platform qualification runs in the repository CI matrix.
