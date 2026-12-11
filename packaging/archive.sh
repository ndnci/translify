#!/usr/bin/env bash
# Builds the release archive of one target:
#
#   packaging/archive.sh <version> <target-triple> [cli|desktop]
#
# cli (the default) produces target/dist/translify-<version>-<target>.tar.gz, desktop produces
# target/dist/translify-desktop-<version>-<target>.tar.gz (zip on Windows for both). Each is laid
# out as a prefix (bin/, lib/translify/, share/) that scripts/install.sh installs; the two share
# one prefix and one install manifest. The binary comes from target/<target>/release unless
# BIN_DIR says otherwise.
set -euo pipefail

version=${1:?version}
target=${2:?target triple}
kind=${3:-cli}
root=$(cd "$(dirname "$0")/.." && pwd)
bin_dir=${BIN_DIR:-$root/target/$target/release}
dist=$root/target/dist
exe=""
case $target in *windows*) exe=".exe" ;; esac
case $kind in
    cli) program=translify ;;
    desktop) program=translify-desktop ;;
    *) echo "error: unknown archive kind $kind (cli or desktop)" >&2; exit 1 ;;
esac
name=$program-$version-$target
stage=$root/target/archive/$name
docs=$stage/share/doc/$program

rm -rf "$stage"
mkdir -p "$stage/bin" "$docs" "$dist"
install -m 0755 "$bin_dir/$program$exe" "$stage/bin/$program$exe"
cp "$root/LICENSE" "$docs/"
if [ "$kind" = cli ]; then
    # The uninstaller of scripts/install.sh, installed next to its manifest.
    case $target in *windows*) ;; *) mkdir -p "$stage/lib/translify" && install -m 0755 "$root/scripts/uninstall.sh" "$stage/lib/translify/uninstall.sh" ;; esac
    cp "$root/README.md" "$docs/"
else
    # The fonts built into the application are under the SIL Open Font License.
    cp "$root"/crates/translify-desktop/assets/fonts/OFL-*.txt "$docs/"
    case $target in
        *linux*)
            # The launcher entry and its icon; the window's app id (translify) matches the entry.
            mkdir -p "$stage/share/applications" "$stage/share/icons/hicolor/scalable/apps"
            install -m 0644 "$root/packaging/linux/translify.desktop" "$stage/share/applications/translify.desktop"
            install -m 0644 "$root/packaging/linux/translify.svg" "$stage/share/icons/hicolor/scalable/apps/translify.svg"
            ;;
    esac
fi

cd "$root/target/archive"
case $target in
    *windows*) rm -f "$dist/$name.zip" && 7z a -tzip -bso0 "$dist/$name.zip" "$name" ;;
    *) tar -czf "$dist/$name.tar.gz" "$name" ;;
esac
echo "$dist/$name$( [[ $target == *windows* ]] && echo .zip || echo .tar.gz )"
