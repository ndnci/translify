#!/usr/bin/env bash
# Lays out the npm packages of a release from its archives:
#
#   packaging/npm.sh <version> <dist-dir>
#
# Writes target/npm/<os>-<cpu>/, one package per platform (@ndnci/translify-linux-x64, ...) with
# its binary, and target/npm/translify/, the @ndnci/translify package of packages/cli (the
# launcher and the runtime library, built beforehand in packages/cli/dist) with those packages
# as optional dependencies: npm installs only the one that matches the system.
set -euo pipefail

version=${1:?version}
dist=${2:?directory of the release archives}
root=$(cd "$(dirname "$0")/.." && pwd)
out=$root/target/npm
rm -rf "$out"
mkdir -p "$out"

platforms=()
for archive in "$dist"/translify-"$version"-*.tar.gz "$dist"/translify-"$version"-*.zip; do
    [ -f "$archive" ] || continue
    target=$(basename "$archive")
    target=${target#translify-"$version"-}
    target=${target%.tar.gz}
    target=${target%.zip}
    case $target in
        x86_64-unknown-linux-musl) os=linux cpu=x64 ;;
        aarch64-unknown-linux-musl) os=linux cpu=arm64 ;;
        x86_64-apple-darwin) os=darwin cpu=x64 ;;
        aarch64-apple-darwin) os=darwin cpu=arm64 ;;
        x86_64-pc-windows-msvc) os=win32 cpu=x64 ;;
        *) echo "error: no npm platform for $target" >&2; exit 1 ;;
    esac
    package=$out/$os-$cpu
    mkdir -p "$package/bin"
    work=$(mktemp -d)
    case $archive in
        *.zip) unzip -q "$archive" -d "$work" ;;
        *) tar -xzf "$archive" -C "$work" ;;
    esac
    exe=translify
    [ "$os" = win32 ] && exe=translify.exe
    install -m 0755 "$work/translify-$version-$target/bin/$exe" "$package/bin/$exe"
    rm -rf "$work"
    cp "$root/LICENSE" "$package/"
    cat >"$package/package.json" <<JSON
{
  "name": "@ndnci/translify-$os-$cpu",
  "version": "$version",
  "description": "The translify binary for $os $cpu; install @ndnci/translify instead",
  "homepage": "https://ndnci.github.io/translify/",
  "repository": { "type": "git", "url": "https://github.com/ndnci/translify.git" },
  "license": "MIT",
  "os": ["$os"],
  "cpu": ["$cpu"],
  "files": ["bin"]
}
JSON
    platforms+=("$os-$cpu")
done
[ ${#platforms[@]} -gt 0 ] || { echo "error: no archive of $version in $dist" >&2; exit 1; }

[ -f "$root/packages/cli/dist/runtime-entry.js" ] ||
    { echo "error: packages/cli/dist is missing: run pnpm turbo run build --filter=@ndnci/translify" >&2; exit 1; }
mkdir -p "$out/translify"
cp -R "$root/packages/cli/bin" "$root/packages/cli/dist" "$root/packages/cli/package.json" "$out/translify/"
cp "$root/README.md" "$root/CHANGELOG.md" "$root/LICENSE" "$out/translify/"
# The script is JavaScript: its ${...} are template literals, not shell expansions.
# shellcheck disable=SC2016
VERSION=$version PLATFORMS="${platforms[*]}" node -e '
  const fs = require("node:fs");
  const file = process.argv[1];
  const manifest = JSON.parse(fs.readFileSync(file, "utf8"));
  if (manifest.version !== process.env.VERSION) {
    console.error(`error: packages/cli/package.json says ${manifest.version}, the release is ${process.env.VERSION}`);
    process.exit(1);
  }
  delete manifest.scripts;
  delete manifest.devDependencies;
  manifest.files.push("README.md", "LICENSE");
  manifest.optionalDependencies = Object.fromEntries(
    process.env.PLATFORMS.split(" ").map((platform) => [`@ndnci/translify-${platform}`, process.env.VERSION]),
  );
  fs.writeFileSync(file, JSON.stringify(manifest, null, 2) + "\n");
' "$out/translify/package.json"
echo "npm packages in $out: translify ${platforms[*]}"
