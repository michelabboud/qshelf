//! Error type and process exit codes.
//!
//! `qshelf` distinguishes three failure classes because callers — humans and
//! agents alike — need to react differently to each:
//!
//! * a **refusal** means the tool did nothing and the operator asked for
//!   something the laws forbid (exit 2);
//! * an **integrity** failure means data did not match its recorded hash, which
//!   is never routine and always worth stopping over (exit 3);
//! * everything else is an ordinary I/O or environment failure (exit 1).

use std::fmt;
use std::io;
use std::path::Path;

use crate::laws::Law;

pub type Result<T> = std::result::Result<T, Error>;

/// Exit code for a refusal: the operation was forbidden and nothing was done.
pub const EXIT_REFUSED: i32 = 2;
/// Exit code for an integrity failure: hashes disagreed.
pub const EXIT_INTEGRITY: i32 = 3;
/// Exit code for I/O and environment failures.
pub const EXIT_ERROR: i32 = 1;

#[derive(Debug)]
pub enum Error {
    /// The laws forbid this. Nothing was mutated.
    Refused {
        law: Law,
        subject: String,
        /// Optional extra context appended after the law statement.
        detail: Option<String>,
    },
    /// Data did not match its recorded hash.
    Integrity {
        law: Law,
        subject: String,
        expected: String,
        actual: String,
    },
    /// An I/O operation failed; `context` says what we were trying to do.
    Io { context: String, source: io::Error },
    /// The environment is not usable (no home directory, unreadable manifest,
    /// and similar situations that are nobody's fault in particular).
    Env(String),
    /// A cross-filesystem copy was verified and PUBLISHED, and only the removal
    /// of the original then failed.
    ///
    /// A distinct variant rather than a message, because a caller's cleanup
    /// must be able to tell this apart from "nothing happened". Treating it as
    /// the latter is what deleted the manifest of a surviving payload in
    /// v0.2.1 (fable's V1).
    Published {
        dest: String,
        source: String,
        detail: String,
    },
}

impl Error {
    pub fn refused(law: Law, subject: impl AsRef<Path>) -> Self {
        Error::Refused {
            law,
            subject: subject.as_ref().display().to_string(),
            detail: None,
        }
    }

    pub fn refused_str(law: Law, subject: impl Into<String>) -> Self {
        Error::Refused {
            law,
            subject: subject.into(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, extra: impl Into<String>) -> Self {
        if let Error::Refused { detail, .. } = &mut self {
            *detail = Some(extra.into());
        }
        self
    }

    pub fn io(context: impl Into<String>, source: io::Error) -> Self {
        Error::Io {
            context: context.into(),
            source,
        }
    }

    pub fn env(msg: impl Into<String>) -> Self {
        Error::Env(msg.into())
    }

    /// The law this error enforces, when it enforces one.
    pub fn law(&self) -> Option<Law> {
        match self {
            Error::Refused { law, .. } | Error::Integrity { law, .. } => Some(*law),
            _ => None,
        }
    }

    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Refused { .. } => EXIT_REFUSED,
            Error::Integrity { .. } => EXIT_INTEGRITY,
            Error::Io { .. } | Error::Env(_) | Error::Published { .. } => EXIT_ERROR,
        }
    }
}

impl fmt::Display for Error {
    /// Refusals are deliberately a single line: subject, then the law that
    /// forbade it, then where that law is written down.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused {
                law,
                subject,
                detail,
            } => {
                write!(
                    f,
                    "refused: {subject} — {} [law: {} · {}]",
                    law.statement, law.id, law.source
                )?;
                if let Some(detail) = detail {
                    write!(f, " ({detail})")?;
                }
                Ok(())
            }
            Error::Integrity {
                law,
                subject,
                expected,
                actual,
            } => write!(
                f,
                "integrity failure: {subject} — {} [law: {} · {}] recorded {expected}, found {actual}",
                law.statement, law.id, law.source
            ),
            Error::Published {
                dest,
                source,
                detail,
            } => write!(
                f,
                "THE COPY ALREADY HAPPENED — a verified copy is now at {dest}, its MANIFEST.md \
                 is intact beside it, and removing the original at {source} failed: {detail}. \
                 Nothing is lost: both may exist. Inspect the original before doing anything \
                 else; qshelf will not touch either path again."
            ),
            Error::Io { context, source } => write!(f, "error: {context}: {source}"),
            Error::Env(msg) => write!(f, "error: {msg}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Attach context to an [`io::Error`] without a helper crate.
pub trait IoContext<T> {
    fn ctx(self, context: impl Into<String>) -> Result<T>;
}

impl<T> IoContext<T> for std::result::Result<T, io::Error> {
    fn ctx(self, context: impl Into<String>) -> Result<T> {
        self.map_err(|e| Error::io(context, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::laws;

    #[test]
    fn refusal_is_one_line_and_names_its_law() {
        let e = Error::refused(laws::NOT_IN_TMP, "/tmp/x");
        let rendered = e.to_string();
        assert!(!rendered.contains('\n'), "refusals must be one line");
        assert!(rendered.starts_with("refused: /tmp/x"));
        assert!(rendered.contains("not-in-tmp"));
        assert_eq!(e.exit_code(), EXIT_REFUSED);
    }

    #[test]
    fn integrity_failure_has_its_own_exit_code() {
        let e = Error::Integrity {
            law: laws::PAYLOAD_INTEGRITY,
            subject: "payload/x".into(),
            expected: "aaa".into(),
            actual: "bbb".into(),
        };
        assert_eq!(e.exit_code(), EXIT_INTEGRITY);
        assert!(e.to_string().contains("recorded aaa, found bbb"));
    }

    #[test]
    fn io_errors_carry_context_and_source() {
        let e = Error::io(
            "reading INDEX.md",
            io::Error::new(io::ErrorKind::NotFound, "nope"),
        );
        assert_eq!(e.exit_code(), EXIT_ERROR);
        assert!(e.to_string().contains("reading INDEX.md"));
        assert!(std::error::Error::source(&e).is_some());
    }
}
