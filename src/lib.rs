//! `qshelf` — the fleet's quarantine tool.
//!
//! The mechanics of the set-aside procedure (`QUARANTINE.md` at the
//! repository root), implemented once so that no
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
//! | [`platform`] | the only door to OS primitives (per-OS crates, ADR 0009) |
//! | [`manifest`] | `MANIFEST.md`, in `QUARANTINE.md`'s own format |
//! | [`index`] | `INDEX.md`, under an advisory lock |
//! | [`hash`] | SHA-256 and deterministic payload description |
//! | [`help`] | the banner and the front door a bare `qshelf` opens with |
//! | [`config`] | `~/.quarantine/config.toml`, a strict TOML subset |
//! | [`warn`] | the outbound-only warning channel |
//! | [`ledger`] | the derived SQLite index, rebuildable from the manifests |
//! | [`cmd`] | the verbs |
//!
//! # The invariant
//!
//! Validation cannot mutate and mutation cannot skip validation, because the
//! former returns a value the latter needs. That is Rule 32 expressed as types
//! rather than as a habit — see `docs/adr/0003-validation-before-mutation.md`.

pub mod cmd;
pub mod config;
pub mod error;
pub mod fsident;
pub mod hash;
pub mod help;
pub mod index;
pub mod laws;
pub mod ledger;
pub mod llm_guide;
pub mod manifest;
pub mod movefs;
pub mod platform;
pub mod skill;
pub mod style;
pub mod timefmt;
pub mod validate;
pub mod vault;
pub mod warn;

/// The version, single-sourced from `Cargo.toml` (which tracks `VERSION`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
