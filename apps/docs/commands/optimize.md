# `translify optimize`

Sorts the keys of the catalogs and counts their empty values.

## Usage

```bash
translify optimize
translify optimize --dry-run
translify optimize --no-sort
```

## What it does

- **Sorts keys** at every nesting level, in the order JavaScript sorts strings,
  for stable diffs;
- **counts empty values** (keys present with an empty string);
- keeps each file's indentation and line endings.

## Example output

```text
✔ Sorted 2 files of 3

Optimize results
  de       messages/de.json  187 keys  12 empty
  en       messages/en.json  187 keys
  fr       messages/fr.json  187 keys
```

## Options

| Option      | Description                                       |
| ----------- | ------------------------------------------------- |
| `--no-sort` | Do not sort the keys; only count the empty values |
| `--dry-run` | Show what would change without writing anything   |

And the [global options](./#global-options).

## Tip: run optimize in CI

`translify optimize --dry-run` reports the files that are not sorted without
changing them.

## Exit codes

- `0`: the changes were written, or shown with `--dry-run`;
- `2`: the command could not run (configuration, options, unreadable file).
