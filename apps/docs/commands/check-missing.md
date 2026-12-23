# `translify check-missing`

Detect translation keys that are used in source code but missing from one or
more translation files.

## Usage

```bash
translify check-missing
translify check-missing --output report.json
```

## Example output

```text
✖ Found 3 missing keys

  [fr] messages/fr.json
    ✖ home.hero.subtitle  src/app/page.tsx:14
    ✖ profile.edit.title  src/app/profile/page.tsx:8

  [de] messages/de.json
    ✖ home.hero.subtitle  src/app/page.tsx:14

ℹ Run `translify add-missing` to add the missing keys.
```

Keys are found with `extraction.translation_functions` and
`extraction.namespace_functions` (see
[Configuration](/guide/configuration#extraction)). With one directory per
language, every file of a language counts: `messages/fr/auth.json` and
`messages/fr/home.json` are one catalog. So are
[catalogs of different applications](/guide/configuration#several-catalogs-in-one-project).

## Options

| Option            | Description                                                                         |
| ----------------- | ----------------------------------------------------------------------------------- |
| `--output <FILE>` | Also write the findings to FILE: JSON when it ends in `.json`, plain text otherwise |

And the [global options](./#global-options).

## Exit code

- `0`: no missing keys
- `1`: missing keys found
- `2`: the command could not run (configuration, options, unreadable file)

## Tip

Run `translify add-missing` after `translify check-missing` to automatically add
the missing keys with empty values (or copied from your default language).
