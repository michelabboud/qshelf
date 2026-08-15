# 0003 — Two dependencies, and a hand-rolled UTC formatter

- **Status:** Accepted
- **Date:** 2026-08-15
- **Deciders:** Michel (owner), implementing lane
- **Evidence:** `docs/reports/0001-dependency-vetting.md`

## Context

`qshelf` is small, safety-critical, and expected to be installed on every
machine in the fleet and to keep building years from now. Every dependency is
something that can break a build on a box where a file needs rescuing today.

Four capabilities looked, at first glance, like they needed crates:

1. argument parsing,
2. SHA-256,
3. advisory file locking for `INDEX.md`,
4. UTC timestamps for manifests and item names.

## Decision

**Take two crates, pinned: `clap 4.6.6` (with `derive`) and `sha2 0.11.0`.**

Both were vetted on 2026-08-15 against crates.io, the RustSec advisory
database, and their repositories — current stable, actively maintained, no open
advisories (`sha2`'s only advisory ever, RUSTSEC-2021-0100, affected a yanked
0.9.7 and was fixed in 2021). Full findings and the alternatives weighed —
`pico-args`, `lexopt`, `argh`, `bpaf`, hand-rolled parsing; `ring`, `openssl`,
`blake3`, hand-rolled SHA-256 — are in the vetting report.

**Take nothing for locking, TTY detection, or timestamps.**

- **Locking:** `std::fs::File::lock()` / `try_lock()` / `unlock()` are stable as
  of Rust **1.89.0** and map to `flock` on Unix. That sets the crate's MSRV and
  removes `fs2`/`fslock`/`nix` from the tree entirely.
- **TTY detection:** `std::io::IsTerminal`, stable since 1.70.
- **mtime preservation** in the copy fallback: `File::set_times`, stable
  since 1.75.
- **Timestamps:** hand-rolled, in `src/timefmt.rs`, using Hinnant's
  days-from-civil algorithm.

**No error-handling crate.** The brief allowed one. `src/error.rs` instead
defines a four-variant enum with a hand-written `Display`, because refusals are
domain objects here rather than opaque context strings: each carries the `Law`
it enforces, and each maps to a specific exit code (2 refusal, 3 integrity).
`anyhow`'s string-context model would have flattened exactly the distinction the
tool exists to make, and `thiserror` would have saved perhaps forty lines of
`Display` on a type this small.

## Alternatives rejected

**`chrono` / `time` / `jiff` for dates.** This was the closest call, and the
argument against hand-rolling is real: a wrong date in a manifest is an
audit-trail defect, and reuse is normally the safer instinct.

It was rejected for this specific, narrow scope — formatting a UTC instant, no
parsing, no local time, no DST, no calendar arithmetic — where the algorithm is
about thirty lines that have been public and exhaustively verified for decades.
`time 0.3` pulls four crates for the privilege; `jiff` is leaner on Unix but is
still a dependency taken for `format!`. The mitigation is tests, not
confidence: `src/timefmt.rs` checks twelve fixed vectors cross-checked against
`date -u` (epoch, both 1970 boundaries, 2000 and 1900 century rules, three leap
days, the 32-bit rollover, and two pre-epoch instants) plus a property test
walking four thousand consecutive days and asserting each is in range and
strictly after the last.

**The line this ADR draws:** the moment `qshelf` needs to *parse* a date, show
local time, or do calendar arithmetic, this decision is superseded and the
answer is `jiff` — not a bigger `timefmt.rs`. Hand-rolling is justified by the
scope, and it expires with the scope.

**`tempfile` as a dev-dependency.** Rejected because the tests could not use it
as intended anyway: `qshelf put` refuses `/tmp` by law, so a harness built on
the conventional temp directory could not exercise the happy path. The harness
puts its bases under `/dev/shm` instead, which additionally makes a *real*
cross-device `EXDEV` test possible — `/dev/shm` and the repository are on
different filesystems.

## Consequences

- `cargo tree` is about a dozen crates deep, most of it the ordinary
  `syn`/`quote`/`proc-macro2` macro toolchain that `clap`'s derive needs.
- MSRV is 1.89, declared in `Cargo.toml`. This is a real constraint: a machine
  with an older toolchain cannot build `qshelf` and must use the hand procedure.
- `timefmt.rs` is code we own and must maintain. It is ~90 lines including
  documentation, with ~60 lines of tests against it.
- Dependency health must be re-checked at each release (`cargo audit` in the
  phase chain), and the vetting report updated rather than replaced.
