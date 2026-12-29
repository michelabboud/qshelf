# 0016. Require a known backing filesystem for new local vaults

Accepted 2026-12-29. Extends ADR 0011.

A Windows drive reached through WSL can report 9p even when the drive
uses FAT. A FUSE block mount can also conceal the filesystem type.
A drive-letter source or drvfs mount option identifies a Windows drive.
Linux can use the kernel block number to look up a FAT signature in udev.
Stale device metadata must never grant permission to create a vault.

Refuse creation on drvfs and opaque fuseblk mounts. Preserve access to an
existing vault and show a warning so its owner can recover the contents.
Other 9p mounts retain the network warning. No subprocess runs on Windows
to inspect a Linux path. On macOS, inspect the link's own extended ACL
through the native ACL API. Warn about loss across filesystems. This does
not reproduce the ACL on the destination.
