# 0002 — Validation-before-mutation is enforced by the type system

- **Status:** Accepted
- **Date:** 2026-08-15
- **Deciders:** Michel (owner), implementing lane

## Context

Global Rule 32, and `QUARANTINE.md` §1 law 2, both require the same order:

> the read-only inspection (`stat`, `sha256sum`, `git check-ignore`) runs in its
> OWN tool call, its output evaluated, BEFORE the quarantine move — which then
> runs alone.

This rule exists because of a specific failure. On 2026-08-15 a review agent
removed `visual-forge-mcp`'s `.env` using a single command that asked for the
file's metadata, checked that git ignored it, deleted it, and confirmed it was
gone. The metadata said 956 bytes, last modified six days earlier — evidence
that flatly contradicted the "this is test output" assumption. Because every
command was submitted as one block, that evidence arrived *after* the `rm`.

The rule is therefore not about ceremony. It is about making sure the evidence
can still change the outcome. The question for `qshelf` is how to guarantee
that ordering inside a single process, where "run it as its own tool call" has
no meaning.

Restating the rule as a comment would reproduce exactly the failure mode that
caused the incident: a correct instruction that a sufficiently confident actor
proceeds straight past.

## Decision

**The ordering is expressed as a data dependency, so violating it does not
compile.**

- `validate::validate_put(raw, allow_dir, &Vault) -> Result<Validation>` takes
  no write handle, calls nothing that mutates, and returns a value.
- `movefs::move_path(src, dest, expected: &[PayloadEntry], opts)` needs the
  entry list that only a `Validation` carries.
- Therefore the only way to reach the move is to have completed and unwrapped a
  validation first. There is no ordering to remember, and no flag to forget.

Each verb makes the phases visible in its own body and in its output —
`// ---- Phase 1: validation, alone, read-only`, then the move, then the record
— so a reader checking compliance is reading the same structure the compiler is
enforcing.

The destructive step is always the sole mutating operation of its phase:

| verb | phase 2, in full |
|---|---|
| `put` | one `rename(2)`, or the `EXDEV` copy-verify |
| `restore` | one `rename(2)` back |
| `hold` | one `rename(2)` of the item directory |
| `close --outcome deleted` | one `remove_dir_all` of `payload/`, nothing else |

Creating the item directory happens before phase 2 and is deliberately not part
of it: `mkdir` destroys nothing, and its atomicity is what makes concurrent
sequence allocation safe.

## Alternatives rejected

**A comment, or a section in the README.** Rejected: this is precisely what
already existed, in a file the incident's actor had access to. A rule that
depends on the reader being careful fails exactly when the reader is confident.

**A runtime assertion — a `validated: bool` checked at the top of the mover.**
Rejected: it moves the failure from compile time to run time, and a future
caller can set the flag. A type that cannot be constructed without doing the
work is strictly stronger than a boolean that says the work was done.

**A single `put()` function doing everything internally.** Rejected: the phases
would still be in the right order, but nothing would *hold* them there, and the
structure would not be visible to a reviewer. The split also makes validation
independently testable, which is where most of the refusal tests live.

**Making `Validation` a linear/consuming type so it can only be used once.**
Considered and not needed: `move_path` borrows the entry list, and the same
validation is legitimately read several times (manifest, output, verification).
The dependency alone gives the ordering guarantee; consuming semantics would
add friction without adding safety.

## Consequences

- Adding a verb that mutates means threading a `Validation`-like value through
  it, which is the intended pressure.
- `validate_put` is pure enough to test exhaustively without a vault mutation:
  every refusal test asserts that *nothing moved*, and that assertion is cheap
  because there is nothing that could have moved.
- The phase comments and the printed phase headings are duplication of a sort.
  It is kept on purpose: the output is what an operator or an agent sees, and
  seeing "validation" findings printed before the "the move, alone" heading is
  the human-readable version of the same guarantee.
- The tool cannot protect against a caller that does something destructive
  *outside* qshelf. It can only make sure that everything qshelf itself does
  follows the rule — which is the whole reason the mechanics were moved out of
  LLM-composed shell in the first place.
