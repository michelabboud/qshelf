# 0015. Index hand-written recovery notes without granting restore authority

Accepted 2026-12-29

Some historical held and database directories contain a hand-written
MANIFEST.md for multiple destinations. They may share a directory name
across shelves. Rewriting those instructions as a single machine restore
would be unsafe.

An operator may add a private INVENTORY.md to a held or db item that lacks
a usable canonical manifest. Its first line is `# qshelf inventory SHA256`
with the lowercase SHA-256 of the complete original MANIFEST.md. The rest
uses the manifest fields for inventory only. Record the source checkout,
author, UTC date, outcome, purpose and measured size. Leave restoration
to the original instructions. Both files must be regular single-link files.

Status and reindex use `@inventory:STATE:NAME` for such records. A changed
original invalidates the association. The SQLite row points to the inventory.
The ordinary item lookup never resolves an inventory key. Restore, retention,
hold and close never parse the inventory as authorization. A canonical
manifest always takes priority. Keep the original audit trail when correcting
Markdown rows. Database copy files remain outside the derived SQLite index.
