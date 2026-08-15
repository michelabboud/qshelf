# 0005 — The warning channel is outbound only, and inbound is unrepresentable

- **Status:** Accepted
- **Date:** 2026-08-15
- **Deciders:** Michel (dictated ruling), implementing lane
- **Evidence:** [docs/reports/0003-telefox-fixture.md](../reports/0003-telefox-fixture.md)

## Context

Michel's v0.2.0 ruling names four verbs: *"store, warn, restore and purge."*
Warn is the new one, and its reasoning is the same as the tool's: **a
quarantine that does not announce itself is a silent failure.** The file is
safe, but `QUARANTINE.md` §4 requires every quarantined item to appear in the
task's close-out report, and that requirement currently depends on an agent
remembering.

The backend he named is telefox — Telegram. Which is where the second ruling
comes from, dictated:

> **ONE-DIRECTION warning:** the telefox warn path is strictly OUTBOUND —
> qshelf sends notifications and never reads, polls, or accepts anything back
> through telefox/Telegram. No remote verbs, no inbound parsing, ever: the
> warning channel must be structurally incapable of becoming a control
> channel. (Same law-shape as the war room's facts-vs-orders: a host can
> publish state forever while never accepting an order.)

The threat is concrete and worth naming. qshelf can delete files. It runs
unattended, invoked by agents. A channel that could carry a message *in* would
be a channel through which a Telegram account — or anyone who compromises one —
could reach a tool whose job includes destruction. "We just won't implement
receiving" is the same class of assurance as "we just won't combine inspection
and `rm` in one command", and that assurance is why this repository exists.

## Decision

**Inbound is not implemented, not disabled — it is unrepresentable.** Four
structural properties, none of which is a policy that a future edit could
quietly relax:

1. **No response type exists.** `WarnBackend::send` returns
   `Result<(), WarnError>`. There is no type in `src/warn.rs` that can carry a
   message inward, so there is nothing for a caller to receive, parse, or
   dispatch on. Adding inbound support would mean *adding a type*, which is a
   visible act in a diff, not a one-line change of behaviour.
2. **The child's output is discarded by the kernel, not by us.** The telefox
   backend spawns with `.stdout(Stdio::null())` and `.stderr(Stdio::null())`.
   The bytes do not arrive and are then ignored; they never arrive. There is
   no buffer to accidentally start reading.
3. **Only the exit status is consulted.** `child.wait()` yields an
   `ExitStatus` — an integer produced by the kernel, not by the child's
   content. Deliberately not `Command::output()`, which would hand this process
   bytes the child chose. The channel's entire return bandwidth is
   "succeeded" or "did not".
4. **The event type is a fixed field list.** `WarnEvent` carries verb, item,
   original path, size, hash, reason, by-whom, and one detail clause. Not a
   `&Manifest`, not a map — so what can leave the machine is a short list a
   reviewer can read, and payload contents are absent by construction rather
   than by remembering to omit them (Rule 29, `QUARANTINE.md` §1 law 6).

**A warn failure never blocks, rolls back, or changes an exit code.**
`Warner::warn` returns `()`. It is not possible for a caller to propagate a
warning failure into an operation failure, because there is no error to
propagate. A broken channel prints a loud line that says *"THE QUARANTINE
ITSELF SUCCEEDED"* and the exit code stays 0. The quarantine matters more than
the announcement; an operator with a misconfigured Telegram must still be able
to set a file aside.

**stderr is always a channel, never replaced.** A configured backend is added
*beside* stderr, not instead of it. The local record must not depend on a
remote one being reachable.

**Absence names itself once.** `qshelf status` prints the channel — `warn:
stderr only`, or `warn: stderr only + telefox → dm:michel`. Per-operation
nagging about an unconfigured channel is forbidden: a warning that appears on
every command is a warning nobody reads.

## Alternatives rejected

**A Telegram/telefox library dependency instead of shelling out.** Rejected on
this ADR's own logic: a client library is bidirectional by nature — it will
have `get_updates` in its API surface whether or not we call it. Shelling out
to a command whose stdout we null is a narrower, more auditable boundary. It
also happens to sidestep telefox having no usable API yet (report 0003).

**Implementing receive-but-ignore, for symmetry or future use.** Rejected
flatly. Code that receives and discards is one line away from code that
receives and acts, and the line is easy to cross in a hurry.

**Guessing telefox's command line.** Rejected, and the brief demanded it be
rejected. telefox has no CLI at all — a library workspace whose only `main.rs`
is a selftest tool, with a README stating the facade does not exist yet. The
invocation is therefore an operator-supplied argument template
(`{target}`/`{message}`, message on stdin when no placeholder appears), the
backend is inert until that template exists, and `status` says so. Report 0003
records exactly what was missing.

**Making the warning failure fatal, so a missed announcement cannot go
unnoticed.** Tempting, and wrong. It would mean a Telegram outage could stop an
agent quarantining a file — turning the safety tool off exactly when someone is
trying to use it. The manifest and the stderr line are the durable record;
telefox is a convenience on top.

## Consequences

- qshelf can never be driven remotely through this channel. If remote control
  is ever wanted, it needs a different mechanism, a different ADR, and a
  security review of its own — which is the intended friction.
- The telefox backend cannot report *why* it failed beyond an exit code, since
  the child's stderr is discarded. This is a deliberate loss of diagnostics in
  exchange for the guarantee; an operator debugging a template runs the command
  by hand.
- Warnings go to stderr, so a caller redirecting stderr loses them. Documented;
  the manifest remains the durable record either way.
- Adding a third backend means implementing one trait method that returns
  nothing. The shape holds for whatever comes next.
