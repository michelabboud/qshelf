//! `~/.quarantine/config.toml` — the only configuration the vault has.
//!
//! Absent config means stderr-only warnings, which is the shape every vault
//! starts in. The file is never written by qshelf; it is the operator's.
//!
//! # Why a hand-written parser
//!
//! The accepted grammar is a deliberately tiny subset of TOML: comments,
//! `[table]` and `[table.sub]` headers, `key = "string"`, and
//! `key = ["a", "b"]` on one line. That is the whole config surface, and it is
//! unlikely to grow much, so it did not seem worth `toml` + `serde` +
//! `toml_edit` + `winnow` beside the C compiler that `rusqlite` already brings.
//!
//! The safety property that makes this defensible is that the parser
//! **refuses what it does not understand**, naming the line. It never skips a
//! construct silently, so an operator who writes valid TOML that this subset
//! does not cover gets told so at the top of the very next command — rather
//! than a warning channel that quietly does something other than what the file
//! says. If the config surface ever grows past this subset, take `toml`; do
//! not grow the parser.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{Error, Result};

/// Where warnings go, beyond the always-on stderr line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WarnBackendKind {
    #[default]
    Stderr,
    Telefox,
}

#[derive(Debug, Clone)]
pub struct TelefoxConfig {
    /// Executable to run, resolved on `PATH`.
    pub command: String,
    /// Substituted for `{target}` in the argument template.
    pub target: String,
    /// The full argument list. `{target}` and `{message}` are substituted; if
    /// no `{message}` appears, the warning goes to the child's stdin instead.
    ///
    /// Empty means the backend is inert: qshelf does not know telefox's
    /// command line and will not invent one.
    pub args: Vec<String>,
    /// How long to wait for the backend before killing it. A wedged or
    /// network-blocked backend must not pin the lane after the quarantine is
    /// already durably done.
    pub timeout_secs: u64,
}

/// Default bound on a warning delivery, in seconds.
pub const DEFAULT_WARN_TIMEOUT_SECS: u64 = 10;

impl Default for TelefoxConfig {
    fn default() -> Self {
        TelefoxConfig {
            command: "telefox".to_string(),
            target: String::new(),
            args: Vec::new(),
            timeout_secs: DEFAULT_WARN_TIMEOUT_SECS,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct WarnConfig {
    pub backend: WarnBackendKind,
    pub telefox: TelefoxConfig,
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub warn: WarnConfig,
    /// Non-fatal complaints raised while reading the file, surfaced by the
    /// caller. An unreadable config must not stop someone quarantining a file.
    pub warnings: Vec<String>,
}

impl Config {
    pub const FILE_NAME: &'static str = "config.toml";

    /// Read the vault's config, degrading to defaults on any problem.
    ///
    /// **This function cannot fail.** A malformed, unreadable or
    /// permission-denied config yields stderr-only warnings plus a loud entry
    /// in `warnings`, and every verb proceeds. The alternative — what v0.2.0
    /// did — was that a fat-fingered bare value in an optional notification
    /// file locked the operator out of `restore` at 3am, which is precisely
    /// the shape of failure this tool exists to prevent (ADR 0006).
    pub fn load_or_degrade(vault_root: &Path) -> Config {
        let path = vault_root.join(Self::FILE_NAME);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Config::default(),
            Err(e) => {
                let mut config = Config::default();
                config.warnings.push(format!(
                    "{} could not be read ({e}) — continuing with stderr-only warnings; \
                     every verb still works",
                    path.display()
                ));
                return config;
            }
        };
        match Self::parse(&text) {
            Ok(config) => config,
            Err(e) => {
                let mut config = Config::default();
                config.warnings.push(format!(
                    "{} is not usable: {e} — continuing with stderr-only warnings; \
                     every verb still works, and nothing else reads this file",
                    path.display()
                ));
                config
            }
        }
    }

    /// Strict read, for tests and for a future `qshelf config check` verb.
    /// Production code uses [`Config::load_or_degrade`].
    pub fn load_strict(vault_root: &Path) -> Result<Config> {
        let path = vault_root.join(Self::FILE_NAME);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(Error::io(format!("reading {}", path.display()), e)),
        };
        Self::parse(&text).map_err(|e| Error::env(format!("{}: {e}", path.display())))
    }

    pub fn parse(text: &str) -> std::result::Result<Config, String> {
        let tables = parse_tables(text)?;
        let mut config = Config::default();

        if let Some(warn) = tables.get("warn") {
            for key in warn.keys() {
                if key != "backend" {
                    config
                        .warnings
                        .push(format!("[warn] has an unknown key `{key}`, ignored"));
                }
            }
            if let Some(value) = warn.get("backend") {
                let name = value.as_string("warn.backend")?;
                config.warn.backend = match name.as_str() {
                    "stderr" => WarnBackendKind::Stderr,
                    "telefox" => WarnBackendKind::Telefox,
                    other => {
                        return Err(format!(
                            "[warn] backend = \"{other}\" is not a backend; use \"stderr\" or \"telefox\""
                        ));
                    }
                };
            }
        }

        if let Some(telefox) = tables.get("warn.telefox") {
            for key in telefox.keys() {
                if !matches!(key.as_str(), "command" | "target" | "args" | "timeout_secs") {
                    config.warnings.push(format!(
                        "[warn.telefox] has an unknown key `{key}`, ignored"
                    ));
                }
            }
            if let Some(value) = telefox.get("command") {
                config.warn.telefox.command = value.as_string("warn.telefox.command")?;
            }
            if let Some(value) = telefox.get("target") {
                config.warn.telefox.target = value.as_string("warn.telefox.target")?;
            }
            if let Some(value) = telefox.get("args") {
                let args = value.as_array("warn.telefox.args")?;
                // Q8: argv is world-readable through `ps`, and a warning line
                // carries paths and the operator's reason. stdin is the only
                // message channel; a template asking for the message in argv
                // is a configuration error, not a supported mode.
                if args.iter().any(|a| a.contains("{message}")) {
                    return Err(
                        "[warn.telefox] args must not contain `{message}`: the warning is \
                         written to the backend's stdin, because argv is readable by every \
                         process on the machine through `ps`"
                            .to_string(),
                    );
                }
                config.warn.telefox.args = args;
            }
            if let Some(value) = telefox.get("timeout_secs") {
                let raw = value.as_string("warn.telefox.timeout_secs")?;
                config.warn.telefox.timeout_secs = raw.parse::<u64>().map_err(|_| {
                    format!(
                        "[warn.telefox] timeout_secs = \"{raw}\" is not a whole number of seconds"
                    )
                })?;
                if config.warn.telefox.timeout_secs == 0 {
                    return Err(
                        "[warn.telefox] timeout_secs must be at least 1 — a zero timeout \
                         would kill every warning before it could be delivered"
                            .to_string(),
                    );
                }
            }
        }

        if config.warn.backend == WarnBackendKind::Telefox && config.warn.telefox.args.is_empty() {
            config.warnings.push(
                "[warn] backend = \"telefox\" but [warn.telefox] has no `args` template, so the \
                 telefox channel is inert — see docs/reports/0003-telefox-fixture.md"
                    .to_string(),
            );
        }
        Ok(config)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Str(String),
    Array(Vec<String>),
}

impl Value {
    fn as_string(&self, key: &str) -> std::result::Result<String, String> {
        match self {
            Value::Str(s) => Ok(s.clone()),
            Value::Array(_) => Err(format!("`{key}` must be a string, not an array")),
        }
    }

    fn as_array(&self, key: &str) -> std::result::Result<Vec<String>, String> {
        match self {
            Value::Array(items) => Ok(items.clone()),
            Value::Str(_) => Err(format!("`{key}` must be an array of strings")),
        }
    }
}

type Table = BTreeMap<String, Value>;

/// The only tables qshelf's config has. Anything else is a typo, and a typo
/// that silently disables a warning channel is worse than an error.
const KNOWN_TABLES: &[&str] = &["warn", "warn.telefox"];

/// Parse the accepted subset, refusing anything else by line number.
fn parse_tables(text: &str) -> std::result::Result<BTreeMap<String, Table>, String> {
    let mut tables: BTreeMap<String, Table> = BTreeMap::new();
    let mut seen_tables: Vec<String> = Vec::new();
    let mut current = String::new();

    for (number, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let at = number + 1;

        if let Some(header) = line.strip_prefix('[') {
            let name = header.strip_suffix(']').ok_or_else(|| {
                format!("line {at}: `{line}` opens a table header but never closes it")
            })?;
            let name = name.trim();
            if name.is_empty() || name.starts_with('[') {
                return Err(format!(
                    "line {at}: `{line}` is not a table header this config understands \
                     (arrays of tables are not part of qshelf's config)"
                ));
            }
            current = name.trim_matches('"').to_string();
            // Duplicate table headers merged silently before; TOML rejects
            // them, and a merged table is a config nobody wrote.
            if seen_tables.contains(&current) {
                return Err(format!(
                    "line {at}: [{current}] appears twice — TOML forbids a duplicate table header"
                ));
            }
            // Unknown tables were previously ignored in full, so `[warning]`
            // instead of `[warn]` silently disabled the configured backend.
            if !KNOWN_TABLES.contains(&current.as_str()) {
                return Err(format!(
                    "line {at}: [{current}] is not a table qshelf's config has; known tables are {}",
                    KNOWN_TABLES.join(", ")
                ));
            }
            seen_tables.push(current.clone());
            tables.entry(current.clone()).or_default();
            continue;
        }

        let (key, value) = line.split_once('=').ok_or_else(|| {
            format!("line {at}: `{line}` is neither a table header nor a `key = value` pair")
        })?;
        let key = key.trim().trim_matches('"').to_string();
        if key.is_empty() {
            return Err(format!("line {at}: a key may not be empty"));
        }
        if current.is_empty() {
            return Err(format!(
                "line {at}: `{key}` sits outside any table; qshelf's config has no top-level keys"
            ));
        }
        let value = parse_value(value.trim(), at)?;
        // Real TOML rejects a duplicate key, and so must this. Silently taking
        // the last one means an operator who edited a file twice gets a config
        // that is neither of the things they wrote.
        if tables.get(&current).is_some_and(|t| t.contains_key(&key)) {
            return Err(format!(
                "line {at}: `{key}` is set twice in [{current}] — TOML forbids a duplicate key, \
                 and qshelf will not guess which one you meant"
            ));
        }
        tables
            .entry(current.clone())
            .or_default()
            .insert(key, value);
    }
    Ok(tables)
}

/// Remove a trailing `#` comment, respecting quotes so a `#` inside a string
/// survives.
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut escaped = false;
    for (i, b) in bytes.iter().enumerate() {
        match b {
            _ if escaped => escaped = false,
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            b'#' if !in_string => return &line[..i],
            _ => {}
        }
    }
    line
}

fn parse_value(raw: &str, at: usize) -> std::result::Result<Value, String> {
    if raw.starts_with('[') {
        let inner = raw.strip_suffix(']').ok_or_else(|| {
            format!(
                "line {at}: an array must open and close on one line \
                 (multi-line arrays are not part of qshelf's config)"
            )
        })?;
        let inner = &inner[1..];
        let mut items = Vec::new();
        for piece in split_top_level(inner) {
            let piece = piece.trim();
            if piece.is_empty() {
                continue;
            }
            items.push(parse_string(piece, at)?);
        }
        return Ok(Value::Array(items));
    }
    Ok(Value::Str(parse_string(raw, at)?))
}

/// Split on commas. The values are strings, and a comma inside one must not
/// split it.
fn split_top_level(input: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut in_string = false;
    let mut escaped = false;
    for (i, ch) in input.char_indices() {
        match ch {
            _ if escaped => escaped = false,
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            ',' if !in_string => {
                pieces.push(&input[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    pieces.push(&input[start..]);
    pieces
}

fn parse_string(raw: &str, at: usize) -> std::result::Result<String, String> {
    let raw = raw.trim();
    if raw.starts_with("'''") || raw.starts_with("\"\"\"") {
        return Err(format!(
            "line {at}: multi-line strings are not part of qshelf's config subset"
        ));
    }
    if let Some(inner) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        // TOML literal string: no escapes at all.
        return Ok(inner.to_string());
    }
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| {
            format!(
                "line {at}: `{raw}` must be a quoted string — qshelf's config has no bare \
                 values, numbers, booleans or dates"
            )
        })?;

    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                return Err(format!(
                    "line {at}: `\\{other}` is not an escape qshelf's config understands"
                ));
            }
            None => return Err(format!("line {at}: a string ends with a lone backslash")),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_config_is_stderr_only() {
        let config = Config::default();
        assert_eq!(config.warn.backend, WarnBackendKind::Stderr);
        assert!(config.warn.telefox.args.is_empty());
    }

    #[test]
    fn a_full_config_parses() {
        let config = Config::parse(
            r#"
# the vault's only configuration
[warn]
backend = "telefox"   # stderr stays on regardless

[warn.telefox]
command = "telefox"
target = "dm:michel"
args = ["send", "--to", "{target}", "--stdin"]
"#,
        )
        .unwrap();
        assert_eq!(config.warn.backend, WarnBackendKind::Telefox);
        assert_eq!(config.warn.telefox.target, "dm:michel");
        assert_eq!(
            config.warn.telefox.args,
            vec!["send", "--to", "{target}", "--stdin"]
        );
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    }

    #[test]
    fn a_telefox_backend_without_a_template_says_it_is_inert() {
        let config = Config::parse("[warn]\nbackend = \"telefox\"\n").unwrap();
        assert_eq!(config.warn.backend, WarnBackendKind::Telefox);
        assert!(
            config.warnings.iter().any(|w| w.contains("inert")),
            "{:?}",
            config.warnings
        );
    }

    #[test]
    fn the_parser_refuses_what_it_does_not_understand_rather_than_ignoring_it() {
        // Each of these is legal TOML that this subset does not cover. Every
        // one must be an error naming its line, never a silent skip.
        for (source, expected) in [
            ("[warn]\nbackend = stderr\n", "quoted string"),
            ("[warn]\nretries = 3\n", "quoted string"),
            ("[warn]\nenabled = true\n", "quoted string"),
            ("[warn]\nbackend = \"\"\"x\"\"\"\n", "multi-line"),
            ("[warn]\nargs = [\n \"a\",\n]\n", "one line"),
            ("[[warn]]\n", "not a table header"),
            ("backend = \"stderr\"\n", "outside any table"),
            ("[warn\nbackend = \"stderr\"\n", "never closes"),
            ("[warn]\nbackend\n", "neither a table header"),
            ("[warn]\nbackend = \"a\\qb\"\n", "not an escape"),
        ] {
            let err = Config::parse(source).unwrap_err();
            assert!(
                err.contains(expected),
                "parsing {source:?} gave {err:?}, expected something about {expected:?}"
            );
        }
    }

    #[test]
    fn an_unknown_backend_name_is_refused_not_defaulted() {
        let err = Config::parse("[warn]\nbackend = \"telegram\"\n").unwrap_err();
        assert!(err.contains("not a backend"), "{err}");
    }

    #[test]
    fn unknown_keys_warn_but_do_not_stop_the_tool() {
        let config = Config::parse("[warn]\nbackend = \"stderr\"\nfuture = \"thing\"\n").unwrap();
        assert_eq!(config.warn.backend, WarnBackendKind::Stderr);
        assert!(config.warnings.iter().any(|w| w.contains("future")));
    }

    #[test]
    fn comments_and_quoting_behave() {
        assert_eq!(strip_comment("a = \"b\" # tail"), "a = \"b\" ");
        assert_eq!(
            strip_comment("a = \"b # not a comment\""),
            "a = \"b # not a comment\""
        );
        let config =
            Config::parse("[warn.telefox]\ntarget = \"chat#42\" # the real one\n").unwrap();
        assert_eq!(config.warn.telefox.target, "chat#42");
    }

    #[test]
    fn literal_strings_and_escapes_both_work() {
        let config =
            Config::parse("[warn.telefox]\nargs = ['--raw\\path', \"--tab\\there\"]\n").unwrap();
        assert_eq!(config.warn.telefox.args[0], r"--raw\path");
        assert_eq!(config.warn.telefox.args[1], "--tab\there");
    }

    #[test]
    fn a_comma_inside_a_string_does_not_split_the_array() {
        let config = Config::parse(
            "[warn.telefox]\nargs = [\"--json\", \"{\\\"a\\\": 1, \\\"b\\\": 2}\"]\n",
        )
        .unwrap();
        assert_eq!(config.warn.telefox.args.len(), 2);
        assert_eq!(config.warn.telefox.args[1], "{\"a\": 1, \"b\": 2}");
    }
}
