# Dependency vetting — qshelf v0.1.0

**Vetted:** 2026-08-15 · **Toolchain:** Rust 1.95, edition 2024, Linux ·
**Decision recorded in:** [ADR 0003](../adr/0003-two-dependencies-and-hand-rolled-utc.md)

Every version number and advisory statement below was fetched live during the
vetting (crates.io REST API, docs.rs, raw `Cargo.toml` at the release tag,
GitHub REST API, and the RustSec advisory database). Nothing here is from
memory. Re-check at each release; update this report rather than replacing it.

## Summary

| Crate | Pinned | Why it won |
|---|---|---|
| `clap` | `4.6.6`, features `["derive"]` | The standard Rust CLI parser; no RustSec advisory has ever been filed against it; actively maintained; its mature help/validation machinery is exactly what a tool whose argument surface must not be misread wants. |
| `sha2` | `0.11.0` | RustCrypto's pure-Rust SHA-256; four transitive crates; one historical advisory, fixed in 2021 on a yanked release; interoperable with `sha256sum`, which a hand-rolled or BLAKE3 hash would not be. |

```toml
[dependencies]
clap = { version = "4.6.6", features = ["derive"] }
sha2 = "0.11.0"
```

## clap 4.6.6

**Version and MSRV.** Latest stable on crates.io, released 2026-08-06.
`rust-version = "1.85"` at tag `v4.6.6`, comfortably below our 1.89 floor.
Release cadence is several per month (4.6.0 in March through 4.6.6 in August).

**Health.** Maintained by the `clap-rs` organisation. The repository had 16,634
stars, 444 open issues, and was last pushed 2026-08-12 — three days before this
vetting. Over a billion lifetime downloads; recent releases pull tens of
millions each. The open-issue count is proportionate to a crate of this size
and shows no sign of abandonment given the push cadence.

**Security.** No advisory directory exists for `clap` in the RustSec
advisory-db at all (`crates/clap` returns 404), confirming zero advisories past
or present. An old advisory-db discussion referencing clap concerns a
transitive YAML dependency in the clap 2.x era, which 4.x does not pull.

**Footprint** (features `["derive"]`, plus clap's defaults). `clap_builder`
(pinned `=4.6.6`) and `clap_derive` (`=4.6.4`); below them `clap_lex`,
`anstyle`, `anstream`, `strsim`, `terminal_size`, `unicode-width`, and the
usual `proc-macro2`/`quote`/`syn`/`heck` macro toolchain. No C dependencies.

**Alternatives rejected.**

- **`pico-args`** — tiny and zero-dep, but no derive, no generated help, and no
  built-in required/conflicting-argument validation. Hand-rolling that
  validation for a tool that moves files reintroduces exactly the "subtly
  wrong" surface we are trying to remove.
- **`lexopt`** — a deliberately low-level building block; same validation gap,
  no derive ergonomics for a seven-verb CLI.
- **`argh`** — lean and derive-based, but a smaller community, a less flexible
  subcommand model, and weaker `--help` rendering. Help quality is a safety
  feature here: a misread flag is how a wrong path gets quarantined.
- **`bpaf`** — genuinely competitive on design and size, but a far smaller
  install base. For a tool meant to survive years, clap's larger audit surface
  outweighs bpaf's marginally smaller footprint.
- **Hand-rolled `std::env::args()`** — rejected outright. Short/long flag
  ambiguity, `--`, combined shorts, and `OsString` edge cases are precisely the
  kind of thing that looks finished and is not.

## sha2 0.11.0

**Version and MSRV.** Latest stable, released 2026-03-25, after five release
candidates spanning 2025-05 to 2026-02 — an unusually long hardening cycle,
which is a good sign for a cryptographic primitive. `rust-version = "1.85"` at
tag `sha2-v0.11.0`.

**Health.** RustCrypto organisation (Tony Arcieri, Artyom Pavlov, and the org).
`RustCrypto/hashes` had 2,254 stars, 33 open issues, last pushed 2026-08-11.
840M lifetime downloads. A low issue count relative to adoption, for a small
focused crate, is the shape you want.

**Security.** One advisory in history: **RUSTSEC-2021-0100**, miscomputed
results in the AVX2 backend, affecting only the yanked `0.9.7` and fixed in
`0.9.8` in 2021 (CVE-2021-45696). Our pin is five years and a major version
past it. No advisories against the 0.11.x line.

**Footprint.** `digest 0.11`, `cfg-if`, `cpufeatures` (x86/aarch64 only, for
runtime feature detection), and `crypto-common` beneath `digest`. No C, no FFI,
no proc-macros. One of the leanest hash footprints available.

**Alternatives rejected.**

- **`ring`** — hand-written assembly and BoringSSL-derived C, an awkward
  licence mix, and a much larger audit surface than "hash a file" needs.
- **`openssl`** — links the system OpenSSL, adding a C dependency and
  version-skew risk across machines. Directly at odds with "must build
  anywhere, for years".
- **`blake3`** — faster, but it is not SHA-256. `qshelf`'s hashes are meant to
  be checkable against a plain `sha256sum` by a human recovering a file without
  the tool. Interoperability is the requirement; speed is not.
- **Hand-rolled SHA-256** — rejected. RUSTSEC-2021-0100 is itself the argument:
  a subtle backend bug slipped past expert maintainers, and a first-party
  implementation would get a fraction of that scrutiny. For a tool whose job is
  proving bytes were not corrupted, the hash is the last place to economise.

## Deliberate non-dependencies

**Advisory file locking — `std::fs::File::lock()`.** Confirmed stable,
stabilised in **Rust 1.89.0** (`#[stable(feature = "file_lock", since =
"1.89.0")]`, rust-lang/rust#136794). Maps to `flock` on Unix, `LockFileEx` on
Windows. No `fs2`, `fslock`, or `nix` needed. The standard `flock` caveats
apply and are design constraints rather than reasons to take a crate: the lock
is advisory (a process that never calls `lock()` can still write), and `flock`
semantics over NFS are unreliable — the vault is a local directory by law
(`QUARANTINE.md` §1 law 4), which keeps us out of that case.

**TTY detection — `std::io::IsTerminal`.** Stable since 1.70. No `atty`, no
`is-terminal`.

**mtime preservation — `File::set_times`.** Stable since 1.75; used in the
`EXDEV` copy path so a copied file keeps its original timestamps.

**Date/time — hand-rolled.** See ADR 0003 for the full argument. Summary of the
honest trade-off as reported by the vetting: for pure UTC formatting the
days-from-civil algorithm is small and long-verified, and the risk is bounded;
the risk that matters is *scope creep*, because the moment local time, DST,
parsing, or calendar arithmetic appears, hand-rolling becomes the wrong call
quickly. For comparison, `jiff 0.2.35` has zero required dependencies on Unix
(reads `/usr/share/zoneinfo`), and `time 0.3.55` pulls `deranged`, `num-conv`,
`powerfmt`, and `time-core`. ADR 0003 records `jiff` as the designated
successor if the scope ever widens.

**`tempfile` in tests — hand-rolled harness.** The honest cost, as reported: a
hand-rolled harness must clean up via `Drop` rather than end-of-function code so
a panicking test still tidies, and must avoid predictable-name races. Both are
handled (`Drop` impl, PID-suffixed names, and a marker string that must appear
in any path the harness will remove). The deciding factor was not the cost but
the constraint: `qshelf put` refuses `/tmp`, so a `tempfile`-based harness could
not have tested the happy path at all.

## Verdict

Two dependencies, both current, both healthy, neither carrying an open
advisory. Everything else comes from `std`. Re-run this vetting — and
`cargo audit` — at each release.
