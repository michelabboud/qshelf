# Dependency vetting — clap_mangen + roff (qshelf 0.5.0)

- **Date:** 2026-12-09 · **Crates:** `clap_mangen 0.3.4`, `roff 1.1.1`
  (both pinned; MSRV line in `Cargo.toml`)
- **Verdict:** **Adopt.** Same project family as the already-vetted `clap`
  and `clap_complete` (reports 0001, 0007); generation only, no runtime
  behaviour added to any verb.

## Why

`qshelf man <DIR>` writes the man pages (`qshelf.1`, one per verb) from
the clap definition, the same way `qshelf completions` generates shell
completions. Generating from the definition means the pages cannot drift
from the parser; hand-written roff would be wrong within one release.

## Checks (live, 2026-12-09)

| Check | Result |
| --- | --- |
| Mechanism | `clap_mangen::Man::new(cmd)` walks the `clap::Command` already built for parsing and renders roff through `roff`. `qshelf` calls it only inside the `man` verb, before any vault is opened. |
| Downloads (90-day window, crates.io API) | `clap_mangen`: 6,381,669 recent; first published 2022-02-08, updated 2026-11-16. `roff`: 6,709,023 recent; first published 2018-05-28, updated 2026-03-28. |
| License | Both `MIT OR Apache-2.0` (verified via `cargo info`). |
| UB-freedom | `clap_mangen` declares `#![forbid(unsafe_code)]`; `roff` contains no `unsafe` in its source tree. Both are pure string building over the command tree. |
| Maintainer | `clap_mangen` — clap-rs/clap, the same repository as the already-vetted `clap` (report 0001). `roff` — rust-cli/roff-rs, the roff writer clap_mangen itself builds on; no new trust party beyond the generator's own dependency, recorded here. |
| MSRV | Both declare `rust-version 1.85`, below qshelf's 1.89 floor. |
| Surface | The only new transitive crate is `roff`. `clap` was already vetted and already a dependency. |

## Pin and re-check

- `clap_mangen = "0.3.4"` — caret within 0.3.x against `clap 4.6` (the
  generator must match the parser's major-minor line, as in report 0007).
- Re-check at each release; update this report rather than replacing it.
