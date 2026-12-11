#!/usr/bin/env bash
# Lays out the @ndnci/translify npm package of a release:
#
#   packaging/npm.sh <version>
#
# Writes target/npm/translify/ from packages/cli: the launcher (bin/translify.js) and the
# runtime library, built beforehand in packages/cli/dist. The package holds no binary: on its
# first run the launcher downloads the one for the system from the GitHub release of the same
# version, so that release must be published before the package.
set -euo pipefail

version=${1:?version}
root=$(cd "$(dirname "$0")/.." && pwd)
out=$root/target/npm/translify
rm -rf "$out"
mkdir -p "$out"

[ -f "$root/packages/cli/dist/runtime-entry.js" ] ||
    { echo "error: packages/cli/dist is missing: run pnpm turbo run build --filter=@ndnci/translify" >&2; exit 1; }
cp -R "$root/packages/cli/bin" "$root/packages/cli/dist" "$root/packages/cli/package.json" "$out/"
cp "$root/README.md" "$root/CHANGELOG.md" "$root/LICENSE" "$out/"
VERSION=$version node -e '
  const fs = require("node:fs");
  const file = process.argv[1];
  const manifest = JSON.parse(fs.readFileSync(file, "utf8"));
  if (manifest.version !== process.env.VERSION) {
    console.error("error: packages/cli/package.json says " + manifest.version + ", the release is " + process.env.VERSION);
    process.exit(1);
  }
  delete manifest.scripts;
  delete manifest.devDependencies;
  manifest.files.push("README.md", "LICENSE");
  fs.writeFileSync(file, JSON.stringify(manifest, null, 2) + "\n");
' "$out/package.json"
echo "npm package in $out"
