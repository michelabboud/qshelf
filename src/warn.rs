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
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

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
        // EVERY field through `one_line`, not just the reason. A file NAME
        // containing a newline forges a second line in the channel Michel
        // reads — and qshelf deliberately supports newline filenames, so no
        // attacker is required, only a suspicious file. v0.2.1's own test
        // asserted "a warning is one line" while putting the newline in
        // `reason`, the one field that was already collapsed.
        let mut line = format!(
            "qshelf {}: {} · {} · {} · sha256:{} · by {} · reason: {}",
            self.verb,
            one_line(&self.item),
            one_line(&self.original_path),
            crate::timefmt::fmt_size(self.size),
            one_line(short),
            one_line(&self.by),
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

    /// Substitute `{target}` in the argument template.
    ///
    /// `{message}` is deliberately NOT substituted — the config parser rejects
    /// it. argv is readable by every process on the machine through `ps`, and
    /// a warning line carries paths and the operator's reason. The message has
    /// exactly one channel: the child's stdin.
    fn expand(&self, event: &WarnEvent) -> (Vec<String>, String) {
        let args = self
            .config
            .args
            .iter()
            .map(|arg| arg.replace("{target}", &self.config.target))
            .collect();
        (args, event.render())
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

        let (args, message) = self.expand(event);
        let mut command = Command::new(&self.config.command);
        command
            .args(&args)
            // ONE DIRECTION: the child's output is discarded at the OS level,
            // not read and thrown away. Nothing it writes can reach this
            // process, so nothing it writes can influence it.
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .stdin(Stdio::piped());

        let mut child = command.spawn().map_err(|e| {
            WarnError::Unusable(format!("could not run `{}`: {e}", self.config.command))
        })?;

        // R6: the write happens on a THREAD, so the deadline below covers it.
        // v0.2.1 called `write_all` synchronously before starting the clock —
        // and a child that never reads its stdin fills the pipe buffer, so the
        // parent blocked in the write, before any timeout logic existed. The
        // wedge that Q8 was raised to kill simply moved one line earlier.
        //
        // A stdin write failure means the backend never received the warning,
        // so it is a failed delivery rather than something to shrug at. It is
        // still non-blocking — every path out of this function is reported and
        // swallowed by `Warner::warn`.
        let writer = child.stdin.take().map(|mut pipe| {
            std::thread::spawn(move || -> std::io::Result<()> {
                use std::io::Write as _;
                pipe.write_all(message.as_bytes())?;
                pipe.write_all(b"\n")?;
                // Dropping the pipe closes it, which the child needs to see.
                Ok(())
            })
        });

        // A bounded wait. ADR 0005 said a warning must never block the work;
        // v0.2.0 made that true of failures and of the exit code but not of
        // wall-clock, so a backend blocked on a network could pin the lane
        // forever AFTER the quarantine was durably done.
        let status =
            match wait_with_timeout(&mut child, Duration::from_secs(self.config.timeout_secs)) {
                Ok(Some(status)) => status,
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(WarnError::Failed(format!(
                        "`{}` did not finish within {}s and was killed",
                        self.config.command, self.config.timeout_secs
                    )));
                }
                Err(e) => {
                    return Err(WarnError::Failed(format!(
                        "waiting for `{}` failed: {e}",
                        self.config.command
                    )));
                }
            };

        // The writer thread is joined only once the child has exited (or been
        // killed), so the pipe is closed either way and the join cannot hang.
        if let Some(handle) = writer {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    return Err(WarnError::Failed(format!(
                        "writing the warning to `{}`'s stdin failed: {e}",
                        self.config.command
                    )));
                }
                Err(_) => {
                    return Err(WarnError::Failed(format!(
                        "the thread writing to `{}`'s stdin panicked",
                        self.config.command
                    )));
                }
            }
        }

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

/// Poll for the child to exit, up to `limit`. `Ok(None)` means the limit
/// expired and the child is still running.
///
/// `try_wait` in a poll loop rather than a signal-based alarm: the process may
/// be in the middle of a quarantine, and installing signal handlers in a
/// safety tool to time out a notification would be a poor trade. The poll
/// interval is short enough to be invisible and long enough not to spin.
fn wait_with_timeout(child: &mut Child, limit: Duration) -> std::io::Result<Option<ExitStatus>> {
    const POLL: Duration = Duration::from_millis(20);
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(POLL);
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
    fn the_message_only_ever_goes_on_stdin() {
        // v0.2.0 let a template put the message in argv. argv is readable by
        // every process on the machine through `ps`, and a warning line
        // carries paths and the operator's reason — so the config parser now
        // rejects `{message}` and this function no longer substitutes it.
        let backend = TelefoxBackend::new(TelefoxConfig {
            command: "telefox".into(),
            target: "dm:michel".into(),
            args: vec!["send".into(), "--chat".into(), "{target}".into()],
            ..TelefoxConfig::default()
        });
        let (args, message) = backend.expand(&event());
        assert_eq!(args, vec!["send", "--chat", "dm:michel"]);
        assert!(message.contains("2026-08-15_x_gate10_01"));

        // A stray `{message}` is left verbatim rather than expanded — it can
        // only reach here if the parser was bypassed, and leaking the literal
        // token is strictly better than leaking the warning into argv.
        let backend = TelefoxBackend::new(TelefoxConfig {
            command: "telefox".into(),
            target: "dm:michel".into(),
            args: vec!["{message}".into()],
            ..TelefoxConfig::default()
        });
        let (args, _) = backend.expand(&event());
        assert_eq!(args, vec!["{message}"], "argv must never carry the warning");
    }

    #[test]
    #[cfg(unix)]
    fn a_hung_backend_is_killed_rather_than_pinning_the_lane() {
        // ADR 0005 said a warning must never block the work. v0.2.0 made that
        // true of failures and of the exit code, but not of wall-clock: a
        // backend blocked on a network pinned the process forever, AFTER the
        // quarantine was durably done.
        let backend = TelefoxBackend::new(TelefoxConfig {
            command: "sleep".into(),
            target: String::new(),
            args: vec!["300".into()],
            timeout_secs: 1,
        });
        let started = std::time::Instant::now();
        let err = backend.send(&event()).unwrap_err();
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(20),
            "the wait must be bounded; took {elapsed:?}"
        );
        assert!(
            err.to_string().contains("did not finish within 1s"),
            "{err}"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_backend_that_finishes_promptly_is_not_killed() {
        // The double must CONSUME its stdin, not merely exit quickly.
        //
        // This test used `true`, which never reads stdin and exits at once —
        // so the writer thread raced the child's exit and lost, taking EPIPE,
        // which `send` correctly reports as a failed delivery. The result was
        // a test whose outcome depended on the scheduler: green in a loaded
        // parallel suite, red 25 times out of 25 when run alone, and red on
        // GitHub's runners, where it was caught. The code was never wrong.
        //
        // `cat` finishes just as promptly and reads what it is given, which is
        // what "a backend that finishes promptly" was always meant to mean.
        // Its stdout is already `Stdio::null()`, so nothing is printed.
        let backend = TelefoxBackend::new(TelefoxConfig {
            command: "cat".into(),
            target: String::new(),
            args: vec!["-".into()],
            timeout_secs: 30,
        });
        let r = backend.send(&event());
        assert!(r.is_ok(), "prompt backend reported failure: {r:?}");
    }

    #[test]
    fn an_unconfigured_telefox_backend_refuses_rather_than_guessing() {
        let backend = TelefoxBackend::new(TelefoxConfig {
            command: "telefox".into(),
            target: "dm:michel".into(),
            args: Vec::new(),
            ..TelefoxConfig::default()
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
                args: vec!["--send".into()],
                ..TelefoxConfig::default()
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
                ..TelefoxConfig::default()
            },
        };
        let warner = Warner::from_config(&config);
        assert!(warner.describe().starts_with("stderr only"));
        assert!(warner.describe().contains("telefox → dm:michel"));
    }
}
