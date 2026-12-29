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
