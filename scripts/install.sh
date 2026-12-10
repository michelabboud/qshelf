#!/bin/sh
# Install qshelf from a GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.sh | sh
#   curl -fsSL ... | sh -s -- v0.5.0          # pin a version
#   curl -fsSL ... | sh -s -- --force v0.4.0  # allow a downgrade
#   sh scripts/install.sh                     # from a checkout, latest release
#
# Downloads the release archive for this OS/arch, verifies its SHA-256
# against the release's SHA256SUMS (or the per-archive .sha256 sidecar on
# releases that predate SHA256SUMS), and installs the binary to
# ${QSHELF_INSTALL_DIR:-$HOME/.local/bin}. No sudo, no build.
#
# What the checksum proves, and what it does not: the expected digest is
# downloaded from the SAME release as the archive. A match proves the
# archive arrived intact (no truncation, no corruption, no tampering in
# transit between the release and this machine). It does NOT prove who
# published the release: anyone able to replace the archive on the release
# could replace SHA256SUMS with it. Trust in the publisher rests on HTTPS
# to github.com and on the repository's access control.
#
# An installed qshelf is replaced only after the new binary has proven it
# runs and reports the requested version; the old one is first copied to
# qshelf.bak-<its version> beside it (kept if that backup already exists).
# Installing an OLDER version than the installed one is refused unless
# --force (or QSHELF_FORCE=1) is given.
#
# Environment:
#   QSHELF_VERSION       version to install (v0.5.0 or 0.5.0); default:
#                        the latest release, or the first argument.
#   QSHELF_INSTALL_DIR   where the binary goes (default: ~/.local/bin).
#   QSHELF_REPO          owner/repo override (default: michelabboud/qshelf).
#   QSHELF_FORCE         1 to allow a downgrade (same as --force).
#   QSHELF_RELEASE_BASE  base URL holding the release assets, for a mirror
#                        or a test (default: the repo's GitHub release
#                        download URL for the chosen tag).
set -eu

repo="${QSHELF_REPO:-michelabboud/qshelf}"
install_dir="${QSHELF_INSTALL_DIR:-$HOME/.local/bin}"
version="${QSHELF_VERSION:-}"
force="${QSHELF_FORCE:-0}"

fail() {
    echo "install.sh: $*" >&2
    exit 1
}

for arg in "$@"; do
    case "$arg" in
        --force) force=1 ;;
        -*) fail "unknown option: $arg (expected --force and/or a version)" ;;
        *) version="$arg" ;;
    esac
done

case "$(uname -s)" in
    Linux*)  os="linux" ;;
    Darwin*) os="macos" ;;
    MINGW*|MSYS*|CYGWIN*)
        fail "this looks like Windows under a POSIX shell — use scripts/install.ps1 from PowerShell instead" ;;
    *) fail "unsupported OS: $(uname -s)" ;;
esac

case "$(uname -m)" in
    x86_64|amd64) arch="x86_64" ;;
    arm64|aarch64) arch="aarch64" ;;
    *) fail "unsupported architecture: $(uname -m) (releases ship x86_64 and arm64)" ;;
esac

label="${arch}-${os}"
[ "$os" = "linux" ] && [ "$arch" = "aarch64" ] \
    && fail "no ${label} release asset exists (Linux releases are x86_64; build from source)"

command -v curl >/dev/null 2>&1 || command -v wget >/dev/null 2>&1 \
    || fail "need curl or wget to download the release"

download() { # download <url> <dest>; try curl, then wget; fail if both fail
    if command -v curl >/dev/null 2>&1 && curl -fsSL --retry 3 -o "$2" "$1"; then
        return 0
    fi
    if command -v wget >/dev/null 2>&1; then
        wget -q -O "$2" "$1"
        return $?
    fi
    return 1
}

if [ -z "$version" ]; then
    echo "install.sh: finding the latest qshelf release..."
    api="https://api.github.com/repos/${repo}/releases/latest"
    if command -v curl >/dev/null 2>&1; then
        tag=$(curl -fsSL -H 'Accept: application/vnd.github+json' "$api" \
              | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
    else
        tag=$(wget -qO- --header='Accept: application/vnd.github+json' "$api" \
              | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
    fi
    [ -n "$tag" ] || fail "could not determine the latest release tag"
    version="$tag"
fi
version="${version#v}"
tag="v${version}"
asset="qshelf-${version}-${label}.tar.gz"
base="${QSHELF_RELEASE_BASE:-https://github.com/${repo}/releases/download/${tag}}"

# Everything this run creates is removed on every exit path, the staged
# candidate binary included: it sits beside the real one, outside $tmp,
# and an interrupted run must not leave it there.
tmp=$(mktemp -d)
staged=""
cleanup() {
    rm -rf "$tmp"
    if [ -n "$staged" ]; then
        rm -f "$staged"
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

echo "install.sh: downloading ${asset} (${tag})..."
download "${base}/${asset}" "${tmp}/${asset}"

# Verify before anything is installed. Prefer the release-wide
# SHA256SUMS; fall back to the per-archive sidecar on older releases.
expected=""
if download "${base}/SHA256SUMS" "${tmp}/SHA256SUMS" 2>/dev/null; then
    expected=$(awk -v f="$asset" '$2 == f || $2 == "*" f {print $1; exit}' "${tmp}/SHA256SUMS")
    [ -n "$expected" ] || fail "SHA256SUMS has no entry for ${asset} — refusing to install unverified"
else
    echo "install.sh: no SHA256SUMS on ${tag}; falling back to ${asset}.sha256"
    download "${base}/${asset}.sha256" "${tmp}/${asset}.sha256"
    expected=$(awk '{print $1; exit}' "${tmp}/${asset}.sha256")
    [ -n "$expected" ] || fail "empty checksum for ${asset} — refusing to install unverified"
fi

actual=""
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "${tmp}/${asset}" | awk '{print $1}')
elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "${tmp}/${asset}" | awk '{print $1}')
else
    fail "need sha256sum or shasum to verify the download"
fi
[ "$actual" = "$expected" ] \
    || fail "checksum mismatch for ${asset}: expected ${expected}, got ${actual} — refusing to install"
echo "install.sh: checksum verified (${actual}) — the download is intact; this does not authenticate the publisher"

echo "install.sh: extracting..."
mkdir -p "${tmp}/x"
tar -xzf "${tmp}/${asset}" -C "${tmp}/x"
src=$(find "${tmp}/x" -name qshelf -type f | head -n 1)
[ -n "$src" ] || fail "no qshelf binary inside ${asset}"

# version_core "qshelf 0.5.0-rc.1" -> "0.5.0": the first X.Y.Z in the text.
version_core() {
    printf '%s\n' "$1" | sed -n 's/^[^0-9]*\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' | head -n 1
}

# version_lt A B: true when core version A is older than core version B.
version_lt() {
    a1=${1%%.*}; rest=${1#*.}; a2=${rest%%.*}; a3=${rest#*.}
    b1=${2%%.*}; rest=${2#*.}; b2=${rest%%.*}; b3=${rest#*.}
    [ "$a1" -lt "$b1" ] && return 0
    [ "$a1" -gt "$b1" ] && return 1
    [ "$a2" -lt "$b2" ] && return 0
    [ "$a2" -gt "$b2" ] && return 1
    [ "$a3" -lt "$b3" ]
}

dest="${install_dir}/qshelf"
mkdir -p "$install_dir"

# What is installed now, if anything. A downgrade is refused unless
# forced: installing an older qshelf over a newer one is almost always a
# stale pin, and the older binary may not speak the vault's layout.
current_version=""
if [ -f "$dest" ] && [ -x "$dest" ]; then
    current_version=$(version_core "$("$dest" --version 2>/dev/null || true)")
fi
new_core=$(version_core "$version")
if [ -n "$current_version" ] && [ -n "$new_core" ] && version_lt "$new_core" "$current_version"; then
    if [ "$force" != "1" ]; then
        fail "qshelf ${current_version} is installed at ${dest}; refusing to downgrade to ${new_core} — rerun with --force (or QSHELF_FORCE=1) if that is intended"
    fi
    echo "install.sh: downgrading ${current_version} -> ${new_core} (--force)"
fi

# Stage beside the destination, prove the candidate runs and reports
# the expected version, THEN replace. Copying straight over the
# installed binary would destroy a working installation when the new
# one cannot execute (wrong libc/arch); mv within the directory also
# replaces a destination symlink itself instead of following it.
staged="${install_dir}/.qshelf.new.$$"
cp "$src" "$staged"
chmod +x "$staged"
installed_version=$("$staged" --version 2>/dev/null) || \
    fail "downloaded qshelf cannot execute (wrong OS/arch or libc?) — existing installation kept"
case "$installed_version" in
    *"$version"*) ;;
    *) fail "downloaded binary reports '${installed_version}', expected version ${version} — existing installation kept" ;;
esac

# Keep the binary being replaced, so an upgrade can be undone by hand. A
# symlink is not backed up: mv replaces the link itself and its target is
# never touched. An existing backup of the same version is kept as it is.
if [ -f "$dest" ] && [ ! -L "$dest" ]; then
    backup="${install_dir}/qshelf.bak-${current_version:-unknown}"
    if [ -e "$backup" ] || [ -L "$backup" ]; then
        echo "install.sh: keeping the existing backup ${backup}"
    else
        cp -p "$dest" "$backup" || fail "could not back up ${dest} to ${backup} — existing installation kept"
        echo "install.sh: previous binary kept as ${backup}"
    fi
fi
mv -f "$staged" "$dest"
staged=""
echo "install.sh: installed ${installed_version} to ${dest}"

case ":$PATH:" in
    *":$install_dir:"*) ;;
    *) echo "install.sh: note: ${install_dir} is not on your PATH. Add it, e.g.:"
       echo "  export PATH=\"${install_dir}:\$PATH\"" ;;
esac

echo "install.sh: done. Try: qshelf status   (creates ~/.quarantine on first run)"
