# Dependency vetting — clap_complete (qshelf 0.4.0)

- **Date:** 2026-12-09 · **Crates:** `clap_complete 4.6.12` (pinned; MSRV
  line in `Cargo.toml`)
- **Verdict:** **Adopt.** Same project family as the already-vetted `clap`,
  pure code generation over the same `Command` tree, no new maintainer
  surface in practice.

## Why

`qshelf completions <SHELL>` prints a static completion script generated
from the clap definition. Generating from the definition — rather than
hand-writing shell — means completions cannot drift from the CLI they
describe; a stale hand-written script completing verbs that no longer exist
is worse than none.

## Checks (live, 2026-12-09)

| Check | Result |
| --- | --- |
| Mechanism | `clap_complete::generate(shell, &mut cmd, "qshelf", out)` — walks the `clap::Command` already built for parsing and writes shell text. No runtime behaviour is added to any existing verb. |
| Downloads (90-day window, crates.io API) | 43,226,890 recent; 154,974,863 all-time; first published 2021-12-31, updated 2026-11-16. |
| License | `MIT OR Apache-2.0` (verified via `cargo info clap_complete`). |
| UB-freedom | One `unsafe` block in the whole crate: `env::remove_var` in the *dynamic* completion env path (`src/env/mod.rs`), which qshelf does not enable (default features only; we call `generate`, never the env completer). Static generation is pure string building over the command tree. Adopted as UB-free for the surface we use, per the recorded exception shape in report 0001. |
| Maintainer | clap-rs/clap — the same repository and maintainers as the already-vetted `clap` (report 0001). No new trust party. |
| MSRV | Declares `rust-version 1.85`, below qshelf's 1.89 floor. |

## Pin and re-check

- `clap_complete = "4.6.12"` — caret within 4.6.x against `clap 4.6` (the
  generator must match the parser's major-minor line).
- Re-check at each release; update this report rather than replacing it.
