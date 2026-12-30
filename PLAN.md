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

Neon 7884 and Astra 7890 identified further reconciliation cases.
Reject paths that would select a different vault or state by basename.
Use the same row parser for drift and status updates. Check all states
for a moved readable manifest before eviction and report the final
SQLite count. Use native path components in the Windows repair fixture.
The platform API tests directly cover fuseblk subtypes and CIFS even
when the integration fixture is on an unsuitable volume.

Neon 7891 found a misleading preflight message if another command moved
the item immediately after lookup. Reuse the existing move diagnosis
and exercise the transition between lookup and destination inspection.

Astra 7898 found two misleading concurrent outcomes. Report a newly
discovered damaged manifest as unreadable during the second scan.
A move to closed does not prove a restore reached its destination.
Tell the operator to inspect the manifest. A fresh Linux run passed
376 tests and strict workspace Clippy. An earlier scratch run under
/tmp correctly hit the vault placement refusal in two doctor cases.

Neon 7899 and Astra 7900 prompted checks for a second move during
reconciliation, a repaired row whose manifest changes again, and
noncanonical relative names. The explicit ./name form is a vault key,
not a path relative to the working directory. Reject additional path
components, show the rejected argument, and defer ledger removal if
the enumerated directory has disappeared. Fresh Linux verification
passed 378 tests and strict Clippy.

Neon 7901 and Astra 7904 prompted a second move with a damaged manifest.
Recheck later destinations even if the first path vanished. If no
destination can be observed, defer removal. Escape control characters
in item refusals so an input cannot add a second diagnostic line.
The first test expected a literal line break by mistake. With the
escaped output assertion corrected, all 378 Linux tests and strict
workspace Clippy passed. Cargo also reported manifest advisories.

Astra 7908 reproduced a move back into a scanned state beside a damaged
duplicate. Give only vanished keys a bounded retry across all states.
Protect the old row if movement continues during that retry. Keep real
parse errors separate from missing files. The new backward-move
regression and 378 other tests passed in an isolated Linux workspace.
Read-only doctor and status checks found 1,105 indexed items and no drift.

Astra 7910 cleared the backward-move correction. Neon 7911 identified
an error classification gap. Only defer a missing manifest when its
directory has also vanished. Parse and permission failures remain
reportable and eligible for snapshot-checked removal, even after
another move. Clear the retry marker when the retry budget is spent.

Astra 7914 identified an independent retry condition. If a failed read
is followed by a directory move, recheck the key once regardless of
the read error. Only suppress the missing-file diagnostic. A real
permission or parse failure remains visible and is never by itself
grounds to defer deletion on the final pass.
