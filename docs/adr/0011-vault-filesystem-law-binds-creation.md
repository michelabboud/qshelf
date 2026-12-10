# 0011 — The vault filesystem law binds creation, not every open

- **Status:** Accepted (narrows the FAT law of [ADR 0009](0009-platform-tiers-and-os-crates.md))
- **Date:** 2026-12-10
- **Source:** review of v0.5.0 (findings F2, U5, I4)

## Context

v0.5.0 refused a vault on a FAT-family filesystem on **every** open. A vault
that a 0.4.x qshelf had already filled on an exFAT stick could then not be
listed, held, closed — or restored from. A vault on `tmpfs` or `ramfs` was
accepted, although it is emptied at the next reboot. And Linux reports WSL
Windows-drive mounts as `9p`, exfat-fuse and ntfs-3g as `fuseblk`, which say
nothing about the filesystem actually storing the bytes.

## Decision

1. FAT-family and RAM-backed roots are **refused when the command would
   create the vault** (root absent or empty), under the existing law
   `vault-filesystem-unsupported`, whose statement now names both.
2. An **existing** vault on such a filesystem gets a loud warning on every
   open and every verb keeps working.
3. Creating a vault on a network or passthrough mount (`nfs`, `cifs`, `9p`,
   `drvfs`, `fuseblk`, `fuse.*`, `virtiofs`) names the mount type in a
   warning: qshelf cannot classify it. A WSL `9p` mount carrying
   `aname=drvfs` is reported as `drvfs`. A FUSE subtype naming FAT
   (`fuse.exfat`) counts as FAT.
4. `QSHELF_TEST_FILESYSTEM` lets tests exercise the law end to end. It is
   honoured only for types the law refuses or warns about, so it can never
   make qshelf trust a filesystem.

## Alternatives rejected

- **Keep refusing on every open.** Locks owners out of what is already
  shelved; refusing to hand files back protects nothing.
- **A new law id for RAM-backed roots.** More precise, but the law table in
  the usage guide belongs to a parallel lane; the existing law is about the
  filesystem type, and its statement was widened instead.
- **Probe the Windows volume type from WSL** (calling Windows binaries).
  Fragile and slow; reported as unknown instead.

## Consequences

- Known misses, documented: the type of a Windows volume behind `drvfs`/`9p`,
  and FAT behind a bare `fuseblk`. Both are warned about at creation, and
  `qshelf doctor` is the place that reports them for existing vaults.
- The integration-test harness can no longer keep vaults on `/dev/shm`; it
  keeps them in the user cache directory and uses `/dev/shm` only for the
  source side of cross-device tests.
