//! The laws `qshelf` enforces, as data.
//!
//! Every refusal the tool emits cites exactly one law from this table. Keeping
//! them here — rather than inlining prose at each `return Err(...)` — means the
//! set of things the tool refuses can be read in one screen and audited against
//! the set-aside procedure in this repository (`QUARANTINE.md` §1), which
//! is the upstream source of truth. If a law here disagrees with that
//! document, the document wins and this file is the bug.

/// A single enforced rule: a stable identifier plus the one-line statement that
/// is printed to the operator when the rule refuses an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Law {
    /// Stable, greppable identifier (also used in tests so a reworded law does
    /// not silently break the assertion that the *right* law fired).
    pub id: &'static str,
    /// Where the rule comes from, for the operator who wants to go read it.
    pub source: &'static str,
    /// The rule itself, in one line, phrased so the refusal message explains
    /// itself without the operator needing to open anything.
    pub statement: &'static str,
}

macro_rules! law {
    ($konst:ident, $id:literal, $source:literal, $statement:literal) => {
        pub const $konst: Law = Law {
            id: $id,
            source: $source,
            statement: $statement,
        };
    };
}

law!(
    TARGET_MUST_EXIST,
    "target-must-exist",
    "QUARANTINE.md §2 procedure step 1",
    "validation runs before any move, and a target that does not exist cannot be validated"
);

law!(
    NO_SYMLINKS,
    "no-symlinks",
    "QUARANTINE.md §1 law 1 (move, never copy-then-delete)",
    "a symlink is not its target; quarantining one would move something you did not point at"
);

law!(
    DIR_NEEDS_FLAG,
    "dir-needs-flag",
    "Rule 32 (explicit target, no glob, no unresolved scope)",
    "quarantining a directory moves the whole tree, so it must be asked for explicitly with --dir"
);

law!(
    NOT_IN_VAULT,
    "not-in-vault",
    "QUARANTINE.md §2 (the vault is the destination, never the source)",
    "this path is already inside the quarantine vault; use restore/hold/close to move it between states"
);

law!(
    NOT_VAULT_ROOT,
    "not-vault-root",
    "QUARANTINE.md §2 (the vault is the destination, never the source)",
    "the vault root itself is never a quarantine target"
);

law!(
    NOT_IN_TMP,
    "not-in-tmp",
    "QUARANTINE.md §1 law 4",
    "quarantine never involves the system temp directory — reboots and cleaners eat it, so a file there is neither safely kept nor safely taken"
);

law!(
    NOT_IN_GIT_DIR,
    "not-in-git-dir",
    "QUARANTINE.md §1 law 1 + Rule 32 (recoverability)",
    "paths inside a .git directory are repository internals; repair them with git, never by moving files out"
);

law!(
    NO_TRANSCRIPTS,
    "no-transcripts",
    "QUARANTINE.md §1 law 6 (standing exclusion)",
    "transcripts and session stores are never quarantined or removed"
);

law!(
    DENIED_PREFIX,
    "denied-prefix",
    "QSHELF_DENY_PREFIXES (operator-added, additive to the built-in laws)",
    "this path sits under a prefix the operator has declared off-limits to quarantine"
);

law!(
    PAYLOAD_INTEGRITY,
    "payload-integrity",
    "QUARANTINE.md §1 law 3 (provenance travels with the file)",
    "the payload no longer matches the hash its manifest recorded, so it is not provably the file that was taken"
);

law!(
    NEVER_OVERWRITE,
    "never-overwrite",
    "Rule 32 (never overwrite; prefer a recoverable operation)",
    "something already exists at the restore destination, and restoring would destroy it — pass --to <alt-path>"
);

law!(
    DELETION_NEEDS_APPROVAL,
    "deletion-needs-approval",
    "QUARANTINE.md §5 + Rule 32 (protected classes)",
    "final deletion out of quarantine requires Michel's specific approval, recorded verbatim via --approved"
);

law!(
    APPROVAL_NAMES_MICHEL,
    "approval-names-michel",
    "QUARANTINE.md §5 (Michel's *specific* approval)",
    "the approval attestation must name Michel — a generic 'approved' records nothing auditable"
);

law!(
    CLOSE_NEEDS_EMPTY_PAYLOAD,
    "close-needs-empty-payload",
    "QUARANTINE.md §5 (closed/ holds manifests, not goods)",
    "closing without --outcome deleted is only for items whose payload is already gone (restored)"
);

law!(
    ITEM_MUST_EXIST,
    "item-must-exist",
    "QUARANTINE.md §2 (the manifest is the truth)",
    "no quarantine item by that name exists in the vault"
);

law!(
    ITEM_STATE,
    "item-state",
    "QUARANTINE.md §5 (the directory move IS the state change)",
    "the item is not in a state this verb can act on"
);

law!(
    COPY_VERIFY_FAILED,
    "copy-verify-failed",
    "QUARANTINE.md §1 law 1 (the original bytes are the thing being protected)",
    "the cross-filesystem copy did not hash-match the original, so the original was left exactly where it was"
);

law!(
    SOURCE_CHANGED,
    "source-changed",
    "QUARANTINE.md §1 law 1 (the original bytes are the thing being protected)",
    "the original changed while it was being copied across filesystems, so removing it would destroy bytes that exist in no copy"
);

law!(
    NAME_ILLEGAL,
    "name-illegal-on-this-os",
    "ADR 0009 (platform tiers)",
    "this name is not legal on this filesystem — a reserved device name, a forbidden character, or a trailing dot or space — so it cannot be recorded and restored faithfully"
);

law!(
    NAME_MUST_BE_UTF8,
    "name-must-be-utf8",
    "QUARANTINE.md §1 law 3 (provenance travels with the file)",
    "this name is not valid UTF-8, and recording it would silently rename the very file the manifest promises to restore"
);

law!(
    ITEM_NAME_INVALID,
    "item-name-invalid",
    "Rule 32 (explicit target, no unresolved path components)",
    "an item name is a single directory name — `.`, `..` and path separators are not item names"
);

law!(
    VAULT_ROOT_UNSAFE,
    "vault-root-unsafe",
    "QUARANTINE.md §2 (the vault is a dedicated directory)",
    "this vault root is not a vault and is not empty, so qshelf will not take it over or change its permissions"
);

law!(
    VAULT_ROOT_IN_TMP,
    "vault-root-in-tmp",
    "QUARANTINE.md §1 law 4",
    "a vault under the system temp directory is eaten by a reboot, and a quarantine whose only copy lives there is a deletion with extra steps"
);

law!(
    VAULT_ROOT_IN_REPO,
    "vault-root-in-repo",
    "QUARANTINE.md §1 law 4 (never inside a repo — git would see it)",
    "a vault inside a repository is one git can stage, commit, publish or clean away"
);

law!(
    VAULT_FILESYSTEM,
    "vault-filesystem-unsupported",
    "ADR 0009 (platform tiers)",
    "this vault would be created on a filesystem that cannot keep it: FAT-family (no access control lists, no stable file identity, so neither the privacy nor the identity guarantee holds), RAM-backed (emptied at the next reboot), or an opaque local volume (drvfs or fuseblk may hide FAT)"
);

law!(
    SOURCE_SWAPPED,
    "source-swapped",
    "Rule 32 (evaluated validation must still describe the thing being acted on)",
    "the target is no longer the same file that was validated — its file identity changed under us"
);

/// Every law, for the `qshelf laws` listing and for the test that asserts the
/// identifiers stay unique.
pub const ALL: &[Law] = &[
    TARGET_MUST_EXIST,
    NO_SYMLINKS,
    DIR_NEEDS_FLAG,
    NOT_IN_VAULT,
    NOT_VAULT_ROOT,
    NOT_IN_TMP,
    NOT_IN_GIT_DIR,
    NO_TRANSCRIPTS,
    DENIED_PREFIX,
    PAYLOAD_INTEGRITY,
    NEVER_OVERWRITE,
    DELETION_NEEDS_APPROVAL,
    APPROVAL_NAMES_MICHEL,
    CLOSE_NEEDS_EMPTY_PAYLOAD,
    ITEM_MUST_EXIST,
    ITEM_STATE,
    COPY_VERIFY_FAILED,
    SOURCE_CHANGED,
    NAME_MUST_BE_UTF8,
    NAME_ILLEGAL,
    ITEM_NAME_INVALID,
    VAULT_ROOT_UNSAFE,
    VAULT_ROOT_IN_TMP,
    VAULT_ROOT_IN_REPO,
    VAULT_FILESYSTEM,
    SOURCE_SWAPPED,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn law_ids_are_unique() {
        let mut seen = HashSet::new();
        for law in ALL {
            assert!(seen.insert(law.id), "duplicate law id: {}", law.id);
        }
    }

    #[test]
    fn laws_are_one_line_and_cite_a_source() {
        for law in ALL {
            assert!(!law.statement.contains('\n'), "{} spans lines", law.id);
            assert!(!law.source.is_empty(), "{} has no source", law.id);
            assert!(
                law.statement.len() > 20,
                "{} statement is too terse to explain itself",
                law.id
            );
        }
    }
}
