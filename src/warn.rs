//! The warning channel — the tool announcing itself.
//!
//! Michel's ruling: *"store, warn, restore and purge"*. A quarantine that does
//! not announce itself is a silent failure — the file is safe, but nobody
//! knows it moved, and the close-out report that `QUARANTINE.md` §4 requires
//! depends on somebody remembering.
//!
//! # One direction, structurally
//!
//! The warning channel is **outbound only**, and that is enforced by the types
//! rather than by discipline (ADR 0005). [`WarnBackend::send`] returns
//! `Result<(), WarnError>`: there is no response type anywhere in this module,
//! so there is nothing for a caller to receive, parse, or act on. The telefox
//! backend spawns its child with stdout and stderr set to
//! [`std::process::Stdio::null`] and consults only the [`std::process::ExitStatus`],
//! which carries no bytes from the child at all.
//!
//! A warning channel that can be read from is a control channel waiting to
//! happen. This one cannot become one without adding a type that does not
//! exist.
//!
//! # A warning never blocks the work
//!
//! A failed announcement is reported loudly on stderr and changes nothing else:
//! not the exit code, not the vault, not the operation. The quarantine matters
//! more than the announcement, and an operator whose `telefox` is misconfigured
//! must still be able to set a file aside.

use std::fmt;
use std::process::{Command, Stdio};

use crate::config::{TelefoxConfig, WarnBackendKind};

/// What happened, in the fields a warning is allowed to carry.
///
/// Deliberately not a `&Manifest`: this type exists so that the set of things
/// that can leave the machine is a short, readable list rather than "whatever
/// happened to be in scope". **Contents are not here and must never be added**
/// (Rule 29, `QUARANTINE.md` §1 law 6).
#[derive(Debug, Clone)]
pub struct WarnEvent {
    /// `put`, `restore`, or `close --outcome deleted`.
    pub verb: &'static str,
    pub item: String,
    pub original_path: String,
    pub size: u64,
    /// Full hash; the rendered line shortens it.
    pub sha256: String,
    pub reason: String,
    pub by: String,
    /// Extra clause for the verb, e.g. where a restore landed.
    pub detail: Option<String>,
}

impl WarnEvent {
    /// The one line. Name, path, size, short hash, reason, who — never a byte
    /// of content.
    pub fn render(&self) -> String {
        let short = if self.sha256.len() >= 12 {
            &self.sha256[..12]
        } else {
            &self.sha256
        };
        let mut line = format!(
            "qshelf {}: {} · {} · {} · sha256:{} · by {} · reason: {}",
            self.verb,
            self.item,
            self.original_path,
            crate::timefmt::fmt_size(self.size),
            short,
            self.by,
            one_line(&self.reason),
        );
        if let Some(detail) = &self.detail {
            line.push_str(&format!(" · {}", one_line(detail)));
        }
        line
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug)]
pub enum WarnError {
    /// The backend is configured but not usable, and why.
    Unusable(String),
    /// The backend ran and reported failure.
    Failed(String),
}

impl fmt::Display for WarnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WarnError::Unusable(why) => write!(f, "{why}"),
            WarnError::Failed(why) => write!(f, "{why}"),
        }
    }
}

/// A place a warning can go.
///
/// One method, returning nothing. There is no `receive`, no `poll`, and no
/// type in this module that could carry a message inwards.
pub trait WarnBackend {
    fn send(&self, event: &WarnEvent) -> Result<(), WarnError>;
    /// How this channel describes itself in `qshelf status`.
    fn describe(&self) -> String;
}

/// Always on. `QUARANTINE.md` §4 puts the manifest first and the close-out
/// report second; this is the line that makes the second one possible.
pub struct StderrBackend;

impl WarnBackend for StderrBackend {
    fn send(&self, event: &WarnEvent) -> Result<(), WarnError> {
        eprintln!("{}", event.render());
        Ok(())
    }

    fn describe(&self) -> String {
        "stderr only".to_string()
    }
}

/// Shells out to an operator-specified command.
///
/// **qshelf does not know telefox's syntax and refuses to guess it.** At the
/// time of writing, telefox (`~/projects/telefox`) is a Rust *library*
/// workspace with no `telefox` binary at all — see
/// `docs/reports/0003-telefox-fixture.md` for the measurement. So the
/// invocation is supplied by the operator, in the config, as an argument
/// template. When the CLI exists, filling that template in is the whole
/// integration; nothing here needs to change.
pub struct TelefoxBackend {
    config: TelefoxConfig,
}

impl TelefoxBackend {
    pub fn new(config: TelefoxConfig) -> Self {
        TelefoxBackend { config }
    }

    /// Substitute `{target}` and `{message}` in the argument template.
    fn expand(&self, event: &WarnEvent) -> (Vec<String>, Option<String>) {
        let message = event.render();
        let mut args = Vec::with_capacity(self.config.args.len());
        let mut used_message_placeholder = false;
        for arg in &self.config.args {
            if arg.contains("{message}") {
                used_message_placeholder = true;
            }
            args.push(
                arg.replace("{target}", &self.config.target)
                    .replace("{message}", &message),
            );
        }
        // No `{message}` in the template means the message goes on stdin —
        // which is also the better default, since argv is world-readable in
        // `ps` and a warning line carries paths.
        let stdin = (!used_message_placeholder).then_some(message);
        (args, stdin)
    }
}

impl WarnBackend for TelefoxBackend {
    fn send(&self, event: &WarnEvent) -> Result<(), WarnError> {
        if self.config.args.is_empty() {
            return Err(WarnError::Unusable(format!(
                "[warn.telefox] has no `args` template, and qshelf will not guess `{}`'s syntax \
                 (see docs/reports/0003-telefox-fixture.md)",
                self.config.command
            )));
        }

        let (args, stdin_payload) = self.expand(event);
        let mut command = Command::new(&self.config.command);
        command
            .args(&args)
            // ONE DIRECTION: the child's output is discarded at the OS level,
            // not read and thrown away. Nothing it writes can reach this
            // process, so nothing it writes can influence it.
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .stdin(if stdin_payload.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            });

        let mut child = command.spawn().map_err(|e| {
            WarnError::Unusable(format!("could not run `{}`: {e}", self.config.command))
        })?;

        if let Some(payload) = stdin_payload {
            use std::io::Write as _;
            if let Some(mut pipe) = child.stdin.take() {
                let _ = pipe.write_all(payload.as_bytes());
                let _ = pipe.write_all(b"\n");
                // Dropping the pipe closes it, which the child needs to see.
            }
        }

        // `status()` yields an ExitStatus — an integer. Not `output()`, which
        // would hand this process bytes the child chose.
        let status = child.wait().map_err(|e| {
            WarnError::Failed(format!("waiting for `{}` failed: {e}", self.config.command))
        })?;

        if status.success() {
            Ok(())
        } else {
            Err(WarnError::Failed(format!(
                "`{}` exited with {}",
                self.config.command,
                status
                    .code()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "a signal".into())
            )))
        }
    }

    fn describe(&self) -> String {
        if self.config.args.is_empty() {
            format!(
                "telefox → {} (DISABLED: no `args` template configured)",
                self.config.target
            )
        } else {
            format!("telefox → {}", self.config.target)
        }
    }
}

/// The channel in use, built from the vault's config.
pub struct Warner {
    backends: Vec<Box<dyn WarnBackend>>,
}

impl Warner {
    /// stderr is always present; a configured backend is added beside it, never
    /// instead of it. The local record must not depend on a remote one.
    pub fn from_config(config: &crate::config::WarnConfig) -> Self {
        let mut backends: Vec<Box<dyn WarnBackend>> = vec![Box::new(StderrBackend)];
        match config.backend {
            WarnBackendKind::Stderr => {}
            WarnBackendKind::Telefox => {
                backends.push(Box::new(TelefoxBackend::new(config.telefox.clone())));
            }
        }
        Warner { backends }
    }

    /// Announce. Never fails: a warning that could fail an operation would be
    /// a warning that can lose a file.
    pub fn warn(&self, event: &WarnEvent) {
        for backend in &self.backends {
            if let Err(e) = backend.send(event) {
                // Loud, and only that. The exit code is untouched, the vault is
                // untouched, and the operation stands.
                eprintln!(
                    "warning: the {} warning channel failed: {e} — THE QUARANTINE ITSELF SUCCEEDED; \
                     announce it by hand (QUARANTINE.md §4)",
                    backend.describe()
                );
            }
        }
    }

    /// The line `qshelf status` prints. Absence names itself here, once, rather
    /// than nagging at every operation.
    pub fn describe(&self) -> String {
        self.backends
            .iter()
            .map(|b| b.describe())
            .collect::<Vec<_>>()
            .join(" + ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> WarnEvent {
        WarnEvent {
            verb: "put",
            item: "2026-08-15_x_gate10_01".into(),
            original_path: "/home/michel/projects/x/.env".into(),
            size: 956,
            sha256: "64c496087e2ae9f45512a595b504564defd59d2e04a518e702c99055cdd167d2".into(),
            reason: "the mtime\ncontradicts the story".into(),
            by: "test-lane".into(),
            detail: None,
        }
    }

    #[test]
    fn a_warning_is_one_line_and_carries_no_contents() {
        let line = event().render();
        assert!(!line.contains('\n'), "a warning is one line: {line}");
        assert!(line.contains("2026-08-15_x_gate10_01"));
        assert!(line.contains("/home/michel/projects/x/.env"));
        assert!(line.contains("956 B"));
        assert!(line.contains("sha256:64c496087e2a"), "{line}");
        assert!(
            !line.contains("64c496087e2ae9f45512a595b504564defd59d2e04a518e702c99055cdd167d2"),
            "the hash is shortened, not pasted whole"
        );
        assert!(line.contains("by test-lane"));
        assert!(line.contains("the mtime contradicts the story"));
    }

    #[test]
    fn a_short_hash_is_not_sliced_out_of_bounds() {
        let mut e = event();
        e.sha256 = "abc".into();
        assert!(e.render().contains("sha256:abc"));
        e.sha256 = String::new();
        assert!(e.render().contains("sha256:"));
    }

    #[test]
    fn the_message_goes_on_stdin_unless_the_template_asks_for_it() {
        let backend = TelefoxBackend::new(TelefoxConfig {
            command: "telefox".into(),
            target: "dm:michel".into(),
            args: vec!["send".into(), "--chat".into(), "{target}".into()],
        });
        let (args, stdin) = backend.expand(&event());
        assert_eq!(args, vec!["send", "--chat", "dm:michel"]);
        assert!(stdin.is_some(), "no {{message}} placeholder means stdin");

        let backend = TelefoxBackend::new(TelefoxConfig {
            command: "telefox".into(),
            target: "dm:michel".into(),
            args: vec!["send".into(), "{target}".into(), "{message}".into()],
        });
        let (args, stdin) = backend.expand(&event());
        assert_eq!(args[1], "dm:michel");
        assert!(args[2].contains("2026-08-15_x_gate10_01"));
        assert!(stdin.is_none(), "an explicit placeholder means no stdin");
    }

    #[test]
    fn an_unconfigured_telefox_backend_refuses_rather_than_guessing() {
        let backend = TelefoxBackend::new(TelefoxConfig {
            command: "telefox".into(),
            target: "dm:michel".into(),
            args: Vec::new(),
        });
        let err = backend.send(&event()).unwrap_err();
        assert!(matches!(err, WarnError::Unusable(_)));
        assert!(err.to_string().contains("will not guess"));
        assert!(backend.describe().contains("DISABLED"));
    }

    #[test]
    fn a_failing_backend_never_becomes_an_operation_failure() {
        // `warn` returns (); there is no error for a caller to propagate, which
        // is the point — a broken announcement must not undo a quarantine.
        let warner = Warner {
            backends: vec![Box::new(TelefoxBackend::new(TelefoxConfig {
                command: "qshelf-no-such-command-exists".into(),
                target: "x".into(),
                args: vec!["{message}".into()],
            }))],
        };
        warner.warn(&event());
    }

    #[test]
    fn stderr_is_always_in_the_channel_list() {
        let config = crate::config::WarnConfig {
            backend: WarnBackendKind::Telefox,
            telefox: TelefoxConfig {
                command: "telefox".into(),
                target: "dm:michel".into(),
                args: vec!["send".into()],
            },
        };
        let warner = Warner::from_config(&config);
        assert!(warner.describe().starts_with("stderr only"));
        assert!(warner.describe().contains("telefox → dm:michel"));
    }
}
