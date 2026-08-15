# Pending edit to `~/.claude/QUARANTINE.md` — "The mechanical way"

**Status:** RESOLVED 2026-08-15 — the orchestrator applied the block, and the
section is live in `~/.claude/QUARANTINE.md` §2. Kept as the record of a
containment boundary that was reported rather than worked around.

## What happened

The v0.1.0 brief included one edit outside this repository: add a short section
to the top of `~/.claude/QUARANTINE.md` §2 announcing that the procedure now
has a tool, with the hand procedure remaining the fallback.

The edit was attempted and **refused by the harness**: `~/.claude/QUARANTINE.md`
is a protected file, and this lane had no interactive channel through which the
permission could be granted. Per the lane's own rules, a containment boundary is
reported rather than worked around — so no alternative write path (`sed`,
`python3`, a shell heredoc) was attempted, and the file is untouched.

## What to do

Paste the block below into `~/.claude/QUARANTINE.md` immediately after the §2
heading:

```
## 2. The vault & its hierarchy (exists at `~/.quarantine/`, all `0700`)
```

and immediately *before* the fenced hierarchy diagram that follows it. Nothing
else in the document changes.

## The block

````markdown
### The mechanical way — `qshelf` (2026-08-15)

**The mechanics below are implemented as a tool. Use it.** `qshelf`
(`~/projects/qshelf`, `cargo install --path .`) does the file half of this
document — validate first and alone, move with `rename(2)`, write the MANIFEST
in the format below, append the INDEX line under a lock — so no agent has to
compose these steps out of shell again.

```
qshelf put <PATH> --reason "<one honest sentence>" [--task <slug>] [--dir]
qshelf list [--held]      qshelf status      qshelf laws
qshelf restore <ITEM>     qshelf hold <ITEM>
qshelf close <ITEM> --outcome deleted --approved "<Michel's words, verbatim>"
```

Judgment stays with you (WHETHER, and the `--reason`); the mechanics live in
the tool; final deletion still requires Michel (`close` refuses without an
attestation naming him). A refusal exits 2 and cites the law it enforces —
that is the tool working, not an error to route around. Items still go in the
close-out report per §4.

**The hand procedure below remains the fallback** wherever the binary is
absent — a machine without it, a Rust toolchain older than 1.89, or `db/` work
(§3, which `qshelf` v0.1.0 deliberately does not automate). Both produce the
same vault: a manifest written by hand and one written by `qshelf` are
interchangeable, and a hand `mv` between state directories is a first-class way
to drive the tool.
````

## Why it matters

Without this section the tool exists and nobody following the procedure
document learns about it. The document is the entry point every agent reads
when it is about to set something aside; the tool is only useful if it is named
there.
