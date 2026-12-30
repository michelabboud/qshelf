# Filesystem and ledger follow-up

Approved 2026-12-29. Baseline 16fe752.

1. Check the five dated backlog items against code. Cover failure of the
   required directory flush. Refuse unsafe new vault locations and keep
   existing vaults accessible. Document detection limits.
2. Reconcile the secondary ledger from authoritative inventory. Preserve
   original manifests, explicit holds and all payloads. Avoid guessing a
   restore destination. Validate the procedure on isolated fixtures.
3. Run workspace tests and strict linting. Independently review the changes
   and verify the checkpoint before publishing binaries and registry packages.

## Review corrections for 0.5.10

Approved 2026-12-30. Baseline a409b92. Review inputs are Astra 7863
and Neon 7870.

1. Align doctor, status and reindex on inventory identity, including
   same-name items, unreadable manifests, legacy names and stale rows.
   Test that an inventory cannot authorize restore or deletion.
2. Classify FUSE block subtypes consistently. Keep real filesystem
   protections in tests. Preserve metadata on macOS ACL query failures
   and surface uncertainty without treating missing paths as empty ACLs.
3. Validate on fixtures and read the live ledger without modifying it.
   Review the pinned changes independently. Run workspace and platform
   checks, publish the corrected crates and GitHub binaries after checks,
   verify downloads and clean up temporary builds.

The three new inventory cases failed against 0.5.9. All 363 tests and
strict workspace Clippy passed on Linux with 0.5.10. On the live vault,
doctor saw 1,105 rows for 1,105 items. Status reported 1,104 SQLite rows
plus the separate database copy, zero unreadable entries and no Markdown
drift. No vault edits were needed.

Astra 7875 and Neon 7877 flagged ambiguous and stale legacy names.
Three additional tests reproduced the failures on 325d3b3. The corrected
workspace passed 366 tests and strict Clippy in a clean target directory.
An earlier run shared build output with the failing baseline. Its results
are excluded. A short lookup now refuses duplicate physical names, and a
valid row survives repeated rebuilds beside an unreadable duplicate.

Astra 7882 found that exact paths bypassed the uniqueness guard. Two
tests on 4d0d8c2 reproduced a lost fixture and a successful ambiguous
hold. Check all states before selection, recheck the first match when
a second appears, and preflight the destination before mutation.
Compare every column of stale SQLite rows before removing them. Replace
old physical aliases in the same transaction as the new record.
