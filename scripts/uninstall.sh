#!/bin/sh
# Translify uninstaller for installations made by scripts/install.sh.
#
#   sh ~/.local/lib/translify/uninstall.sh [--prefix DIR]
#
# Removes the files listed in the install manifest, then the directories the installer created
# that are now empty. Projects and their catalogs are not touched.
set -eu

prefix="${HOME}/.local"
while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) prefix="${2:?}"; shift 2 ;;
        -h | --help) printf '%s\n' "Usage: uninstall.sh [--prefix DIR]"; exit 0 ;;
        *) printf 'error: unknown option: %s\n' "$1" >&2; exit 1 ;;
    esac
done

manifest="$prefix/lib/translify/install-manifest.txt"
[ -f "$manifest" ] || { printf 'error: no installation found in %s (missing %s)\n' "$prefix" "$manifest" >&2; exit 1; }

while IFS= read -r file; do
    case "$file" in "" | /* | *..* | */) continue ;; esac
    rm -f "$prefix/$file"
done <"$manifest"
# Then the directories the installer created, deepest first. rmdir keeps any that still holds
# something, such as bin/ with other programs.
created=$(grep '/$' "$manifest" || true)
rm -f "$manifest"
printf '%s\n' "$created" | sort -r | while IFS= read -r dir; do
    case "$dir" in "" | /* | *..*) continue ;; esac
    rmdir "$prefix/$dir" 2>/dev/null || true
done
rmdir "$prefix/lib/translify" 2>/dev/null || true
printf '%s\n' "Translify was removed from $prefix."
