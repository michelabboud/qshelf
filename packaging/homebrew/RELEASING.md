# Releasing the Homebrew formula

`qshelf.rb` is a template that is published to a tap (the owner's
`homebrew-tap`, or homebrew-core) **by hand, after** a GitHub release
exists. Its `sha256` lines are all-zero placeholders on purpose: Homebrew
refuses a download whose digest does not match, so an unedited template
fails closed and can never install the wrong bytes.

This is a release step, done once per `v*` release, after the release
workflow has published the archives and `SHA256SUMS`:

1. Download that release's `SHA256SUMS`:
   `gh release download v<VERSION> --pattern SHA256SUMS`
2. In a copy of `qshelf.rb` for the tap (leave the in-repo template's
   placeholders as they are, so it keeps failing closed):
   - set `version "<VERSION>"` (no leading `v`);
   - replace each `sha256` with the digest from `SHA256SUMS` on the line
     for the matching archive:
     - `qshelf-<VERSION>-x86_64-macos.tar.gz` → `on_macos` / `on_intel`
     - `qshelf-<VERSION>-aarch64-macos.tar.gz` → `on_macos` / `on_arm`
     - `qshelf-<VERSION>-x86_64-linux.tar.gz` → `on_linux` / `on_intel`
3. Check the formula against the real release before publishing it:
   `brew install --build-from-source ./qshelf.rb && brew test qshelf`
   (`brew audit --strict` too, for homebrew-core).
4. Commit the formula to the tap.

What the digests prove: they come from the same release as the archives,
so they prove the bytes Homebrew installs are the bytes the release
published — not who published them. The trust anchor is the GitHub
release itself (HTTPS and the repository's access control), exactly as
for `scripts/install.sh`.
