//! The verbs.
//!
//! Every verb follows the same shape, which is the shape Rule 32 demands:
//! resolve → validate (read-only, evaluated) → mutate (alone) → record. The
//! mutating step of each verb is a single call, and nothing after it can fail
//! in a way that leaves the vault inconsistent — the ledger is updated last
//! because the manifests, not the ledger, are the truth.

pub mod close;
pub mod list;
pub mod put;
pub mod reindex;
pub mod restore;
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
        let user = std::env::var("USER")
            .ok()
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| "unknown-user".to_string());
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
    if let Some(h) = std::env::var_os("HOSTNAME")
        .map(|v| v.to_string_lossy().trim().to_string())
        .filter(|v| !v.is_empty())
    {
        return h;
    }
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_string())
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown-host".to_string())
}

/// Width of the label column in every verb's output.
pub const LABEL_WIDTH: usize = 9;

/// A two-column detail line, used by every verb so the output reads as one
/// tool rather than six.
///
/// The label is padded *before* it is styled: padding a string that already
/// carries ANSI escapes counts those escapes as visible characters and ruins
/// the alignment the moment colour is switched on.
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
}
