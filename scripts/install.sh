#!/bin/sh
# Translify installer for Linux and macOS. Installs for the current user only: no root, no system
# change.
#
#   curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh
#   sh install.sh --version 0.3.0 --prefix ~/.local
#
# What it does, and nothing else:
#   1. downloads the release archive for this system and the release's SHA256SUMS;
#   2. checks the archive against its checksum and stops if it does not match;
#   3. copies its files under the prefix (default ~/.local) and records every file it wrote in
#      <prefix>/lib/translify/install-manifest.txt. An update removes the files of the earlier
#      version that the new one no longer ships; <prefix>/lib/translify/uninstall.sh removes them
#      all.
# It changes no configuration. Read it before running it: it is short.
set -eu

REPO="ndnci/translify"
prefix="${TRANSLIFY_PREFIX:-${HOME}/.local}"
version="${TRANSLIFY_VERSION:-latest}"
archive=""
checksums=""

usage() {
    cat <<USAGE
Usage: install.sh [options]

  --version X.Y.Z    release to install (default: the latest release)
  --prefix DIR       where to install (default: ~/.local; the binary goes to DIR/bin)
  --archive FILE     install this local archive instead of downloading one
  --checksums FILE   SHA256SUMS to check a local archive against
  -h, --help         show this help
USAGE
}

say() { printf '%s\n' "$*"; }
fail() { printf 'error: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
    case "$1" in
        --version) version="${2:?}"; shift 2 ;;
        --prefix) prefix="${2:?}"; shift 2 ;;
        --archive) archive="${2:?}"; shift 2 ;;
        --checksums) checksums="${2:?}"; shift 2 ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; fail "unknown option: $1" ;;
    esac
done
version=${version#v}

case "$(uname -s)" in
    Linux) os="unknown-linux-musl" ;;
    Darwin) os="apple-darwin" ;;
    *) fail "this script installs on Linux and macOS; on Windows, use install.ps1" ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch="x86_64" ;;
    aarch64 | arm64) arch="aarch64" ;;
    *) fail "no release for $(uname -m)" ;;
esac
target="$arch-$os"

need() { command -v "$1" >/dev/null 2>&1 || fail "$1 is required"; }
need tar
if command -v sha256sum >/dev/null 2>&1; then sha="sha256sum"; elif command -v shasum >/dev/null 2>&1; then sha="shasum -a 256"; else fail "sha256sum is required"; fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM

if [ -z "$archive" ]; then
    need curl
    if [ "$version" = "latest" ]; then
        url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest") || fail "cannot reach GitHub"
        version=${url##*/v}
        if [ -z "$version" ] || [ "$version" = "$url" ]; then
            # No stable release yet: the most recent pre-release.
            version=$(curl -fsSL --proto '=https' --tlsv1.2 "https://api.github.com/repos/$REPO/releases?per_page=1" |
                sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' | head -n 1) || fail "cannot reach GitHub"
            [ -n "$version" ] || fail "no release published yet"
        fi
    fi
    name="translify-$version-$target.tar.gz"
    base="https://github.com/$REPO/releases/download/v$version"
    say "Downloading $name…"
    curl -fsSL --proto '=https' --tlsv1.2 -o "$work/$name" "$base/$name" || fail "cannot download $base/$name"
    curl -fsSL --proto '=https' --tlsv1.2 -o "$work/SHA256SUMS" "$base/SHA256SUMS" || fail "cannot download SHA256SUMS"
    archive="$work/$name"
    checksums="$work/SHA256SUMS"
fi

[ -f "$archive" ] || fail "$archive does not exist"
name=$(basename "$archive")
if [ -n "$checksums" ]; then
    expected=$(awk -v n="$name" '$2 == n || $2 == "*"n { print $1 }' "$checksums")
    [ -n "$expected" ] || fail "$name is not listed in $checksums"
    actual=$($sha "$archive" | awk '{ print $1 }')
    [ "$expected" = "$actual" ] || fail "checksum mismatch for $name: the download is damaged or was altered"
    say "Checksum verified."
else
    say "warning: no checksums given; the archive was not verified" >&2
fi

tar -xzf "$archive" -C "$work"
root=$(find "$work" -mindepth 1 -maxdepth 1 -type d -name 'translify-*' | head -n 1)
[ -n "$root" ] && [ -x "$root/bin/translify" ] || fail "$name is not a Translify release archive"
# The version of the archive itself, for a local one too: translify-<version>-<target>.
version=$(basename "$root")
version=${version#translify-}
version=${version%-"$target"}

manifest="$prefix/lib/translify/install-manifest.txt"
listing="$work/install-manifest.txt"
: >"$listing"
# Directories created by an earlier installation stay Translify's to remove.
[ -f "$manifest" ] && { grep '/$' "$manifest" >>"$listing" || true; }

# Creates a directory under the prefix, recording (with a trailing /) every level that did not
# exist, so that the uninstaller removes exactly those and never one that was already there.
make_dir() {
    path=""
    set -f
    old_ifs=$IFS
    IFS=/
    for part in $1; do
        path="${path:+$path/}$part"
        if [ ! -d "$prefix/$path" ]; then
            mkdir "$prefix/$path"
            printf '%s/\n' "$path" >>"$listing"
        fi
    done
    IFS=$old_ifs
    set +f
}

mkdir -p "$prefix"
make_dir lib/translify
(cd "$root" && find . -type f | sed 's|^\./||') | while IFS= read -r file; do
    make_dir "$(dirname "$file")"
    # Written next to the old file, then renamed over it: a running translify (upgrade) keeps
    # its own copy.
    case "$file" in
        bin/* | lib/translify/*.sh) install -m 0755 "$root/$file" "$prefix/$file.new" ;;
        *) install -m 0644 "$root/$file" "$prefix/$file.new" ;;
    esac
    mv -f "$prefix/$file.new" "$prefix/$file"
    printf '%s\n' "$file" >>"$listing"
done
# An update: files of the earlier version that this one no longer ships go.
if [ -f "$manifest" ]; then
    grep -v '/$' "$manifest" | while IFS= read -r file; do
        case "$file" in "" | /* | ../* | */../*) continue ;; esac
        grep -qxF "$file" "$listing" || rm -f "$prefix/$file"
    done
fi
mv "$listing" "$manifest"

say ""
say "Translify $version was installed in $prefix."
say "To remove it: sh $prefix/lib/translify/uninstall.sh"
case ":$PATH:" in *":$prefix/bin:"*) ;; *) say "Add $prefix/bin to your PATH to use the translify command." ;; esac
say "Next: translify init, in your project"
