#!/bin/sh
# Translify installer for Linux and macOS. Installs for the current user only: no root, no system
# change.
#
#   curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh
#   curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh -s -- --desktop
#   sh install.sh --version 0.3.0 --prefix ~/.local
#
# What it does, and nothing else:
#   1. downloads the release archive for this system (and with --desktop, the desktop
#      application's) and the release's SHA256SUMS;
#   2. checks each archive against its checksum and stops if one does not match;
#   3. copies its files under the prefix (default ~/.local) and records every file it wrote in
#      <prefix>/lib/translify/install-manifest.txt. An update removes the files of the earlier
#      version that the new one no longer ships; <prefix>/lib/translify/uninstall.sh removes them
#      all.
# It changes no configuration. Read it before running it: it is short.
set -eu

REPO="ndnci/translify"
prefix="${TRANSLIFY_PREFIX:-${HOME}/.local}"
version="${TRANSLIFY_VERSION:-latest}"
desktop="${TRANSLIFY_DESKTOP:-}"
archives=""
checksums=""

usage() {
    cat <<USAGE
Usage: install.sh [options]

  --version X.Y.Z    release to install (default: the latest release)
  --prefix DIR       where to install (default: ~/.local; the binary goes to DIR/bin)
  --desktop          also install the desktop application (translify ui); an installation that
                     has it keeps it on update
  --archive FILE     install this local archive instead of downloading one (repeatable)
  --checksums FILE   SHA256SUMS to check local archives against
  -h, --help         show this help
USAGE
}

say() { printf '%s\n' "$*"; }
fail() { printf 'error: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
    case "$1" in
        --version) version="${2:?}"; shift 2 ;;
        --prefix) prefix="${2:?}"; shift 2 ;;
        --desktop) desktop=1; shift ;;
        --archive) archives="$archives${2:?}
"; shift 2 ;;
        --checksums) checksums="${2:?}"; shift 2 ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; fail "unknown option: $1" ;;
    esac
done
version=${version#v}
manifest="$prefix/lib/translify/install-manifest.txt"
# An update keeps the desktop application when the earlier installation had it.
[ -f "$manifest" ] && grep -qxF bin/translify-desktop "$manifest" && desktop=1

case "$(uname -s)" in
    # The command line is static (musl); the desktop application links the system's graphics
    # libraries (gnu).
    Linux) os="unknown-linux-musl"; desktop_os="unknown-linux-gnu" ;;
    Darwin) os="apple-darwin"; desktop_os="apple-darwin" ;;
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

if [ -z "$archives" ]; then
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
    base="https://github.com/$REPO/releases/download/v$version"
    names="translify-$version-$target.tar.gz"
    [ -n "$desktop" ] && names="$names translify-desktop-$version-$arch-$desktop_os.tar.gz"
    for name in $names; do
        say "Downloading $name…"
        curl -fsSL --proto '=https' --tlsv1.2 -o "$work/$name" "$base/$name" || fail "cannot download $base/$name"
        archives="$archives$work/$name
"
    done
    curl -fsSL --proto '=https' --tlsv1.2 -o "$work/SHA256SUMS" "$base/SHA256SUMS" || fail "cannot download SHA256SUMS"
    checksums="$work/SHA256SUMS"
fi

# Each archive is checked, then unpacked into its own directory of $work/roots.
mkdir "$work/roots"
printf '%s' "$archives" | while IFS= read -r archive; do
    [ -f "$archive" ] || fail "$archive does not exist"
    name=$(basename "$archive")
    if [ -n "$checksums" ]; then
        expected=$(awk -v n="$name" '$2 == n || $2 == "*"n { print $1 }' "$checksums")
        [ -n "$expected" ] || fail "$name is not listed in $checksums"
        actual=$($sha "$archive" | awk '{ print $1 }')
        [ "$expected" = "$actual" ] || fail "checksum mismatch for $name: the download is damaged or was altered"
        say "Checksum of $name verified."
    else
        say "warning: no checksums given; $name was not verified" >&2
    fi
    tar -xzf "$archive" -C "$work/roots"
done
root=$(find "$work/roots" -mindepth 1 -maxdepth 1 -type d -name 'translify-[0-9]*' | head -n 1)
[ -n "$root" ] && [ -x "$root/bin/translify" ] || fail "no Translify release archive among the archives"
if ls "$work/roots"/translify-desktop-*/bin/translify-desktop >/dev/null 2>&1; then
    desktop=1
elif [ -n "$desktop" ]; then
    fail "the desktop application was asked for, or is installed in $prefix, but no archive of it was given"
fi
# The version of the archive itself, for a local one too: translify-<version>-<target>.
version=$(basename "$root")
version=${version#translify-}
version=${version%-"$target"}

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
for archive_root in "$work/roots"/*/; do
    (cd "$archive_root" && find . -type f | sed 's|^\./||') | while IFS= read -r file; do
        make_dir "$(dirname "$file")"
        # Written next to the old file, then renamed over it: a running translify (upgrade)
        # keeps its own copy.
        case "$file" in
            bin/* | lib/translify/*.sh) install -m 0755 "$archive_root/$file" "$prefix/$file.new" ;;
            # The launcher entry runs the binary by its full path: ~/.local/bin is not always
            # on the PATH of the graphical session.
            share/applications/*.desktop)
                sed "s|^Exec=translify-desktop|Exec=$prefix/bin/translify-desktop|" "$archive_root/$file" >"$prefix/$file.new"
                chmod 0644 "$prefix/$file.new"
                ;;
            *) install -m 0644 "$archive_root/$file" "$prefix/$file.new" ;;
        esac
        mv -f "$prefix/$file.new" "$prefix/$file"
        printf '%s\n' "$file" >>"$listing"
    done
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
[ -n "$desktop" ] && say "The desktop application opens with: translify ui"
say "Next: translify init, in your project"
