# Dependency vetting — rusqlite (qshelf v0.2.0)

**Re-check 2026-12-09:** pin moved to `rusqlite 0.43.0` / `libsqlite3-sys
0.40.0`. Reason: RUSTSEC-2026-0459 (CVE-2026-119375 in the vendored SQLite,
`libsqlite3-sys < 0.39.0`) — `cargo audit` failed on the 0.40.2 pin, which
caps `libsqlite3-sys` at 0.38.2. `0.43.0` declares `rust-version 1.89.0`,
equal to qshelf's floor, so MSRV is unchanged. It keeps the
`bundled` feature, and drops the wasm-bindgen chain (58 → 50 crates).
Verified live: `cargo audit` clean, full suite green in debug and release
(205 tests). The vetting below is the 2026-08-15 record and is kept as
written; its pin (`0.40.2`) is superseded by this note.

**Feature note 2026-12-09:** the `backup` feature (SQLite Online Backup API,
used by `qshelf db`) is enabled on the same pin. It adds no crates
(`backup = []` in rusqlite's own feature table, verified live) and no new
unsafe surface beyond rusqlite's existing FFI. Audit stays clean.

**Vetted:** 2026-08-15 · **Toolchain:** Rust 1.95, edition 2024, Linux ·
**Decision recorded in:** [ADR 0004](../adr/0004-derived-ledger.md)

Every version number, advisory status and measurement below was fetched or run
live during the vetting. Nothing is from memory. Re-check at each release, as
with [report 0001](0001-dependency-vetting.md).

| Crate | Pinned | Why it won |
|---|---|---|
| `rusqlite` | `0.40.2`, feature `["bundled"]` | The standard, most heavily deployed SQLite binding in Rust. `bundled` compiles a vendored, version-pinned SQLite from source, so the derived index never depends on whichever `libsqlite3.so` a host happens to carry. No live advisories at the pinned versions, and it does not raise our MSRV floor. |

```toml
rusqlite = { version = "0.40.2", features = ["bundled"] }
```

## Version and MSRV

`0.40.2` is the current latest stable, published 2026-08-08 (crates.io API:
`max_stable_version: 0.40.2`, `updated_at: 2026-08-08T14:21:52Z`).

**MSRV needs stating carefully.** The `Cargo.toml` at tag `v0.40.2` declares
**no `rust-version` field at all**, and the crates.io API confirms
`rust_version: null` on every recent release. The project's README states a
rolling, non-enforced policy: *"Latest stable Rust version at the time of
release. It might compile with older versions."* The
[v0.40.2 release notes](https://github.com/rusqlite/rusqlite/releases/tag/v0.40.2)
say explicitly: **"Lower MSRV to 1.88.0."**

So: **rusqlite does not raise qshelf's floor** — 1.88 is below our declared
1.89 (which comes from `std::fs::File::lock`). The residual risk is the
*absence* of a hard floor: a future release could raise the MSRV with no
`rust-version` guard rail to catch it at `cargo check` time. Re-check on every
bump.

## The vendored SQLite

Confirmed by reading the vendored header at the exact tag, not inferred:

```
libsqlite3-sys 0.38.2 → sqlite3/sqlite3.h
#define SQLITE_VERSION        "3.53.2"
#define SQLITE_VERSION_NUMBER 3053002
#define SQLITE_SOURCE_ID      "2026-06-03 19:12:13 d6e03d8c..."
```

`libsqlite3-sys` is released in lockstep with `rusqlite` (matching publish
timestamps across 0.38.0/0.39.0/0.40.x). SQLite **3.53.2** is current upstream
stable.

## Health

- `rusqlite`: 4,356 stars, 168 open issues, MIT, **not archived**, last pushed
  2026-08-15 (the day of vetting). 92.7M lifetime downloads.
- `libsqlite3-sys`: same repository, 205.8M lifetime downloads.
- Cadence: 0.38.0 (2025-12-20) → 0.39.0 (2026-03-15) → 0.40.0 (2026-05-26) →
  0.40.1 (2026-06-06) → 0.40.2 (2026-08-08). Every six to ten weeks, with fast
  patch turnaround. No abandonment signal.

## Security

**RustSec, both crates checked:**

- `rusqlite` — two advisories, both ancient and long fixed:
  - RUSTSEC-2020-0014 — memory safety in `get_aux`/`set_aux`/`session::attach`/
    `trace::log`/`vtab::create_module`. Fixed in 0.23.0 (2020).
  - RUSTSEC-2021-0128 (CVE-2021-45713…45719) — use-after-free from an
    over-relaxed closure lifetime bound. Affected 0.25.0–0.25.3 and
    0.26.0–0.26.1. Fixed in 0.25.4/0.26.2 (2021).
- `libsqlite3-sys` — one advisory:
  - RUSTSEC-2022-0090 (CVE-2022-35737) — the C-level `printf` array-bounds
    overflow in SQLite < 3.39.2. Fixed by bundling a patched SQLite in
    ≥ 0.25.1 (2022).

**None affect the pinned versions.**

**Vendored SQLite CVEs, checked independently:** SQLite before 3.53.2 carries
CVE-2026-11824 / CVE-2026-11822 (FTS5 heap overflow and OOB read, CVSS 7.8,
requiring a crafted database) — **both fixed exactly in 3.53.2**, the version
vendored here. Worth recording that `libsqlite3-sys`'s build script passes
`-DSQLITE_ENABLE_FTS5` unconditionally, so FTS5 is compiled in whether or not
qshelf calls it; qshelf never opens an attacker-supplied database, and the
version is patched regardless. CVE-2026-50812/50813 (session extension) are
not reachable at all: `-DSQLITE_ENABLE_SESSION` is only passed behind
rusqlite's `session` feature, which we do not enable.

`cargo audit` on the resulting lock file is clean.

## Footprint and build cost

Measured, not estimated — `cargo tree` on a scratch crate:

```
rusqlite v0.40.2
├── bitflags v2.13.1
├── fallible-iterator v0.3.0
├── fallible-streaming-iterator v0.1.9
├── hashlink v0.12.1 → hashbrown v0.17.1 → foldhash v0.2.0
├── libsqlite3-sys v0.38.2
│   [build-dependencies] cc v1.4.3, pkg-config v0.3.34, vcpkg v0.2.15
└── smallvec v1.15.2
```

13 transitive crates. `pkg-config` and `vcpkg` come along as build-dependencies
even on the bundled path (feature unification with `libsqlite3-sys`'s default
`min_sqlite_version_3_34_1`); they are inert here. **No `bindgen`/`clang`** —
`bundled` implies `bundled_bindings`, which ships pre-generated FFI bindings.

Build cost measured on this box: **+33s** on a clean release build, dominated
by compiling the vendored `sqlite3.c` amalgamation.

**The real cost is a build-time C compiler requirement.** Any machine building
qshelf from source now needs `cc`/`gcc`/`clang`. In exchange, the compiled
binary is self-contained: **no system `libsqlite3` is needed at runtime**,
anywhere, ever. For a tool meant to be installed once and run for years on
whatever box needs it, that is the right side of the trade.

## Alternatives rejected

- **`rusqlite` without `bundled`** — avoids the C-compiler build requirement,
  but links whatever SQLite version and compile flags the distro shipped, and
  needs a matching `.so` at runtime on every machine. The opposite of "fewer
  moving parts" for a tool distributed as a binary.
- **`sqlx`** — async-only, dragging a Tokio runtime in to talk to a local file
  from a synchronous CLI; compile-time query checking wants a live database or
  a maintained offline cache. Disproportionate for hundreds of rows.
- **`turso`/`limbo`** — a from-scratch SQLite-compatible Rust rewrite, very
  active (23.9k stars), but pre-1.0 with breaking churn and known compatibility
  gaps. Too young to bet a safety tool on; worth revisiting once stable.
- **`redb`** — the closest call. Pure Rust, no C compiler, tightly maintained
  (11 open issues, pushed the day of vetting). Lost because it is a typed
  key-value store rather than SQL: every filter and sort would become
  hand-rolled Rust to write and test, and it forfeits the
  `sqlite3 ledger.db` path a future contributor will reach for at 3am.
- **`sled`** — last pushed 2026-04-04, 171 open issues, never reached a stable
  1.0, and its own README reads *"it's all downhill from here"*. Rejected on
  health alone.
- **The `sqlite` crate** (stainless-steel) — thinner wrapper, 2.1M downloads
  against rusqlite's 92.7M, no advantage.
- **No database at all — scan the markdown every time.** Taken seriously
  rather than dismissed. At hundreds of items, parsing every `MANIFEST.md` per
  query is sub-second work: **this is not a performance problem, and it would
  be dishonest to claim SQLite as a speed fix.** What it actually buys is
  free, well-tested `WHERE`/`ORDER BY`/date-range semantics instead of
  hand-written filtering per verb, headroom if item counts grow, and a
  queryable history if `INDEX.md` is ever rotated rather than kept whole.
  Because the database is explicitly derived and disposable, taking it never
  trades away the markdown-is-truth invariant — it only adds convenience.
  **If the query surface stays as simple as "list / show / history", an
  `INDEX.md` scan would also fully suffice**, and that remains the fallback if
  `rusqlite` ever becomes friction instead of convenience.

## Verdict

Adopt `rusqlite 0.40.2` with `bundled`. Zero live advisories at the pinned
versions, no MSRV pressure, a modest and well-understood footprint, and a
build-time-only C-toolchain cost that buys away all runtime version skew.
Because `ledger.db` is derived and rebuildable via `qshelf reindex`, this
dependency can never become load-bearing for correctness — which is the risk
profile that makes it affordable for a safety-critical CLI at all.

```toml
[dependencies]
# Derived, rebuildable SQLite index over the markdown ledger (see `qshelf reindex`).
rusqlite = { version = "0.40.2", features = ["bundled"] }
```
