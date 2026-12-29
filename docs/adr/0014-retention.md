# 0014. Preview an explicit retention batch through close

Accepted 2026-12-29

Operators need to clear an old inbox while keeping recent files. The derived
index can lag, and an item may contain a mix of ages. Plan and execute in
three steps.

1. Scan the inbox directly. Require a canonical UTC quarantine time and every
   modification time strictly before a rolling cutoff. Keep whole items on
   uncertainty, verification failure, explicit exclusions or protected names.
2. Bind the preview to the vault, days, exclusions and sorted eligible
   manifests with SHA-256. Require the digest, destructive outcome and owner's
   attestation together. A digest detects drift and conveys no authority.
3. Revalidate each item through the existing close path before writing the
   approval. Preserve all manifests. Stop on failure and preview again.
   Individual closes are durable. A batch cannot roll back earlier closes.

No scheduler, alternate deletion primitive, database purge or hold override.
The operator reviews the selection for sensitive material before applying it.
