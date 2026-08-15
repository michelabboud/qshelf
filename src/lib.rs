//! `qshelf` — the fleet's quarantine tool.
//!
//! The mechanics of `~/.claude/QUARANTINE.md`, implemented once so that no
//! agent ever has to compose them out of shell again. The judgment — *whether*
//! something should be set aside, and *why* — stays with the operator; the
//! mechanics live here; the final deletion stays with Michel.
//!
//! # Shape
//!
//! | module | job |
//! |---|---|
//! | [`laws`] | the rules, as data — every refusal cites one |
//! | [`vault`] | the vault layout, its states, item naming |
//! | [`validate`] | phase one: read-only inspection and every refusal |
//! | [`movefs`] | phase two: the move, and the `EXDEV` copy-verify fallback |
//! | [`manifest`] | `MANIFEST.md`, in `QUARANTINE.md`'s own format |
//! | [`index`] | `INDEX.md`, under an advisory lock |
//! | [`hash`] | SHA-256 and deterministic payload description |
//! | [`cmd`] | the verbs |
//!
//! # The invariant
//!
//! Validation cannot mutate and mutation cannot skip validation, because the
//! former returns a value the latter needs. That is Rule 32 expressed as types
//! rather than as a habit — see `docs/adr/0003-validation-before-mutation.md`.

pub mod cmd;
pub mod error;
pub mod hash;
pub mod index;
pub mod laws;
pub mod manifest;
pub mod movefs;
pub mod style;
pub mod timefmt;
pub mod validate;
pub mod vault;

/// The version, single-sourced from `Cargo.toml` (which tracks `VERSION`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
