//! The verbs.
//!
//! Every verb follows the same shape, which is the shape Rule 32 demands:
//! resolve → validate (read-only, evaluated) → mutate (alone) → record. The
//! mutating step of each verb is a single call, and nothing after it can fail
//! in a way that leaves the vault inconsistent — the ledger is updated last
//! because the manifests, not the ledger, are the truth.

pub mod close;
pub mod db;
pub mod doctor;
pub mod list;
pub mod put;
pub mod query;
pub mod reindex;
pub mod report;
pub mod restore;
pub mod retention;
pub mod review;
pub mod size;
pub mod status;

use crate::config::Config;
use crate::style::Style;
use crate::vault::Vault;
use crate::warn::{WarnEvent, Warner};

/// Shared context handed to every verb.
pub struct Ctx {
    pub vault: Vault,
    pub style: Style,
    /// Who is acting, for manifests and the ledger.
    pub identity: String,
    pub config: Config,
    pub warner: Warner,
}

impl Ctx {
    /// Resolve the acting identity: `--by`, else `QSHELF_IDENTITY`, else
    /// `user@host`. An unattributed quarantine is a quarantine nobody can
    /// follow up on, so this never returns an empty string.
    pub fn identity(explicit: Option<String>) -> String {
        if let Some(by) = explicit.filter(|b| !b.trim().is_empty()) {
            return by.trim().to_string();
        }
        if let Some(env) = std::env::var_os("QSHELF_IDENTITY")
            .map(|v| v.to_string_lossy().trim().to_string())
            .filter(|v| !v.is_empty())
        {
            return env;
        }
        let user = crate::platform::current_user();
        format!("{user}@{}", hostname())
    }

    /// Print any warnings the vault or the config raised while opening.
    pub fn report_vault_warnings(&self) {
        for warning in self.vault.warnings() {
            eprintln!("{} {warning}", self.style.yellow("warning:"));
        }
        for warning in &self.config.warnings {
            eprintln!("{} {warning}", self.style.yellow("config:"));
        }
    }

    /// Announce an event on every configured channel. Never fails, never
    /// changes the exit code — the quarantine matters more than the
    /// announcement (ADR 0005).
    pub fn announce(&self, event: WarnEvent) {
        self.warner.warn(&event);
    }
}

fn hostname() -> String {
    crate::platform::hostname()
}

/// Width of the label column in every verb's output.
pub const LABEL_WIDTH: usize = 9;

/// A two-column detail line, used by every verb so the output reads as one
/// tool rather than six.
///
/// The label is padded *before* it is styled: padding a string that already
/// carries ANSI escapes counts those escapes as visible characters and ruins
/// the alignment the moment colour is switched on.
/// Update an item's INDEX.md status row AFTER its operation completed.
/// A failure here must never fail the operation: the payload has already
/// moved (or been deleted), and reporting that move as failed would send
/// the operator to retry work that already happened. INDEX.md is a
/// secondary record like the ledger — warn loudly, continue, and let
/// `doctor`/`status` name the drift until the next successful update.
pub fn index_status_or_warn(vault: &Vault, item: &str, status: &str) -> bool {
    match crate::index::set_status(vault, item, status) {
        Ok(found) => found,
        Err(e) => {
            eprintln!(
                "warning: INDEX.md was not updated for {item}: {e} — the operation itself completed; INDEX.md is a secondary record and the manifests remain the truth"
            );
            false
        }
    }
}

pub fn detail(style: &Style, label: &str, value: &str) {
    println!("  {} {value}", style.dim(&format!("{label:<LABEL_WIDTH$}")));
}

/// A JSON string literal, quoted and escaped. Hand-rolled on purpose: the
/// dependency set is vetted and closed (four crates), and two read-only
/// verbs emitting flat objects do not reopen it. Escaping is the whole job —
/// a quarantined path or reason may contain quotes, backslashes, and
/// newlines (qshelf names all three happily), and unescaped output from
/// `list --json` would be worse than no JSON at all.
pub fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Validate a `YYYY-MM-DD` date bound. Shape-only (real digits, real ranges
/// for month and day): the values are compared lexicographically against
/// ISO timestamps, which needs the shape, not a calendar. Anything else is
/// an operator typo better named here than silently matching nothing.
pub fn check_date(value: &str, flag: &str) -> Result<(), crate::error::Error> {
    let bytes = value.as_bytes();
    let well_formed = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit());
    let in_range = well_formed && {
        let month: u32 = value[5..7].parse().unwrap_or(0);
        let day: u32 = value[8..10].parse().unwrap_or(0);
        (1..=12).contains(&month) && (1..=31).contains(&day)
    };
    if in_range {
        Ok(())
    } else {
        Err(crate::error::Error::env(format!(
            "{flag} expects a date as YYYY-MM-DD (got {value:?})"
        )))
    }
}

/// A detail line whose label wants attention rather than recession.
pub fn note(style: &Style, label: &str, value: &str) {
    println!(
        "  {} {value}",
        style.yellow(&format!("{label:<LABEL_WIDTH$}"))
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_explicit_identity_wins_and_is_trimmed() {
        assert_eq!(Ctx::identity(Some("  lane-7  ".into())), "lane-7");
    }

    #[test]
    fn a_blank_identity_falls_through_to_the_environment() {
        // Whatever the environment yields, it is never empty and never blank.
        let resolved = Ctx::identity(Some("   ".into()));
        assert!(!resolved.trim().is_empty());
    }

    #[test]
    fn hostname_is_always_something() {
        assert!(!hostname().is_empty());
    }

    #[test]
    fn json_strings_escape_what_breaks_json() {
        assert_eq!(json_string("plain"), "\"plain\"");
        assert_eq!(json_string("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(json_string("a\\b"), "\"a\\\\b\"");
        assert_eq!(json_string("one\ntwo\rthree\t"), "\"one\\ntwo\\rthree\\t\"");
        assert_eq!(json_string("a\u{1}b"), "\"a\\u0001b\"");
        // Unicode passes through: JSON text is Unicode, and escaping it into
        // \uXXXX would be correct but needless noise in paths people read.
        assert_eq!(json_string("café"), "\"café\"");
    }

    #[test]
    fn date_bounds_are_shape_checked() {
        assert!(check_date("2026-12-09", "--since").is_ok());
        assert!(check_date("2026-13-01", "--since").is_err());
        assert!(check_date("2026-12-32", "--since").is_err());
        assert!(check_date("2026/12/09", "--since").is_err());
        assert!(check_date("2026-12-9", "--since").is_err());
        assert!(check_date("café-date", "--since").is_err());
        let err = check_date("yesterday", "--until").unwrap_err();
        assert!(err.to_string().contains("--until"), "{err}");
    }
}
