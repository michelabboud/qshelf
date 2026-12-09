# telefox CLI fixture — measured 2026-08-15

**Verdict: there is no `telefox` CLI to measure.** The telefox backend
therefore ships **disabled by default**, with the integration point complete
and the invocation supplied by the operator. Nothing about telefox's command
line has been guessed.

## What was asked for

The v0.2.0 brief: *"MEASURE FIRST — run `telefox --help` (and subcommand help)
and design against what it actually accepts, capture the fixture here. If
telefox is absent or its send syntax cannot be established from its own help,
the backend ships DISABLED-BY-DEFAULT with the integration point complete and
the fixture report stating exactly what was missing — never guess a CLI's
syntax."*

## What was measured

```
$ command -v telefox
$ echo $?
1
$ ls -la ~/.cargo/bin/ | grep -i telefox
(no output)
$ ls /home/you/projects/telefox/target/release/telefox
ls: cannot access '/home/you/projects/telefox/target/release/telefox': No such file or directory
```

`telefox --help` **could not be run**: no such executable exists on `PATH`, in
`~/.cargo/bin`, or as a built artifact in the project's `target/`.

The project itself is a Cargo **workspace of libraries**:

```
$ head -12 ~/projects/telefox/Cargo.toml
[workspace]
resolver = "3"
members = [
    "crates/telefox",
    "crates/telefox-bot",
    "crates/telefox-client",
    "crates/telefox-codegen",
    "crates/telefox-selftest",
    "crates/telefox-spec",
    "crates/telefox-types",
    "xtask",
]
```

No member declares a `[[bin]]` target:

```
$ for c in crates/*/Cargo.toml; do grep -A3 '^\[\[bin\]\]' "$c"; done
(no output — no member declares a binary target)

$ find crates -name main.rs
crates/telefox-selftest/src/main.rs
```

The single `main.rs` belongs to `telefox-selftest`, a development tool, not a
message-sending CLI. The two binaries present in `target/debug` are
`telefox-codegen` and `telefox-selftest` — both internal.

telefox's own README is explicit that the sending surface does not exist yet:

```
$ sed -n '128,133p' ~/projects/telefox/README.md
## Quickstart (illustrative only — not yet available)

The following shows the *intended* shape of the finished API. It does not
compile today: the `telefox` facade and `telefox-bot` (the typed methods) do
not exist yet. `telefox-client` does — it is what this would sit on.
```

Workspace version at measurement time: `0.31.0` in `Cargo.toml`, `0.31.1` in
`VERSION`.

## What was built instead

Guessing `telefox send --chat X --text Y` would have produced an integration
that looks finished and silently fails — or worse, one that appears to work
against a future CLI with different semantics. So the backend takes the
invocation from the operator:

```toml
[warn]
backend = "telefox"

[warn.telefox]
command = "telefox"
target  = "dm:michel"
args    = ["send", "--to", "{target}", "--stdin"]
```

- `{target}` is substituted from the `target` field.
- `{message}` is substituted with the warning line if it appears in `args`.
- **If `{message}` does not appear, the warning is written to the child's
  stdin** — which is also the better default, since `argv` is world-readable
  via `ps` and a warning line carries file paths.
- `args = []` (or no `[warn.telefox]` table at all) leaves the backend inert.
  It says so in `qshelf status` — `telefox → <target> (DISABLED: no args
  template configured)` — and refuses at send time with a message naming this
  report. It does not fall silent, and it does not guess.

Everything downstream of the template is finished and tested: process spawn,
`{target}`/`{message}` substitution, the stdin path, exit-status handling,
failure isolation (a broken channel never fails a quarantine), and the
one-direction guarantee (child stdout/stderr are `Stdio::null`, and only the
`ExitStatus` is consulted).

## What to do when the CLI exists

1. Run `telefox --help` and the relevant subcommand's help.
2. Append the captured output to this report, dated.
3. Write the `args` template into `~/.quarantine/config.toml`.

No qshelf code change is required. If the real CLI turns out to need something
the template cannot express — an environment variable for a token, say, or a
JSON body on stdin — that is a small, well-scoped change to
`TelefoxBackend::expand`, and this report is where the reason for it belongs.

## Tests standing in for the absent CLI

Because the real binary is unavailable, the integration is tested against
stand-ins that exercise the same code paths (`tests/warn_channel.rs`):

| test | stand-in | proves |
|---|---|---|
| `a_configured_backend_receives_the_message_on_stdin` | `sh -c 'cat >> file'` | the message really reaches the child's stdin, and carries no payload contents |
| `a_target_placeholder_is_substituted_into_the_argument_template` | `sh -c 'printf %s "$0" >> file'` | `{target}` is expanded into argv correctly |
| `a_failing_warning_never_fails_the_quarantine` | a command that does not exist | a broken channel is loud and harmless |
| `a_telefox_backend_without_a_template_says_so_and_refuses_to_guess` | no template | the disabled state names itself in `status` and refuses at send time |

These are honest stand-ins, not mocks of telefox: they are real processes,
receiving the real bytes qshelf would send, through the real spawn path. What
they cannot prove is that telefox accepts those bytes — which is precisely
what this report says is unknown.
