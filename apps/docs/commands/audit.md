# `translify audit`

Run a full i18n health audit — every check in one pass.

## Usage

```bash
translify audit
translify audit --verbose
translify audit --cwd apps/web
translify audit --output report.json
```

## What it checks

| Check                  | Description                                           |
| ---------------------- | ----------------------------------------------------- |
| Missing keys           | Keys used in source but absent from translation files |
| Unused keys            | Keys in translation files never referenced in code    |
| Duplicate values       | Multiple keys sharing the same translated string      |
| Duplicate keys         | The same key declared twice in one raw JSON file      |
| Locale inconsistencies | A key present in one locale but missing from another  |
| Hardcoded text         | User-facing text not wrapped in translation calls     |

## Example output

```text
Translify audit 2026-01-15T10:30:00.000Z

Overview
  Source files       42
  Catalogs           3
  Keys used          187

Checks
  Check                   Issues
  ──────────────────────  ──────
  Missing keys            0
  Unused keys             12
  Duplicate values        0
  Duplicate keys          0
  Locale inconsistencies  2
  Hardcoded text          3

Unused keys
  ⚠ [en] old.navbar.home
  ⚠ [en] deprecated.footer.link
  …

✖ Audit found 17 issues
```

## Exit codes

- `0`: every check passed;
- `1`: one or more issues found;
- `2`: the command could not run (configuration, options, unreadable file).

This makes it ready for CI:

```yaml
- run:
    docker run --rm -v "$PWD:/work" ghcr.io/ndnci/translify audit --output
    audit.json
```

## Options

| Option            | Description                                                                         |
| ----------------- | ----------------------------------------------------------------------------------- |
| `--output <FILE>` | Also write the findings to FILE: JSON when it ends in `.json`, plain text otherwise |

And the [global options](./#global-options); `--verbose` lists every finding
instead of the first ones.

## Notes

For split translation projects, all files for the same language are treated as
one logical catalog. For example, `messages/en/auth.json` and
`messages/en/tools.json` are checked together before Translify reports a key as
missing from `en`.
