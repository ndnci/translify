# `translify add-missing`

Adds the keys used in the code to the catalogs that lack them.

```sh
translify add-missing --dry-run
translify add-missing
translify add-missing --empty
```

## What it does

1. Extracts every key used in the source files, namespaces included (see
   [`namespace_functions`](/guide/configuration#extraction)).
2. Loads the catalogs of `translations.files`.
3. Adds the keys each language lacks: with the default language's text, or empty
   with `--empty` (the default language itself always gets empty values for keys
   it lacks).
4. Writes only the new keys: the indentation, key order and spacing of each file
   stay as they were, so the diff shows the added lines alone.

With one directory per language (`messages/fr/auth.json`,
`messages/fr/home.json`), a new key goes to the file of its group, as
[`translations.split`](/guide/configuration#translations-split) defines it:
`auth.login.title` goes to `auth.json`, and a group without a file yet gets one.

A key that would replace an object (`home` next to `home.title`) or go inside a
text value (`home.title.short` when `home.title` is a text) is not added: it is
reported as a conflict instead, and nothing is overwritten.

```text
✔ Added 12 keys across 2 files

Results
  en       messages/en.json  +8 added
  fr       messages/fr.json  +12 added
  de       messages/de.json  up to date
```

`add-missing` only adds; it never removes. [`check-unused`](./check-unused)
lists keys that may be stale, and `audit-fix --include unused` removes them.

## Options

| Option      | Description                                                                     |
| ----------- | ------------------------------------------------------------------------------- |
| `--empty`   | Add the keys with empty values instead of copies of the default language's text |
| `--dry-run` | Show what would change without writing anything                                 |

And the [global options](./#global-options).

## Exit codes

- `0`: the keys were added, or would be with `--dry-run`;
- `2`: the configuration or a catalog could not be read.
