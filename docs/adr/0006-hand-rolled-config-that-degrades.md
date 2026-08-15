# 0006 — Keep the hand-rolled config parser, and make rejection harmless

- **Status:** Accepted
- **Date:** 2026-08-15
- **Deciders:** Michel's orchestrator (ruling), implementing lane
- **Supersedes nothing.** Extends the reasoning in
  [ADR 0003](0003-two-dependencies-and-hand-rolled-utc.md)

## Context

Two independent reviews of v0.2.0 examined `src/config.rs` and disagreed about
what to do with it.

**Codex** wanted it replaced with `toml` plus `serde`: a strict schema with
unknown-field rejection, duplicate fields failing, and — separately — invalid
configuration degrading to stderr-only rather than aborting `put`.

**Fable** wanted it kept, with roughly ten lines of hardening, and made the
sharper observation about why it was dangerous. Its verdict on the parser was
that refuse-by-line-number was real *for the grammar* — no construct was
silently skipped — but not airtight *structurally*: duplicate keys and
duplicate table headers were silently merged rather than rejected, and
`[warning]` instead of `[warn]` was ignored in full, quietly disabling the very
channel the operator thought they had configured.

Both instruments, independently, found the thing that actually mattered more
than either verdict: **a malformed config aborted every verb, including
`restore`.** Measured — `put`, `restore`, `list` and `status` all exit 1 on
`[warn]\nretries = 3`. A file whose only job is choosing where warning lines go
could lock an operator out of their own vault, and out of recovery, at 3am. It
was also self-concealing: the tool that would have explained the problem was
the one refusing to run.

## Decision

**Keep the hand-rolled parser. Harden it. Make rejection harmless.**

The orchestrator's ruling, and the reasoning this ADR records:

1. **A rescue tool wants fewer dependencies.** `qshelf` exists to be usable on
   a bad day, on whatever machine needs it, for years. `toml` + `serde` +
   `serde_derive` + `toml_edit` + `winnow` is a large addition for one section
   of one optional file — particularly beside the C compiler `rusqlite` already
   requires (ADR 0004).
2. **Degrade-not-abort removes the parser's danger entirely.** This is the
   crux. The argument for a battle-tested parser is that a bespoke one might
   mis-handle input. Once a mis-handled config cannot do anything worse than
   fall back to stderr-only warnings and print why, the blast radius of a
   parser bug is a warning going to the wrong place. That is a very different
   risk from the one `toml` would be buying down.
3. **The hardening is the part that was actually missing**, and it is small:
   duplicate keys rejected, duplicate table headers rejected, unknown tables
   rejected — all by line number, all matching what real TOML does.

So the parser now rejects, strictly, everything the reviews named — and every
rejection produces a loud stderr warning plus defaults, never a failed command:

```
config: /home/michel/.quarantine/config.toml is not usable: line 2: `stderr`
must be a quoted string — qshelf's config has no bare values, numbers, booleans
or dates — continuing with stderr-only warnings; every verb still works, and
nothing else reads this file
```

`Config::load_or_degrade` **cannot fail** — it returns `Config`, not
`Result<Config>`, so there is no error for a caller to propagate into a failed
quarantine. `Config::load_strict` is kept for tests and for a future
`qshelf config check` verb.

## Alternatives rejected

**Take `toml` + `serde` with a strict schema** (codex's recommendation).
Rejected on dependency grounds, not on quality grounds — it is the more
conventional choice and would be the right one if the config surface grew. ADR
0003's rule applies unchanged and is repeated here: **if the config grows past
this subset, take `toml`; do not grow the parser.** The subset is two tables
and five keys, and it is meant to stay that size.

**Keep aborting on a bad config, on the grounds that a misconfigured tool
should not run.** Rejected, and it is worth being explicit about why, because
it sounds like the careful position. It is exactly backwards for this tool: the
config governs *announcements*, and the operation it was blocking was
*recovery*. A tool that refuses to give a file back because a notification
setting has a typo has confused its own priorities. ADR 0005 already said the
announcement must never block the work; v0.2.0 simply had a hole where the
config was read.

**Degrade silently.** Rejected — that is how `[warning]` disabled a channel
nobody noticed. Degradation is always loud.

## Consequences

- No new dependencies. The tree stays at `clap`, `sha2`, `rusqlite`, `libc`.
- A config error is visible on every command until it is fixed, which is mildly
  noisy and deliberately so: it is a warning about the warning channel.
- The parser is now stricter than v0.2.0's about structure while being less
  fatal about it — a combination worth stating plainly, since "stricter" and
  "safer" usually pull the other way.
- `qshelf status` remains the one place that describes the resulting channel,
  so an operator can always see what the degradation left them with.
- If a future key needs a type this subset does not have (a number, a boolean),
  that is the signal to take `toml` rather than to add a case.
