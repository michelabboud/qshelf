# Dependency vetting — libc (qshelf v0.2.1)

**Vetted:** 2026-08-15 · **Toolchain:** Rust 1.95, edition 2024, Linux ·
**Taken for:** `renameat2(RENAME_NOREPLACE)` and `O_NOFOLLOW`

Written because a review found the repository claiming every dependency was
vetted while `libc` had arrived without a report. That was true and the claim
was therefore false; this closes it.

| Crate | Pinned | Why it won |
|---|---|---|
| `libc` | `0.2.189` | The only way to reach `renameat2` from Rust, already present in the tree transitively, maintained by the Rust project itself. |

```toml
libc = "0.2.189"
```

## Why it was needed at all

`std::fs::rename` silently replaces its destination. Round 2's finding was that
a claim-then-rename has a window in which anything created at the destination
is destroyed by the verb whose whole purpose is not destroying things. The
kernel has a primitive that closes it — `renameat2(…, RENAME_NOREPLACE)`, which
makes the "is it free?" check and the rename one indivisible operation — and
`std` does not expose it. There is no way to issue it from safe Rust without
either `libc` or hand-written inline assembly per architecture.

`O_NOFOLLOW` for the sentinel creation has the same shape: `std`'s
`OpenOptions` has no flag for it, and `custom_flags` takes a raw `libc`
constant.

## Version and health

- **Latest stable at vetting: `0.2.189`.** Pinned to exactly that.
- **Maintainer: the Rust project itself** (`rust-lang/libc`). It is the crate
  the standard library's own platform layer is built on, and one of the two or
  three most-depended-upon crates in the ecosystem — on the order of a billion
  lifetime downloads.
- **Release cadence:** continuous, tracking platform headers.
- **MSRV:** well below our 1.89 floor; `libc` supports far older toolchains
  than qshelf requires.

## Security

`cargo audit` reports no advisory against `libc 0.2.189` (60 crates scanned,
0 vulnerabilities, run as a release gate). RustSec has historically carried
advisories against `libc` for specific old versions — none apply to the 0.2.x
line at this version.

The honest note about a raw-FFI dependency: the risk is not the crate, it is
the `unsafe` block we write with it. qshelf has exactly one, in
`fsident::renameat2_noreplace`, with a SAFETY comment stating why the pointers
are valid and NUL-terminated, and it is exercised by six unit tests including
one that asserts the primitive is genuinely available on the build machine
(so a silent demotion to the fallback would be caught rather than assumed).

## Footprint

**Zero additional cost.** `libc` was already in the dependency graph
transitively — pulled by `sha2`'s `cpufeatures` and by `libsqlite3-sys` — so
naming it directly adds no crate, no build time, and no new code to the binary.
Making it a direct dependency only makes an existing fact visible in
`Cargo.toml`, which is the honest place for it.

## Alternatives rejected

- **Hand-written `syscall!` inline assembly.** Removes the dependency that is
  already there anyway, in exchange for per-architecture `unsafe` assembly in a
  tool whose whole promise is not losing bytes. Rejected without hesitation.
- **`rustix`** — a well-regarded, more type-safe syscall wrapper that would
  arguably be *better* than raw `libc` here. Rejected only because it would be
  a genuinely new dependency (with its own transitive tree) to replace one
  already present. Worth revisiting if qshelf ever needs a second or third raw
  syscall; at one call site, `libc` plus a SAFETY comment is proportionate.
- **`nix`** — heavier still, same reasoning.
- **Do without `renameat2`** and keep the claim-and-verify fallback as the only
  implementation. This is exactly what happens on non-Linux platforms, and it
  is *sound* — the placeholder is held open and re-verified — but not atomic.
  On the platform qshelf actually runs on, taking the kernel's guarantee when
  it is one `libc` call away is the right trade.

## Portability

`renameat2` is Linux-only. As of v0.2.1 the call is behind
`#[cfg(target_os = "linux")]`, and every other Unix compiles and runs with the
claim-and-verify fallback as its whole implementation. `MoveKind::as_str`
reports which method was used, so an operator on such a platform is told rather
than left to assume atomicity.

**Supported platform, stated rather than implied: Linux.** That is where the
fleet runs, where the vault lives, and where the test suite's real
cross-device and concurrency work is exercised. Other Unixes should build and
behave correctly, and nothing in the code assumes otherwise — but they are
untested at the time of writing. (Errata 2026-12-09: macOS is now
CI-tested in full, report 0006; `libc` moved into the `qshelf-os-unix`
crate in 0.4.0, ADR 0009.)

## Verdict

Adopt `libc 0.2.189` as a direct dependency. It is the Rust project's own
crate, it was already in the tree, it is the only reasonable route to the
kernel primitive that closes a real data-loss window, and its one `unsafe` use
site is small, commented and tested.
