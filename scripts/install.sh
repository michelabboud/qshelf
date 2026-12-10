#!/bin/sh
# Install qshelf from a GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/michelabboud/qshelf/main/scripts/install.sh | sh
#   curl -fsSL ... | sh -s -- v0.5.0          # pin a version
#   sh scripts/install.sh                     # from a checkout, latest release
#
# Downloads the release archive for this OS/arch, verifies its SHA-256
# against the release's SHA256SUMS (or the per-archive .sha256 sidecar on
# releases that predate SHA256SUMS), and installs the binary to
# ${QSHELF_INSTALL_DIR:-$HOME/.local/bin}. No sudo, no build.
#
# Environment:
#   QSHELF_VERSION       version to install (v0.5.0 or 0.5.0); default:
#                        the latest release, or the first argument.
#   QSHELF_INSTALL_DIR   where the binary goes (default: ~/.local/bin).
#   QSHELF_REPO          owner/repo override (default: michelabboud/qshelf).
set -eu

repo="${QSHELF_REPO:-michelabboud/qshelf}"
install_dir="${QSHELF_INSTALL_DIR:-$HOME/.local/bin}"
version="${1:-${QSHELF_VERSION:-}}"

fail() {
    echo "install.sh: $*" >&2
    exit 1
}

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
base="https://github.com/${repo}/releases/download/${tag}"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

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
echo "install.sh: checksum verified (${actual})"

echo "install.sh: extracting..."
mkdir -p "${tmp}/x"
tar -xzf "${tmp}/${asset}" -C "${tmp}/x"
src=$(find "${tmp}/x" -name qshelf -type f | head -n 1)
[ -n "$src" ] || fail "no qshelf binary inside ${asset}"

mkdir -p "$install_dir"
# Stage beside the destination, prove the candidate runs and reports
# the expected version, THEN replace. Copying straight over the
# installed binary would destroy a working installation when the new
# one cannot execute (wrong libc/arch); mv within the directory also
# replaces a destination symlink itself instead of following it.
staged="${install_dir}/.qshelf.new.$$"
cp "$src" "$staged"
chmod +x "$staged"
installed_version=$("$staged" --version 2>/dev/null) || {
    rm -f "$staged"
    fail "downloaded qshelf cannot execute (wrong OS/arch or libc?) — existing installation kept"
}
case "$installed_version" in
    *"$version"*) ;;
    *) rm -f "$staged"
       fail "downloaded binary reports '${installed_version}', expected version ${version} — existing installation kept" ;;
esac
mv -f "$staged" "${install_dir}/qshelf"
echo "install.sh: installed ${installed_version} to ${install_dir}/qshelf"

case ":$PATH:" in
    *":$install_dir:"*) ;;
    *) echo "install.sh: note: ${install_dir} is not on your PATH. Add it, e.g.:"
       echo "  export PATH=\"${install_dir}:\$PATH\"" ;;
esac

echo "install.sh: done. Try: qshelf status   (creates ~/.quarantine on first run)"
