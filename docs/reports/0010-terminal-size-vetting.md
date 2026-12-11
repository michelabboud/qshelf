# Dependency vetting — terminal_size via clap `wrap_help` (qshelf 0.5.5)

- **Date:** 2026-12-10 · **Crates:** `terminal_size 0.4.4` and its Unix
  backend `rustix 1.1.6`, pulled in only by enabling clap's `wrap_help`
  feature on the already-vetted `clap 4.6` (report 0001). No direct
  dependency is added; `Cargo.toml` gains one feature flag.
- **Verdict:** **Adopt.** Without `wrap_help`, clap joins doc-comment
  paragraphs into single lines and nothing wraps them: `close --help`
  printed a 278-column line and `put --help` a 139-column one. The
  alternatives were hand-wrapping every doc comment (which clap then
  re-joins) or explicit `long_help` strings on every argument. Letting
  the parser wrap its own output is the mechanism that cannot drift.

## Why

Help is a safety surface for this tool: the attestation warning on
`close` and the refusal semantics on `doctor` must be readable in a
terminal, a pipe, and a log. Text that runs off the screen is text
nobody reads.

## Checks (live, 2026-12-10)

| Check | Result |
| --- | --- |
| Mechanism | `clap_builder` calls `terminal_size` to learn the terminal width, caps it at each command's `max_term_width` (80 for qshelf), and wraps help text itself. It runs only while rendering help or errors. No verb behaviour changes. |
| Tree | `cargo tree --invert`: `terminal_size 0.4.4 ← clap_builder 4.6.10 ← clap`; `rustix 1.1.6 ← terminal_size` (Unix only; Windows uses `windows-sys`, already in the tree via report 0008). |
| License | `terminal_size`: MIT OR Apache-2.0. `rustix`: Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT (verified via `cargo info`). |
| Advisories | `cargo audit` against the RustSec database (1,640 advisories, 62 crates in the lock): no vulnerabilities reported, exit 0. CI runs the same audit on every push. |
| Maintainers | `terminal_size`: eminence/terminal-size, the long-standing crate clap itself standardised on. `rustix`: the Bytecode Alliance — the safe-syscall layer under most of the Rust CLI ecosystem. No new trust party beyond clap's own choice. |
| MSRV | `terminal_size` declares `rust-version 1.71`, `rustix` 1.65; both below qshelf's 1.89 floor. |
| Surface used | One size query per help render. qshelf never calls either crate directly; if clap drops the feature, both leave the tree with it. |

## Pin and re-check

- `clap = { version = "4.6.6", features = ["derive", "wrap_help"] }` —
  the resolved `terminal_size`/`rustix` versions float with clap's
  own requirements and are pinned by `Cargo.lock` like everything else.
- Re-check at each release; update this report rather than replacing it.
