# Changelog

All notable changes to `qshelf`. Format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); this project uses
[semantic versioning](https://semver.org/), with `VERSION` as the single source
of truth and the git tag derived from it.

## [0.5.10] — 2026-12-30

### Fixed

- Doctor and status agree on manual inventories. Reindex reports
  unreadable items even with a same-named inventory in another state.
- Refuse changes to duplicate physical names even by exact path. Check
  for an occupied destination before changing records or moving payloads.
- Keep concurrently repaired rows during deferred cleanup and remove
  obsolete physical aliases when recording a legacy item.
- Address legacy Unix names beginning with `@inventory:` using `./`.
- Apply opaque block-mount checks to FUSE subtypes. Keep other metadata
  and report the uncertainty when a macOS ACL query fails.

## [0.5.9] — 2026-12-29

### Changed

- Refuse new vaults on opaque local Windows and FUSE block mounts. Existing
  vaults keep access. Report macOS ACLs that a copy could lose.
- Index manual recovery notes separately from actionable manifests.
- Test required directory flush errors before and after publication.

## [0.5.8] — 2026-12-29

### Fixed

- Restore strict Rust 1.101 lint checks for reporting and validation.

## [0.5.7] — 2026-12-29

### Added

- `close --keep-days N` previews a rolling inbox cleanup. Exact exclusions,
  a reviewed plan digest and the existing approval gate protect batch closes.

## [0.5.6] — 2026-12-11

### Changed

- **Published on crates.io.** `cargo install qshelf` now works. The
  three platform crates (`qshelf-os-api`, `qshelf-os-unix`,
  `qshelf-os-windows`) are published beside it, because a crates.io
  package cannot depend on a path. The binary pins them with an exact
  `=0.5.6` requirement, so the four always move together. The manifests
  gained homepage, documentation, keywords and categories.
- **The README is rewritten for crates.io.** Tables became plain lists,
  because crates.io renders wide tables badly. Every link is absolute,
  because relative links break on crates.io. `cargo install qshelf` is
  the first install route. No behaviour changed.

## [0.5.5] — 2026-12-10

### Fixed

- **`--help` is redesigned as a grouped long page.** Banner first,
  then FOR AGENTS (LLMs), WHAT IT DOES, the verb groups (SET ASIDE,
  LOOK, VAULT CARE, EXTRAS), GLOBAL OPTIONS, EXAMPLES, EXIT CODES,
  and WHERE THINGS LIVE. Bare `qshelf` and `-h` print the short
  front door; `--help` and `qshelf help` print the long page.
  Per-verb flags stay at `qshelf help <verb>`.
- **Every help surface now stays within 80 columns.** A code review
  found the cap only guarded the top page: `close --help` printed a
  278-column line, `put --help` 139, and the front door 100. clap's
  `wrap_help` feature is enabled (vetting report 0010), front-door
  rows are shortened, and a test audits every verb's `-h`, `--help`,
  and `help <verb>` pages plus both curated pages.

## [0.5.4] — 2026-12-10

### Fixed

- **The banner is back in `--help`.** 0.5.3 removed it to save height.
  That was the wrong trade: hexe and troll open `--help` with their
  banners too, and the page stays compact because of what follows the
  banner — wrapped text, short verb rows, the 80-column cap — not
  because the banner is gone. The agent line now sits between the
  banner tagline and Usage.

## [0.5.3] — 2026-12-10

### Fixed

- **`--help` is a compact reference page now.** The block-art banner
  stays on the bare front door only. `--help` opens with a two-line
  header that names the version and points agents at
  `qshelf --llm-guide`, keeps all text within 80 columns, aligns the
  Examples, shortens every verb row (the detail moved to each verb's
  own help page), and ends with the exit codes. `-h` stays the short
  form of the same page.

## [0.5.2] — 2026-12-10

### Fixed

- **`--llm-guide` is now on the front door and at the top of `--help`.**
  Bare `qshelf` opens with a FOR AGENTS (LLMs) block naming
  `qshelf --llm-guide`, `qshelf --llm-guide --json`, and `qshelf skill`,
  before the put example. `--help` opens with the same AGENTS paragraph
  and gains an Examples section. Short usage stays short; `--help`
  stays the long reference, as in hexe and troll.

## [0.5.1] — 2026-12-10

### Added

- **`qshelf --llm-guide`** — the embedded agent guide (the troll/genie
  pattern): verbs, exit codes, JSON forms, the laws agents hit, and
  test-environment rules, printed before any vault exists.
  `--llm-guide --json` wraps it in one object. Named in `--help`.
- **`QUARANTINE.md` at the repository root** is now the canonical,
  harness-neutral home of the set-aside procedure (the qshelf
  counterpart of the owner's global-rules copy). `--help`, the guide,
  and the front door point there instead of at harness-specific paths,
  so qshelf works the same from any CLI.
- **`qshelf skill <DIR>`** — writes agent skill adapters (generic
  `SKILL.md`, Claude/Codex/Muse variants with frontmatter, and an
  `AGENTS.md` snippet) into a directory, generated from the binary
  like `man` pages. Refuses to overwrite without `--force`.

Review release: a four-reviewer deep review of 0.5.0 (core, Unix,
Windows, commands) found one Windows blocker and several data-safety
issues on cross-filesystem moves; all findings are fixed below, each with
a test, and the full suite runs green on Linux, macOS and Windows.

### Fixed (Windows lane, review of 0.5.0)

- **Payloads inherit the vault's owner-only protection.** Every entry
  moved into the vault (rename and copy paths) gets the owner-only DACL,
  protected, so access it carried from its old folder no longer follows it
  in. Its original DACL is recorded in the manifest and put back on
  restore; a record that cannot be applied leaves the file with its
  destination's inherited access and a warning. (ADR 0013)
- **Tree deletion acts through held handles.** Every entry is held with
  DELETE access and identity-checked before the first deletion, and each is
  deleted through its own handle; an entry another process holds stops the
  deletion before anything is removed. (ADR 0013)
- **The FAT law and doctor see the Windows filesystem.** The volume root is
  found first, so an exFAT vault is refused and doctor names NTFS.
- **Copied files keep their timestamps** (they were dated around the year
  7300), **alternate data streams and attributes** (`CopyFileExW`, never
  overwriting).
- **Paths beyond 260 characters work** without the `LongPathsEnabled`
  policy: every Win32 call gets the `\\?\` spelling. A path with an
  embedded NUL is refused.
- Vault folders and owner-only files are created with their DACL, never
  loose first; directory flushes open the directory for writing so they
  actually flush; identity uses the 128-bit file id; a mapped network drive
  is refused as a vault root like a UNC path; the owner-only check counts
  conditional allow entries.
- The no-replace move renames through an exclusively held source handle
  without replace, reported as such; the placeholder claim before it is
  gone. Two lanes racing one item still get exactly one winner.
- `install.ps1`: the user PATH keeps its `%VARIABLES%` and its
  `REG_EXPAND_SZ` type, TLS 1.2 is enabled on Windows PowerShell 5.1, the
  previous binary is kept as `qshelf.bak-<version>.exe`, a downgrade needs
  `-Force`, and the help says what the checksum does and does not prove.
- winget: the manifest is in the multi-file format winget-pkgs requires;
  filling its placeholders is documented as a release step.

### Fixed (core lane, review of 0.5.0)

- **Cross-filesystem moves never remove what they did not verify.** The
  source is stamped (identity, size, mtime, ctime per entry) around its
  re-hash, and after publication only the stamped entries are removed, each
  re-checked just before its unlink; directories go by plain `rmdir`. A
  write or a new file arriving at any point now ends as a refusal or as
  "copy published, source not removed" — never as silent loss. The
  identity check, the rename and the removal share one held parent
  descriptor. Payload deletion uses the same bounded removal. (ADR 0010)
- **The source is removed only after the copy's directories are flushed.**
- **Restore staging is owner-only** (wrapper `0700`, files `0600` until the
  recorded mode is applied).
- **A read-only directory moves to a new parent** on both paths; staging
  residue is made writable before it is discarded.
- **A changed mode is no longer an integrity failure.** Restore names the
  drift and re-applies the recorded mode. (ADR 0012)
- **The vault filesystem law binds creation.** A FAT-family or RAM-backed
  (`tmpfs`, `ramfs`) root is refused when the vault would be created; an
  existing vault there warns loudly and every verb keeps working, restore
  included. Creating a vault on a network or passthrough mount names it;
  WSL Windows drives report as `drvfs`; FUSE subtypes naming FAT count as
  FAT. (ADR 0011)
- **A manifest-less directory at a state-change destination** is refused by
  name instead of being reported as a completed move.
- **INDEX.md and README.md are created with `O_EXCL`**, so racing first runs
  never truncate each other.
- **Location deny checks fold case on every OS** (case-insensitive Linux
  mounts exist).
- **`reindex`** replaces only a ledger SQLite calls not-a-database or
  corrupt; permission, I/O and full-disk errors are reported, never a
  reason to delete. The busy check now guards `--drop` too, and the
  journal/WAL go with the database. Incremental reindex no longer forgets
  the row of an item moved between scans.
- **Unix platform:** macOS uses `renameatx_np(RENAME_EXCL)`; the BSDs
  compile (errno named per libc; NetBSD stat fields); the claim fallback
  never leaves its placeholder behind and maps `ENOTEMPTY` to occupied;
  `open_parent` accepts a bare file name; the identity pin cannot block on
  a FIFO and needs no read permission on Linux.

### Added

- **Per-entry metadata in the manifest**: an optional table recording the
  platform's security record and the presence of xattrs, an ACL, extra hard
  links or sparseness. Cross-filesystem copies carry xattrs (and Linux POSIX
  ACLs) where the platform can, and warn by name about anything they drop.
- **Platform hooks** for the Windows lane: `secure_payload`,
  `capture_security`/`restore_security`, `copy_file`, `is_ram_backed`,
  `is_network_or_virtual`, plus `stamp_tree_at`/`remove_verified_at`.
- **`QSHELF_TEST_FILESYSTEM`** (tests only; can only make qshelf more
  careful).

### Changed

- The integration harness keeps vaults in the user cache directory
  (`QSHELF_IT_BASE` overrides); `/dev/shm` holds only the source side of
  cross-device tests.
- Test fixtures under `crates/qshelf-os-unix/target/` are no longer tracked.

### Fixed (commands lane, review of 0.5.0)

- **`qshelf db` copies are visible** to `list --db`, `status` and `report`
  (they are plain files, which the item-directory listing never returned,
  so `status` could say "nothing is set aside" over a `db/` full of copies).
  `list --db` shows each copy's source and reason from its `INDEX.md` row.
- **`qshelf db` encodes its `INDEX.md` row** — source path and reason — as
  `put` does, so a newline in a file name or a reason cannot forge a row.
- **SQLite copies verify against a live writer**: the source row counts
  and the Online Backup now come from one read snapshot on one connection;
  counting first and copying afterwards failed verification whenever the
  database was being written.
- **The SQLite file copied is the one validated** (no second resolution of
  the operator's path), opened read-only and no-follow.
- **A virtual table whose module this build lacks** (FTS, a custom
  extension) no longer blocks a SQLite copy: it is copied, named in a
  warning, and left out of the row-count verification.
- **`qshelf db --pg`**: the dump keeps ownership and GRANTs (no more
  `--no-owner`/`--no-privileges`); `--no-password` makes a missing
  credential fail at once instead of waiting on a prompt; `--host` accepts
  IPv6 addresses and absolute Unix-socket directories; the `INDEX.md` row
  records the host and port the dump came from.
- **An interrupted `qshelf db`** no longer leaves a permanent `INDEX.md`
  drift alarm: its hidden staging file is excluded from copies and drift,
  and `status`/`doctor` name it for removal by hand. A failed publish now
  removes its staging file.
- **`doctor` and `status` never advise `reindex --drop` for a busy
  ledger** — busy is reported as "busy, retry"; damaged or wrong-schema
  ledgers point at plain `qshelf reindex`, which repairs both.
- **`doctor` fails a vault on a RAM-backed filesystem** (`tmpfs`, `ramfs`)
  and warns on network or virtual ones (NFS, SMB/CIFS, 9p, WSL `drvfs`,
  FUSE).
- **`doctor` probe cleanup is honest**: the temp probe directory is removed
  on every path (a failed probe used to leak it), and "cleaned up" is said
  only after the cleanup succeeded.
- **`status`, `list` and `query` open the derived ledger read-only**, after
  a read-only schema probe; they no longer create a schema in, or
  re-permission, a ledger file.
- **`review` exits 1 when an action failed** during the walk, and its
  "stopped early" line names the state being walked (`held` included).
- **Unreadable manifests no longer claim "the payload is still here"**
  without checking: `list` and `report` say whether the payload directory
  still holds anything.
- **`qshelf man` never leaves a partial set**: pages are staged and
  published together, an existing page refuses the run before anything is
  written, and `--force` regenerates the set (replacing a symlinked page,
  never following it).
- **Sizes in `status`, `list` and `review`** count each hard-linked file
  once and name unreadable entries instead of silently omitting them.
- **`install.sh`** removes its staged candidate on every exit path, keeps
  the replaced binary as `qshelf.bak-<version>`, refuses a downgrade
  unless `--force`, and states that the checksum proves integrity, not the
  publisher.

### Documentation

- The Homebrew formula's digests are now a documented release step
  (`packaging/homebrew/RELEASING.md`).
- The usage guide no longer says no verb writes into `db/`.

## [0.5.0] — 2026-12-09

### Added

- **`qshelf doctor`** — proves the platform can keep the vault's guarantees:
  filesystem type, owner-only access, INDEX.md drift by item name, derived
  ledger schema, temp writability and symlink creation. Read-only about the
  vault; exits nonzero only on a failing check; `--json` for agents.
- **FAT-family vault refusal** (new law `vault-filesystem-unsupported`) —
  a vault root on FAT12/16/32, exFAT or MS-DOS filesystems is refused before
  anything is created, on all three OSes: Linux reads the mount table
  (longest covering mountpoint, later overmounts win), macOS and the BSDs
  ask `statfs`, Windows asks the volume. FAT has neither ACLs nor stable
  file identity, so neither guarantee can be kept there (ADR 0009).
- **Payload modes in manifests** — every payload entry now records its
  portable mode at quarantine time (appended fifth column, so legacy
  four-column rows still parse and simply skip the check). Restore and
  approved deletion verify mode alongside bytes and hashes; a chmodded
  shelved payload refuses with `payload-integrity`. On Windows the
  comparison is the readonly bit, the one attribute NTFS metadata carries.
- **Incremental `reindex`** — the ledger (schema v3) fingerprints each
  manifest by `(mtime, size, inode, ctime)`, stat taken before the read, so
  unchanged rows are kept instead of rewritten and a manifest changed
  mid-read is caught on the next pass. A ledger file that is not readable
  as SQLite at all is now replaced by plain `reindex` (said out loud),
  not only by `reindex --drop`.
- **`qshelf man <DIR>`** — writes `qshelf.1` plus one page per verb into a
  directory, generated from the CLI definition like `completions` (new
  dependencies `clap_mangen` and `roff`, vetted in
  [report 0009](docs/reports/0009-clap-mangen-vetting.md)).
- **Install scripts and a release-wide `SHA256SUMS`** — `scripts/install.sh`
  (Linux/macOS) and `scripts/install.ps1` (Windows) download the matching
  release archive, verify its SHA-256 before installing anything, and put
  the binary in `~/.local/bin` / `%LOCALAPPDATA%\Programs\qshelf`.
  Homebrew and winget definitions are kept under `packaging/` ready to
  publish (owner taps needed; placeholders fail closed until filled).
- **Retention ages in `report`** — items still set aside in the window are
  bucketed fresh (<7d), aged (7–30d), old (31–90d) and ancient (>90d), in
  both the human section and JSON. **`status`** now also names INDEX.md
  drift by item name, not just by row count.

### Changed

- Windows release builds opt into long paths via a linker `/MANIFESTINPUT`
  (`build.rs`, MSVC targets with a shipped binary only), and `doctor`
  reports the registry policy honestly for builds without the manifest.
- `doctor`'s temp and symlink probes now work inside exclusively created
  private directories instead of predictable pid-named paths in shared
  temp, so a pre-planted file there can no longer be truncated or deleted
  by a doctor run.

### Fixed

- The FAT refusal list missed the Linux kernel's `vfat` spelling, so a
  FAT32 USB vault was accepted on Linux; the shared `is_fat_family` helper
  now covers every OS spelling (`vfat`, `msdos`, `FAT32`, `exFAT`, …).
- `reindex` recorded manifest rows with a stat taken after the read,
  which could pin stale content under a fresh fingerprint forever; the
  stat now precedes the read on every path, and the fingerprint includes
  inode + ctime so same-size edits with preserved mtime cannot hide.
- `install.ps1`'s SHA256SUMS fallback never fired under PowerShell 7
  (its fetch throws `HttpRequestException`, not 5.1's `WebException`)
  and its PATH update crashed on a user with no PATH value yet; the
  release `checksums` CI job uploaded without `--repo` and so never
  attached `SHA256SUMS`. All three fixed; verification itself was and
  stays mandatory before install.
- Post-review hardening (external astra review, 2026-12-09): `qshelf man`
  no longer overwrites existing pages (`create_new`); filesystem probes
  ask about the deepest existing ancestor so a first `put` cannot create
  a vault the next invocation refuses; the deletion test hook can no
  longer rewrite a shared inode or follow a symlink out of the payload;
  `doctor`'s probes run in owner-only directories it creates itself;
  manifest mode verification is header-driven (a current-format row
  without a valid mode voids instead of skipping the check); a failed
  Windows deletion restores the payload's attributes; `reindex` refuses
  a busy ledger instead of unlinking it; `status`/`query`/`doctor` stale
  checks compare rows by name/state/fingerprint; post-operation
  `INDEX.md` failures warn instead of failing completed operations;
  installers stage and verify a candidate before replacing a working
  install; the release is created once as a draft and published only
  when every archive and `SHA256SUMS` has landed.

## [0.4.1] — 2026-12-09

### Fixed

- A racing `hold` loser on Windows could report a raw `Access is denied`
  instead of the race explanation. `move_to` now explains any rename
  failure that lands after the source vanished or the destination became
  a real item. (0.4.1 exists because v0.4.0's release run failed exactly
  this flake on windows-latest; the v0.4.0 tag was never released.)

## [0.4.0] — 2026-12-09

### Added

- **`status --disk`** — per-item size breakdown (top 20 largest, human and
  JSON), collected in the walk status already pays for.
- **`review --state held`** — walk the held backlog (restore/leave only;
  holding again would be theatre). Unreadable items anywhere now offer
  leave/quit with a prompt that says exactly that.
- **`qshelf completions <SHELL>`** — bash/zsh/fish/powershell/elvish
  scripts generated from the CLI definition (new dependency
  `clap_complete`, vetted in [report 0007](docs/reports/0007-clap-complete-vetting.md);
  five dependencies total now).
- **Windows support** ([ADR 0009](docs/adr/0009-platform-tiers-and-os-crates.md),
  superseding ADR 0007's refusal) — all OS-specific functionality now lives
  in per-OS crates (`qshelf-os-api`, `qshelf-os-unix`, `qshelf-os-windows`)
  behind `crate::platform`. Windows gets held-handle identity (volume
  serial + file index), a `CREATE_NEW`-claim no-replace move reported
  honestly as its own tier, DACL owner-only vaults instead of mode bits,
  case-folded path laws, the `%TEMP%` spelling of the temp law, refusal of
  NTFS-illegal names, and a PowerShell `Move-Item` restore line. The full
  test suite runs on `windows-latest` in CI, and the release publishes an
  x86_64 Windows zip. New dependency `windows-sys` in the Windows crate
  only, already transitive via clap ([report 0008](docs/reports/0008-windows-sys-vetting.md)).
- **`qshelf db`** — consistent database copies into `db/`: SQLite through
  the Online Backup API read-only, PostgreSQL through `pg_dump` (custom
  format). Verified in staging before publish (integrity + row counts;
  `pg_restore --list`), recorded in `INDEX.md` with its reason. The source
  is never moved or written.

### Internal

- Agent-skill cheat sheet synced with the new verbs (laws count corrected
  to 23 as measured). Release artifacts now include an x86_64 macOS build
  cross-compiled on the arm64 runner. Telefox template re-checked: still
  blocked upstream (no warn-sender CLI exists yet).

## [0.3.8] — 2026-12-09

### Fixed

- **macOS compile in the Q4 claim fallback.** The variadic `openat` mode was
  passed as `libc::mode_t`, which is `u16` on macOS and rejected (E0617);
  it is now a `u32` literal (`c_uint` on both platforms).

## [0.3.7] — 2026-12-09

### Fixed

- **`status` no longer loops forever when manifests are unreadable.** When
  the index gap is exactly the items whose manifests do not parse, status
  now names them ("N unreadable manifests cannot be indexed; repair them,
  then `qshelf reindex`") instead of repeating "STALE; run `qshelf
  reindex`" for a gap reindex cannot close. JSON gains
  `index.unreadable_manifests`.

## [0.3.6] — 2026-12-09

### Fixed

- **Q4: destructive steps are now fd-relative to held parent descriptors**
  ([ADR 0008](docs/adr/0008-dirfd-relative-destructive-steps.md)). Moves go
  through `renameat2`/`renameat` between held parents, the no-replace claim
  fallback uses `mkdirat`/`openat`, and removals (payload destruction, EXDEV
  source removal, staging discard) use a new iterative `fsident::remove_at`
  that classifies by `fstatat`, never follows symlinks, and replays descent
  from the held ancestor so depth costs time, not descriptors. A swapped
  parent component can no longer redirect an act; the terminal name lookup
  inside the held directory is the stated remainder.

## [0.3.5] — 2026-12-09

### Added

- **`qshelf review`** — walk `inbox/` one item at a time at close-out:
  provenance, age, size, and reason on screen, then restore, hold, leave,
  or quit, answered from stdin (a terminal and a piped script drive
  identical code). Refusals are reported and the walk continues; EOF stops
  with the remainder left in place. Items with unreadable manifests offer
  leave/quit only. There is no delete answer, by design.

## [0.3.4] — 2026-12-09

### Added

- **`qshelf query`** — filter the derived index by system, task, state,
  outcome substring, and quarantine date window. All values bind as SQL
  parameters. With no index it refuses and names `qshelf reindex` rather
  than faking an answer from a manifest walk, and it flags staleness by
  counting the disk. `--json` emits the full rows.
- **`qshelf report --since <DATE> [--until <DATE>]`** — the close-out
  "Quarantined" section (item, original path, reason, outcome or
  still-set-aside state, restore command) generated from the manifests in
  the window, so the report cannot drift from the vault. Unreadable
  manifests are listed with their error, never skipped.

### Fixed

- **Manifests now parse their own `task`/`system` line.** The writer emits
  `- task: … · system: …` and the parser never read it, so both fields
  loaded empty and every ledger row since v0.2.0 carried empty system and
  task — invisible until `query` filtered on them. Roundtrip test extended
  and watched fail first. Existing vaults heal with `qshelf reindex`; the
  schema is unchanged.

## [0.3.3] — 2026-12-09

### Added

- **`restore --dry-run`** — full validation (payload integrity, location
  laws, destination free, parent present), then a stop before the move.
  Nothing moves, is recorded, or is announced; every refusal a real restore
  would hit fires here first.
- **`--json` on `list` and `status`** — one compact JSON object per run,
  numbers as numbers (`payload_bytes`, `age_seconds`, totals), hand-rolled
  escaping (the vetted dependency set stays at four). Human output is
  unchanged: both verbs now collect once and render either way.

### Fixed

- **L6: `hash::disk_size` and `movefs::copy_tree` are iterative.** Both
  recursed where `hash::walk` was deliberately stack-based; `disk_size`
  runs inside every `status`/`list`. Each ships a deep-tree test on a small
  stack that aborts the recursive form and passes the iterative one.

### Internal

- **Report 0006 resumed at Michel's word, and lead 1 is confirmed.** The
  macOS concurrency refusals cited `vault-root-in-repo`: with no `/dev/shm`,
  the test harness fell back to `target/` inside the checkout and the tool
  correctly refused its own test vaults. `ram_base()` now falls back to the
  OS temp directory where it escapes both the `/tmp` law and the repo.
  Lane stderr is piped in the concurrency suite so refusals name their law.
  The non-UTF-8-name test is gated to Linux, where such names can exist.

## [0.3.2] — 2026-12-09

### Changed

- **Dependencies updated.** `clap` 4.6.6 → 4.6.10, `sha2` 0.11.0 → 0.11.3,
  `libc` 0.2.189 → 0.2.191, and their transitives (35 packages in the
  lockfile pass). No `Cargo.toml` range moved for these three.
- **`rusqlite` 0.40.2 → 0.43.0** (`libsqlite3-sys` 0.38.2 → 0.40.0). This one
  needed a manifest bump: RUSTSEC-2026-0459 (CVE-2026-119375 in the vendored
  SQLite) affects `libsqlite3-sys < 0.39.0`, and the 0.40.2 pin caps that
  crate at 0.38.2, so `cargo audit` failed. 0.43.0 declares
  `rust-version 1.89.0` — equal to qshelf's floor, so MSRV is unchanged —
  keeps the `bundled` feature, and drops the wasm-bindgen chain
  (58 → 50 crates). See the re-check note at the top of
  [report 0004](docs/reports/0004-rusqlite-vetting.md).
- **Licensed under MIT, and the repository is now public.** The example
  output in the README and two docs genericizes home-directory paths; a
  test leak-canary now uses an obviously fake value. A credential scan of
  the tree and the full history found nothing real before the flip.

No code changed; the CLI is identical. 205 tests green in debug and release,
`cargo fmt --check`, `cargo clippy -- -D warnings` and `cargo audit` all
clean. Checkpointed as `checkpoint/0.3.2`, not released: the macOS pause
(report 0006) keeps the release job's macOS test gate red, and a `v0.3.2`
tag would publish from it.

## [0.3.1] — 2026-08-18

### Added

- **The banner now rides on `--help`, not only on the bare front door.** Michel:
  *"the colors are great, please add a banner"* — the help screen is where most
  people actually meet a tool, and a CLI that only announces itself when given
  no arguments is half-dressed. Attached to clap's command at runtime rather
  than through the `#[command(...)]` attribute, because whether to draw it in
  colour and whether to draw block art at all are runtime facts (TTY,
  `NO_COLOR`, `--no-color`, `QSHELF_ASCII`) and the attribute is a compile-time
  constant.
- **`tests/dressing.rs`** — five integration tests against the *real binary*,
  because the banner is attached in `main` and no unit test of the `help`
  module can prove it reaches `--help` at all: the banner survives on `--help`,
  `QSHELF_ASCII` drops the art but keeps the wordmark and version, a bare
  invocation opens the front door with every verb findable and the attestation
  requirement present, the front door reports the resolved root honouring
  `QSHELF_ROOT`, and piped output is never coloured.

### Documented

- **[report 0006](docs/reports/0006-macos-concurrency-open-finding.md) — macOS
  concurrency, OPEN at Michel's gate.** With 0.3.0's fixes the macOS lib suite
  is green 90/90, but `tests/concurrency.rs` fails there with exit code **2 — a
  refusal, not a crash**: under concurrency on macOS, `put` declines. Two
  unconfirmed leads are written down as leads (no macOS box was available to
  probe): the harness bases itself on `/dev/shm`, which macOS does not have, so
  every macOS run takes an unexercised fallback; and `renameat2` being
  Linux-only means macOS uses the deliberately non-atomic claim-and-verify
  path, which is exactly where concurrent lanes would start refusing.
  `main` is knowingly red on macOS only until Michel picks a direction —
  deliberately not hidden behind a lib-only macOS job, because that would turn
  a real finding into a comfortable green.

## [0.3.0] — 2026-08-18

The kilt round — and the two bugs the new CI found on its first push.

### Added

- **A front door.** Bare `qshelf` now opens a curated page instead of clap's
  flag dump: a gold block-art wordmark, the version, and the verbs grouped by
  what you actually came to do — with `close --outcome deleted` set apart under
  **THE ONE THAT DESTROYS**, carrying its attestation requirement on the front
  page rather than buried in `--help`. The resolved vault path is printed, so
  the first question a new operator asks is answered before they ask it.
  Full reference is still `qshelf --help`.
- **Coloured help.** clap now renders with the fleet palette — cyan headers,
  green literals, yellow placeholders, red errors — so `--help` and the front
  door read as one product rather than two.
- **`QSHELF_ASCII`** degrades the block art to a plain wordmark, matching the
  contract `nearly-headless-bro` and `mai-rusty-vault` already use.
- `Style::gold`, `Style::force_color`, and `Vault::resolve_root` made public —
  the last so the front door can say where the vault *would* be on a machine
  where it cannot be created, exactly as `laws` already works.

### Fixed — both found by the CI added in 0.2.3, on its first run

- **`warn::tests::a_backend_that_finishes_promptly_is_not_killed` was a race,
  green by luck.** The double was `true`, which never reads stdin and exits
  immediately, so the writer thread raced the child's exit and took `EPIPE` —
  which `send` correctly reports as a failed delivery. Outcome depended
  entirely on the scheduler: green inside a loaded parallel suite, red 25 times
  out of 25 run alone, red on GitHub's ubuntu release job. The double is now
  `cat`, which finishes just as promptly and actually consumes its input —
  which is what the test's name always claimed. Measured 20/20 green after.
  **The production code was never wrong**; it did exactly what its comment says.
- **`movefs::tests::same_filesystem_moves_are_renames` hardcoded Linux.** It
  asserted `NoReplaceMethod::Kernel`, but `renameat2(RENAME_NOREPLACE)` is
  `#[cfg(target_os = "linux")]` and every other Unix takes the documented
  claim-and-verify path. The assertion encoded "we only ever run on Linux" and
  failed the moment 0.2.3's CI added a macOS runner. Now asserted per platform,
  so a Linux box that *loses* the kernel primitive is still caught.

### Fixed — in the dressing itself

- **The front door's second column was padded before it was painted.**
  `format!("{:<38}", style.green(cmd))` counts ANSI escapes as characters, so
  every coloured row landed nine columns short while every plain row — the only
  kind a piped test sees — looked perfect. Padding is now computed from the
  visible width. A regression test asserts that stripping the escapes from the
  coloured render yields the plain render *exactly*: colour may not move a
  single character. Proven red against the old code before the fix landed.

## [0.2.3] — 2026-08-18

The release-hygiene round: the tool had been misreporting its own version since
0.2.2, and nothing was watching. CI now watches.

### Fixed

- **`qshelf --version` reported `0.2.1` while `VERSION` and the `v0.2.2` tag
  both said `0.2.2`.** `Cargo.toml` was never bumped in the 0.2.2 commit, and
  `cargo install` reads `Cargo.toml` — not `VERSION` — so *every* binary
  installed since 0.2.2 has been lying about which build it is. For a tool
  whose entire value is an audit trail, a binary that misnames itself
  contaminates every manifest it writes (`by:` records the version). The three
  sources are now gated against each other in CI, so this cannot recur
  silently: a mismatch fails the build.
- **The 0.2.2 changelog entry was appended to the bottom of the file**, below
  the link-reference block, instead of at the top — and carried no `[0.2.2]:`
  link reference. Keep a Changelog is newest-first; an entry nobody scrolls to
  is an entry nobody reads. Relocated, and both link references restored.

### Added

- **`.github/workflows/ci.yml` — the first CI this repo has ever had.** fmt,
  clippy (`-D warnings`), the full test suite in both debug and release, an
  MSRV job pinned to the declared 1.89, `cargo audit`, and the version gate
  above. Runs on **Linux** and **macOS**.
- **A `windows-platform-claim` job.** qshelf does not build on Windows and
  should not pretend to: its safety model *is* the Unix primitives —
  `renameat2(RENAME_NOREPLACE)`, `O_NOFOLLOW`, `0700`/`0600` modes, and
  `(dev, inode)` identity. A Windows build would ship a materially weaker
  guarantee under the same name, which is the precise failure this tool exists
  to prevent. Rather than leave that as prose, the job **measures** it: it
  asserts the build fails on `windows-latest` *and* that the documentation
  still declares Windows unsupported. The gate goes red the day either fact
  changes — a port landing, or a doc drifting — which is exactly when a human
  should be reading.

## [0.2.2] — 2026-08-15

### Added
- `docs/guides/agent-skill.md` — the LLM-agent skill (mirror; canonical copy
  lives at `~/.claude/skills/quarantine/SKILL.md`): decision tree, exact
  commands, exit-code semantics, nine hard rules for agents.

## [0.2.1] — 2026-08-15 (round 4, the release round)

Two final-gate instruments. Fable rebuilt the pre-fix binary out of tree and
re-proved every red itself rather than trusting the pasted lines, and returned
RELEASE gated on one artifact. Codex returned ROUND 4 on six. The union is
below; the orchestrator's triage against the threat model decided what was a
fix and what was a document correction.

### Fixed — the blocker

- **The deletion test hook was an arbitrary-path truncating write.**
  `QSHELF_TEST_SWAP_BEFORE_DELETE` wrote its bytes to whatever path the
  variable named, with the result discarded — measured destroying an unrelated
  file well outside the vault while `close --outcome deleted` still exited 0.
  Both halves of the README sentence describing it were false, including the
  reassuring one ("it can only make the tool refuse more"), which is precisely
  the sentence that would stop an operator worrying about the variable. A
  stale `export` or a CI harness is enough to reach it, and environment
  accidents are explicitly IN the threat model.
  It is now **bounded**: the value must be a single file-*name* component,
  resolved against the payload directory that is about to be destroyed, and
  the write's result is checked. The only file it can touch is one already
  scheduled for destruction, and touching it makes the deletion refuse — which
  is what the README now says. Deliberately not `cfg(debug_assertions)`:
  integration tests spawn the built binary, so `cargo test --release` would
  silently lose the proof.

### Fixed — truth about state

- **`deleted` is recorded only after the payload is actually destroyed.** The
  outcome used to be written first, so a refusal — which the bounded hook now
  makes reachable on purpose — left an intact inbox item whose manifest said it
  had been deleted with Michel's approval. The order is now: write the
  approval (true before the act, and a crash must not lose it), destroy, then
  record `deleted`. The intermediate state names itself,
  `deletion approved <date>, pending`, and reconciles as `deleted` if a crash
  lands in the gap.
- **The approval block is now genuinely parsed.** `set_outcome` writes the
  attestation as a `## Approval (recorded verbatim)` prose block while the
  parser read only a field form production never emitted — so
  `manifest.approved` was effectively dead and crash reconciliation rested on
  one signal where the code claimed two. Both arms are real now.
- **Every post-publication and post-deletion failure names what already
  happened.** The last one that lied was the `EXDEV` identity re-check after
  publication, which reported "nothing was moved or removed" while a verified
  copy sat in the vault.

### Fixed — a claim that was not in the bytes, for the second time

- **Per-directory `fsync` in the `EXDEV` tree walk is now actually
  implemented.** Round 2 added it; round 2's own rewrite of the file branch
  removed it again; rounds 2 and 3 both documented it. Codex read the bytes and
  was right. It has no red proof and never will — durability is not falsifiable
  without power-loss hardware — so what is claimed here is only that the call
  is in the code, on a line the comment names.
- **`when` gets its duplicate-field guard**, making "a duplicate of every
  canonical field is refused" true rather than true-of-all-but-one.

### Changed — documents matched to code

- **The threat model's consequence 1 no longer says the destructive step is
  taken `renameat`-relative to a held parent descriptor.** It is not; that
  upgrade is deferred, and the sentence now says what the code does — the
  window is narrowed by the immediate pre-act re-verify, the ledger `flock` and
  atomic-`mkdir` item claims — and why the remainder is out of model. Fable
  endorsed the deferral with evidence; codex un-deferred it; the orchestrator
  ruled for the deferral with an honest sentence.
- A dangling parent symlink under `QSHELF_ROOT` refuses with a vault law
  instead of a raw `File exists`.

### Tests

191, up from 187. `tests/round3.rs` gains the round-4 tests. Two weak ones were
dealt with rather than kept:

- `r4_a_pre_planted_staging_path_is_never_deleted` planted names the pre-fix
  code could never have touched, so its first assertion could not fail under
  either binary. It is replaced by `r4_a_real_exdev_put_leaves_no_staging_directory_behind`,
  which checks the assertion that was always real. The ownership proof is the
  unit test in `src/movefs.rs`, which can predict the old name exactly because
  it runs in the same process — and that is now said in the doc comment.
- `r11_…_refused_not_adopted` is renamed to `…_refused_at_open_time`, because
  that is the arm it exercises, and fable's deterministic construction for the
  branch R11 actually changed is folded in beside it.

## [0.2.1] — 2026-08-15 (round 3, the convergence round)

Two verification instruments returned ANOTHER ROUND on the first 0.2.1 fix
set — one by reading, one by executing — and between them found a release-gate
defect, an evadable law, an injectable channel and a claim in this very file
that was not true of the code. All of it is below. **Every fix in this round
shipped with a test proven RED against the pre-fix code**, a law adopted
because two of the previous round's defects were sitting behind passing tests.

### Added

- **A threat model, in `ARCHITECTURE.md`.** Written because two rounds of
  findings arrived at very different distances from reality and the triage line
  kept having to be re-derived. Accidents, hostile inputs, concurrent lanes and
  crashes are in model; a malicious same-user process is not, because it can
  bypass any same-user tool directly. Adversary-only windows are now documented
  at their sites instead of chased.

### Fixed — the release gate

- **A published `EXDEV` copy could lose its manifest.** When the copy verified
  and only the *source* removal failed, `put`'s cleanup unlinked `MANIFEST.md`
  first, reasoning "nothing moved" — false for exactly that error. The result
  was a complete, verified payload in the vault that no verb could act on and
  nothing on disk could explain, in a tool whose stated law 3 is "provenance
  travels with the file". A `Published` error is now a distinct variant, so the
  caller can tell it from "nothing happened" and skips cleanup entirely;
  otherwise the payload directory is removed first with the non-recursive
  `remove_dir` and the manifest only if that proved it empty.

### Fixed — laws that could be evaded

- **The vault-root `/tmp` and repository laws were lexical on an absent root.**
  `canonicalize().unwrap_or(raw)` degraded to a textual check whenever the root
  did not exist yet — the normal case when *creating* a vault — so `..` and a
  symlinked parent walked through. The root now goes through the same resolver
  a restore destination uses.
- **Vault adoption checked names, not types.** Any entry called
  `.qshelf-vault` was proof — junk, a directory, a symlink, unreadable, or a
  version from the future. And `db` as a *file* passed the legacy-layout check,
  after which the root was chmodded and the missing directories created before
  anything failed, so `status` against a non-vault did mutate something. Both
  are now checked by type and content, and the sentinel is created
  `O_EXCL|O_NOFOLLOW`.
- **A hostile filename could forge a line in the warning channel.** `render()`
  collapsed `reason` but interpolated `by`, `item` and `original_path` raw — so
  a file whose *name* contained a newline produced two lines for one warning,
  in the channel Michel reads. No attacker required: qshelf deliberately
  supports newline filenames, and quarantining a suspicious file is the point.
- **`set_outcome` wrote the restore destination unencoded**, so a `--to` whose
  name contained a newline injected a manifest line after the fact. It was the
  one manifest write site the previous round's encoding pass missed. The parser
  now also rejects a duplicate of *every* field, not only `original path`.

### Fixed — races and windows

- **Staging was owned by name, not by creation.** `.qshelf-staging-{pid}-{name}`
  was predictable and was deleted recursively merely because it existed. The
  name now carries an unguessable component and the directory is *created*, so
  ownership is established rather than assumed.
- **The warn timeout did not cover the stdin write.** A child that never reads
  its stdin fills the pipe buffer, and `write_all` blocked the parent before
  the deadline logic was reached — the wedge Q8 was raised to kill, one line
  earlier. The write now happens on a thread inside the deadline.
- **`close --outcome deleted` re-verifies immediately before destroying.** The
  authorization carried only a path, so anything that changed between the check
  and the `remove_dir_all` was destroyed unvalidated. It now carries the
  entries and re-checks them; a documented test hook injects the swap.
- **Only a KNOWN ledger schema version is accepted** on the in-transaction
  re-read. Any nonzero value used to be treated as "another lane created it",
  including a version from a qshelf that does not exist yet.

### Fixed — recovery truth and the un-deferred minors

- **`restore` on an item with no payload directory** explained itself instead
  of emitting the bare `ENOENT` this codebase works hardest never to hand out,
  and names `close` as the recovery verb.
- **L1:** a C1 codepoint (U+0080–U+009F) is two bytes in UTF-8 and bash's
  `$'\xHH'` emits one, so the fallback `mv` line named a *different file* than
  the one quarantined. Each byte now gets its own escape. Found while fixing
  it: encoding the `restore:` field at all doubled its backslashes, which broke
  the same line a different way — that field is now deliberately exempt, with
  the reason at the site, because it is meant to be pasted into a shell.
- **L5:** a tree containing a non-UTF-8 *inner* name is refused, exactly as a
  non-UTF-8 top-level name is. The bytes round-tripped, but two distinct
  entries were indistinguishable in the document a human reads in the worst
  hour.
- **L7:** a comment claimed `is_row` protected a row whose original path embeds
  the item needle. It never did. Corrected rather than removed, with the actual
  residual case named.

### Documentation

- **`libc` now has a vetting report** ([0005](docs/reports/0005-libc-vetting.md)),
  closing a claim this repository was making about itself.
- **Supported platform stated: Linux.** `renameat2` is behind
  `cfg(target_os = "linux")`; other Unixes compile and use the documented,
  non-atomic claim-and-verify fallback, and are untested.
- **ARCHITECTURE invariant 3 no longer claims "never half".** A tree whose
  source removal fails partway is measurably half-removed. Nothing is lost and
  the error says what exists where, but the absolute was an aspiration.
- The `{message}` template is no longer advertised anywhere.

## [0.2.1] — 2026-08-15 (round 2, the first fix set — superseded above)

**A fix round.** Two independent reviews of v0.2.0 — one reading the code, one
executing it — both returned FIX ROUND, between them 5 critical findings and 3
measured blockers. Every one was re-derived against the code before being
acted on. v0.2.0 was never tagged and should not be used.

### Fixed — data loss and safety

- **A `/tmp`-rooted or repository-contained vault is now REFUSED, not warned**
  (`vault-root-in-tmp`, `vault-root-in-repo`). A successful `put` into either
  removes the source and leaves its only copy where a reboot — or a
  `git clean` — eats it. v0.2.0 refused to *take* a file from `/tmp` while
  happily *putting* one there, which is the worse direction.
- **Vault adoption needs a versioned `.qshelf-vault` sentinel.** v0.2.0 treated
  any single generic name (`config.toml`, `db/`, `ledger.db`) as proof of a
  vault, so pointing `QSHELF_ROOT` at an application directory let even the
  read-only `status` verb chmod it to 0700, create five entries in it, and add
  qshelf's DDL to a SQLite file that was not ours. **Migration:** a complete
  pre-0.2.1 layout (`INDEX.md` plus all four state directories) is still
  accepted and upgraded in place — refusing those would have taken every
  existing vault offline, including `restore`.
- **`close --outcome deleted` now REFUSES on any integrity failure** (exit 3,
  nothing deleted). v0.2.0 turned a hash mismatch or an unreadable payload into
  warning text and deleted anyway. Approval attaches to the bytes a manifest
  describes, not to a directory name: a payload that changed after the approval
  contains bytes nobody approved destroying.
- **No-replace is now the kernel's guarantee**, via
  `renameat2(RENAME_NOREPLACE)`. The old claim-then-`rename` had a window in
  which anything created at the destination was silently replaced — by the verb
  whose entire purpose is not destroying things. Filesystems without the
  primitive get a documented fallback (an `O_EXCL` claim held **open** and
  re-verified), and the tool reports which method it used rather than claiming
  a guarantee it did not get.
- **The `EXDEV` path stages inside the destination directory** and publishes
  with the same no-replace rename. v0.2.0 released its claim and then rebuilt
  the destination with an overwriting copy, reopening the hole the claim
  existed to close.
- **Source identity is pinned through the destructive step.** Validation opens
  the target and holds the handle; the mover re-verifies device and inode
  immediately before acting, and again before an `EXDEV` removal. Worth
  recording *why* the handle is held rather than the numbers merely remembered:
  a delete-then-create in the same directory very often recycles the inode, so
  remembered numbers alone would call an impostor "the same file". The kernel
  cannot recycle an inode a descriptor still holds.
- **Every directory in an `EXDEV`-copied tree is fsynced**, not just the outer
  parent, so a power loss after the source is removed cannot leave the copy
  missing entries.
- ~~**Cleanup order inverted so provenance dies last.**~~ **This claim was
  false when written** — the patch silently did not apply, and `put` still
  unlinked `MANIFEST.md` first. Both verify instruments caught it; the fix
  actually landed in the round-3 entry above. Left struck through rather than
  deleted, because a changelog that quietly edits its own history is worth
  less than one that says where it was wrong.

### Fixed — laws that could be evaded

- **`restore --to` runs `put`'s own resolver before the laws.** A `..`
  component or a symlinked parent walked straight through every location law,
  which compared paths textually — measured landing a payload inside the vault
  root and under the operator's own deny prefix, while the item was marked
  `restored`. One shared function now, not a second copy of the checks.
- **Manifest field injection is closed.** Every field goes through
  `encode_field` — v0.2.0 encoded the paths but not `--by`, so an identity
  containing a newline injected an earlier `original path:` line, and the
  parser's first-occurrence rule made the injected one win, redirecting
  `restore`. A second occurrence is now refused outright rather than resolved
  by a rule an attacker can predict.

### Fixed — availability and truth

- **A malformed `config.toml` no longer blocks anything** (ADR 0006). It
  degrades to stderr-only warnings with a loud, line-numbered explanation, and
  every verb proceeds. v0.2.0 exited 1 on `put`, `restore`, `list` and
  `status` — a file whose only job is choosing where warning lines go could
  lock an operator out of recovery, and the tool that would have explained the
  problem was the one refusing to run.
- **The config parser rejects duplicate keys, duplicate tables and unknown
  tables**, by line number. `[warning]` instead of `[warn]` used to be ignored
  in full, silently disabling the channel the operator thought they had.
- **A hung warning backend can no longer pin the lane.** The wait is bounded
  (`[warn.telefox] timeout_secs`, default 10) and the child is killed on
  expiry. ADR 0005's "a warning never blocks" was true of failures and of the
  exit code but not of wall-clock.
- **`{message}` in an argument template is now a config error.** stdin is the
  only message channel, because argv is readable by every process through `ps`
  and a warning line carries paths and the operator's reason. stdin write
  failures now surface as a failed warning instead of being ignored.
- **`restore --to` records the real destination** in the manifest and the
  ledger. Previously the only mention of where a payload went was one ephemeral
  stderr line, making a legitimate alternative restore unauditable.
- **Failures after the payload has moved say so**, loudly, before the error:
  `THE MOVE ALREADY HAPPENED`. An agent keying on the exit code would otherwise
  conclude the quarantine failed while the file had in fact moved.
- **An interrupted approved deletion reconciles as `deleted`**, not `restored`.
  The manifest's approval block distinguishes the two situations that both
  leave an empty payload; recording the destructive one as a restore wrote a
  falsehood into the audit trail.
- **The ledger's schema race is fixed** (`busy_timeout` + `BEGIN IMMEDIATE`
  with a re-read inside the transaction). Measured before: 12 concurrent lanes,
  12 items on disk, 7 rows in the index. Now 12.

### Changed — the Rule 32 claim is now true

`MoveAuthorization` and `DeletionAuthorization` have private fields, so they
cannot be constructed outside `validate`, and `movefs::move_path` and
`movefs::delete_payload` consume them **by value**. v0.2.0's `move_path` took
`&[PayloadEntry]` — a public struct with public fields — so
`move_path(&s, &d, &[], opts)` compiled, and the ordering held only because
there happened to be two call sites. "Delete without verifying" is no longer an
expressible program.

The honest limit, stated here as well as in the code: `restore`'s authorisation
is a constructor that performs the verification *inside itself* rather than one
that can prove its inputs came from an inspection. That is weaker than `put`'s
guarantee, it has exactly one caller, and ARCHITECTURE.md says so.

### Documentation

- **ADR 0006** records the config ruling: keep the hand-rolled parser, harden
  it, and make rejection harmless — with the reasoning that degrade-not-abort
  removes the parser's danger, so the case for a dependency is much weaker than
  it looks.
- The approval gate is described as friction plus an audit record — not
  authentication — everywhere it appears, including `qshelf --help` and
  `qshelf close --help`.

### Added

- `libc`, a direct dependency for `renameat2`. It was already in the tree
  transitively, so this adds no build cost.
- `[warn.telefox] timeout_secs`.

### Tests

172, up from 141. `tests/fix_round.rs` carries one test per finding and passes
**hostile** input rather than asserting that a check was called — the review
found that the test written to close the `restore --to` finding proved the call
and not the property, and both documented bypasses were green against it.

## [0.2.0] — 2026-08-15

Michel's four verbs — *"store, warn, restore and purge"* — with **warn** added,
and SQLite joining as a derived record while the markdown stays the truth.

### Added

- **The warning channel.** `put`, `restore` and `close --outcome deleted` each
  emit one line naming the item, its original path, size, short hash, reason
  and who acted. Never contents (Rule 29): the event type carries a fixed
  field list, so what can leave the machine is a short list a reviewer can
  read rather than "whatever was in scope". `hold` does not announce — nothing
  left the vault.
- **`~/.quarantine/config.toml`**, the vault's only configuration:
  `[warn] backend = "stderr" | "telefox"`, with `[warn.telefox]` carrying
  `command`, `target` and an `args` template. Absent config means stderr only.
  The parser accepts a deliberately tiny TOML subset and **refuses what it does
  not understand, by line number** — it never skips a construct silently.
- **A telefox backend, disabled by default.** telefox has no CLI to measure:
  the workspace is a library whose only `main.rs` is a selftest tool, and its
  README says the facade does not exist yet
  ([report 0003](docs/reports/0003-telefox-fixture.md) records the
  measurement). Rather than guess a syntax, the invocation is an
  operator-supplied argument template with `{target}` and `{message}`; with no
  `{message}` the warning goes to the child's stdin, which is the better
  default anyway since `argv` is world-readable in `ps`. Everything downstream
  of the template is complete and tested against real stand-in processes.
- **`ledger.db`, a derived SQLite index** written by every verb and read by
  none of them, so it can never become load-bearing
  ([ADR 0004](docs/adr/0004-derived-ledger.md)). Schema carries
  `PRAGMA user_version` plus a DDL fingerprint test, so a schema that drifts
  without a deliberate version bump fails the build.
- **`qshelf reindex [--drop]`** — drops the database and rebuilds every row
  from the manifests on disk. This is the verb that proves the database is a
  build artifact: the test snapshots every query, deletes the file, rebuilds,
  and asserts the answers are identical.
- **`status` gained two lines**: `index:` (in step / stale / unreadable /
  absent — absence names itself) and `warn:` (the channel, named once, never
  nagged per operation).
- **`list` states its relationship to the index** — it always walks the
  filesystem, and says so when the index disagrees.

### Fixed

- **Two lanes racing on one item used to get "No such file or directory"**,
  which reads like a bug in the tool. A loser is now told what happened, and
  where the item went when that can be established. Widening this found two
  real defects that only a multi-process test could surface:
  - The atomic-write temp file was named `MANIFEST.md.tmp` with **no process
    id**, so two lanes writing outcomes into the same manifest shared one temp
    path — the first to `rename` consumed it and the second got a bare ENOENT
    while its directory still existed. Temp names now carry the pid, in both
    the manifest and the ledger writer.
  - The explanation covered only the `rename`. A loser can also die in the
    manifest write, or arrive at a destination the winner already occupies.
    Both are explained now; "refusing to merge two items" is kept for the case
    where *both* exist, which is a real hazard rather than a race.
- **`config.toml` and `ledger.db` now count as vault markers**, so writing a
  config before the first command no longer trips v0.1.0's vault-root guard.

### Verified rather than changed

- The **newline-in-a-name** defect was already fixed by v0.1.0's escaping
  commit. What was missing was proof across the class, so v0.2.0 adds tests
  for a leading-dash name, for newline + tab + pipe together, and for
  non-UTF-8 bytes. The first two round-trip byte-identically; the third is
  refused by law with the hand procedure named — the honest answer rather than
  a silent rename.

### Security

- The warning channel is **outbound only, structurally**
  ([ADR 0005](docs/adr/0005-one-direction-warn.md)): no response type exists in
  the module, the child's stdout and stderr are `Stdio::null`, and only the
  `ExitStatus` — an integer — is consulted. qshelf can delete files and runs
  unattended; a channel that could carry a message *in* would be a channel
  through which a compromised Telegram account could reach it. Inbound is not
  disabled, it is unrepresentable.
- A warn failure **never** blocks, rolls back, or changes an exit code.
- `rusqlite 0.40.2` + `bundled` vetted against RustSec on release day: no live
  advisories, vendored SQLite 3.53.2 (itself patched against the only 2026
  CVEs against that line), and it does not raise the 1.89 MSRV floor.

### Known limitations

- The telefox backend is inert until an operator supplies an `args` template,
  because the CLI it targets does not exist yet.
- Building now requires a C compiler (the vendored SQLite). Running does not.
- Database flows (`QUARANTINE.md` §3) remain a hand procedure. See ADR 0001.

## [0.1.0] — 2026-08-15

First release. Born the same day as the `.env` deletion incident that motivated
it, and implements `~/.claude/QUARANTINE.md` for files and directory trees.

### Added

- **`put <PATH> --reason <TEXT>`** — validate a single target, move it into
  `inbox/`, write `MANIFEST.md`, append to `INDEX.md`, and print the restore
  command as the final line of stdout. Flags: `--task`, `--system`, `--by`,
  `--dir`.
- **`list [--held|--closed|--db]`** — item, origin, age, payload size and
  reason, read from the manifests rather than the ledger.
- **`restore <ITEM> [--to <PATH>]`** — re-hash the payload, verify it against
  its manifest, move it back, record `outcome: restored`, and close the item.
- **`hold <ITEM>`** — deliberately keep an item quarantined; still recoverable.
- **`close <ITEM> [--outcome deleted --approved <TEXT>]`** — the only verb that
  destroys anything. Without `--outcome deleted` it closes an item whose
  payload is already gone.
- **`status`** — banner, per-state counts and sizes, oldest inbox item, ledger
  size.
- **`laws`** — the whole refusal catalogue, with each law's source. Works
  without a usable vault, because it is the verb that explains why.
- **Refusals with citations** — every refusal is one line naming the law it
  enforces and where that law is written down, and exits 2 having mutated
  nothing. Enforced: target must exist, no symlinks, directories need `--dir`,
  nothing inside the vault, not the vault root, nothing under `/tmp`, nothing
  inside a `.git` directory, no transcript or session stores, operator-declared
  denied prefixes, payload integrity, never overwrite, deletion needs approval,
  approval must name Michel, close needs an empty payload, item must exist,
  item state, and copy-verify failure.
- **`EXDEV` fallback** — where the vault is on another filesystem, copy →
  fsync → re-hash → compare → remove the original only on a match. A mismatch
  aborts with the original untouched and the partial copy removed.
- **Advisory locking** on `INDEX.md` via a dedicated lock file, so concurrent
  lanes cannot interleave ledger writes.
- **Layout assertion on every run** — the four state directories at `0700`,
  and a `README.md`/`INDEX.md` created only if absent. A vault found with
  group or other permission bits is tightened, with a warning.
- **Colour policy** matching the fleet: colour only on a TTY with `NO_COLOR`
  unset, plus `--no-color`.
- Environment: `QSHELF_ROOT`, `QSHELF_IDENTITY`, `QSHELF_DENY_PREFIXES`
  (additive only), `QSHELF_FORCE_EXDEV` (test and diagnostic hook).

### Fixed

Defects found and fixed during development, recorded per Rule 21:

- A file name containing a newline, a tab or a `|` could be quarantined but
  never restored: the raw character split the manifest field or the payload
  table row, so the manifest loaded with zero entries and `restore` refused
  its own record. Structured fields are now escaped rather than such names
  being refused — a name that hostile is exactly the kind of thing most likely
  to want quarantining — and the `restore:` fallback command uses ANSI-C
  quoting so it stays both one line and correct.
- A symlink planted in a state directory was treated as an item by `is_dir()`,
  which follows links, so the deleting verb could have followed one out of the
  vault. Item lookup now uses `symlink_metadata`.
- A `put` whose move failed left a claimed but empty item directory behind.
- A restored item kept an empty `payload/` directory in `closed/`;
  `QUARANTINE.md` §5 says `closed/` holds manifests only. The directory is now
  removed with `remove_dir`, which refuses a non-empty directory — so anything
  unexpectedly left behind stays visible instead of being swept away.
- A payload whose size disagreed with its manifest exited 2 as a refusal. Size,
  kind and entry-count disagreements are integrity failures and now exit 3,
  like hash mismatches.
- Detail labels were padded after being wrapped in ANSI escapes, so every
  aligned column broke the moment colour was enabled. Labels are now padded
  before styling.
- `status` counted the ledger's own format-documentation line as a ledger row,
  because that line contains the row separator. Rows are now recognised by
  starting with a date.

### Hardened after adversarial review

An independent review pass (opus, no shell — every finding reasoned and then
re-derived against the code before acting) produced twelve fixes, each with a
regression test in `tests/review_regressions.rs` or beside the code:

- **The `EXDEV` copy path removed the source without re-checking it.** A copy
  of a large tree takes minutes; anything written into the source during them
  existed in no copy and was deleted with it. The source is now re-described
  and compared before removal, under the `source-changed` law.
- **`never-overwrite` was a `stat` followed by `rename(2)`, which silently
  replaces its destination.** The destination is now claimed atomically —
  `O_EXCL` for a file, `mkdir` for a directory — so the guarantee no longer
  depends on winning a race.
- **`put` wrote the manifest after the move.** On a full disk — the likeliest
  failure for a vault, and one where `rename` succeeds because renames need no
  space — that left a payload whose origin was recorded nowhere. The manifest
  is written first, marked pending, and completed after.
- **`close --outcome deleted` destroyed the payload before recording the
  approval.** The outcome and verbatim attestation are now written first, and
  `close` additionally records whether the payload still matched its manifest
  at the moment it was destroyed.
- **The transcript exclusion evaporated when `HOME` was unset** (how agents
  routinely run) or when a component of the home path was a symlink. It now
  matches on path components.
- **`restore --to` obeyed no location laws**, so a payload could be handed
  back into `/tmp` or into the vault. It now runs the same checks as `put`.
- **`QSHELF_ROOT` was trusted absolutely.** Since the layout assertion chmods
  the root to `0700` on every invocation including `status`, a mistyped
  `QSHELF_ROOT=/home` would have locked every other user out of their home
  directory. A root is now adopted only if it is absent, empty, or
  recognisably a vault (`vault-root-unsafe`).
- **`..` resolved to the vault root as an item name**, because
  `Path::file_name()` returns `None` for it (`item-name-invalid`).
- **A non-UTF-8 file name was recorded lossily**, which would have restored the
  payload to a different path from the one it came from. Now refused
  (`name-must-be-utf8`); the hand procedure still works, since `mv` does not
  care what the bytes mean.
- **Manifests are now written atomically at `0600` and fsynced**, as the ledger
  already was. The truth should not be written more carelessly than the map.
- **`set_status` rewrote the trailing field of any line containing the item
  name**, including hand-written ledger notes.
- **Item allocation now runs under the ledger lock.**

Two review observations are accepted as designed rather than changed, and are
recorded here so they are not mistaken for oversights: the `--approved`
predicate is friction plus a verbatim audit record, not authentication (an
agent writing its own attestation clears it trivially — the control is that
the text is preserved for Michel to read); and a failed payload verification
has no `--force` escape, which is deliberate.

### Security

- File contents are never printed to stdout, stderr, or a manifest — name,
  path, size and hash only (Rule 29). Asserted by the integration tests, which
  quarantine files with known secret strings and fail if those strings appear
  anywhere in the output.
- The vault and everything the tool creates in it is `0700`/`0600`.
- Two dependencies, both vetted against the RustSec advisory database on
  2026-08-15 with no open advisories — see
  `docs/reports/0001-dependency-vetting.md`.

### Known limitations

- Database flows (`QUARANTINE.md` §3) remain a hand procedure; `db/` is listed
  and counted but no verb writes there. See ADR 0001.
- Requires Rust 1.89 or newer.
- `flock` is advisory: a process that never calls `lock()` can still write to
  `INDEX.md`. The vault is local by law, which keeps us clear of NFS `flock`
  unreliability.

[0.5.10]: https://github.com/michelabboud/qshelf/releases/tag/v0.5.10
[0.5.9]: https://github.com/michelabboud/qshelf/releases/tag/v0.5.9
[0.5.8]: https://github.com/michelabboud/qshelf/tree/checkpoint/0.5.8
[0.5.7]: https://github.com/michelabboud/qshelf/tree/checkpoint/0.5.7
[0.5.6]: https://github.com/michelabboud/qshelf/releases/tag/v0.5.6
[0.5.5]: https://github.com/michelabboud/qshelf/releases/tag/v0.5.5
[0.5.4]: https://github.com/michelabboud/qshelf/releases/tag/v0.5.4
[0.5.3]: https://github.com/michelabboud/qshelf/releases/tag/v0.5.3
[0.5.2]: https://github.com/michelabboud/qshelf/releases/tag/v0.5.2
[0.5.1]: https://github.com/michelabboud/qshelf/releases/tag/v0.5.1
[0.5.0]: https://github.com/michelabboud/qshelf/releases/tag/v0.5.0
[0.4.1]: https://github.com/michelabboud/qshelf/releases/tag/v0.4.1
[0.4.0]: https://github.com/michelabboud/qshelf/releases/tag/v0.4.0
[0.3.8]: https://github.com/michelabboud/qshelf/releases/tag/v0.3.8
[0.3.7]: https://github.com/michelabboud/qshelf/releases/tag/v0.3.7
[0.3.6]: https://github.com/michelabboud/qshelf/releases/tag/v0.3.6
[0.3.5]: https://github.com/michelabboud/qshelf/releases/tag/v0.3.5
[0.3.4]: https://github.com/michelabboud/qshelf/releases/tag/v0.3.4
[0.3.3]: https://github.com/michelabboud/qshelf/releases/tag/v0.3.3
[0.3.2]: https://github.com/michelabboud/qshelf/releases/tag/v0.3.2
[0.3.1]: https://github.com/michelabboud/qshelf/releases/tag/v0.3.1
[0.3.0]: https://github.com/michelabboud/qshelf/releases/tag/v0.3.0
[0.2.3]: https://github.com/michelabboud/qshelf/releases/tag/v0.2.3
[0.2.2]: https://github.com/michelabboud/qshelf/releases/tag/v0.2.2
[0.2.1]: https://github.com/michelabboud/qshelf/releases/tag/v0.2.1
[0.2.0]: https://github.com/michelabboud/qshelf/releases/tag/v0.2.0
[0.1.0]: https://github.com/michelabboud/qshelf/releases/tag/v0.1.0
