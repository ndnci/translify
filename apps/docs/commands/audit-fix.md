# `translify audit-fix`

Fixes what needs no judgment: missing keys, locale gaps, unused keys and
duplicate key declarations.

## Usage

```bash
translify audit-fix --dry-run
translify audit-fix --include missing,locale-consistency
translify audit-fix --exclude unused
```

## Supported fixes

| Check                | Behavior                                                                                          |
| -------------------- | ------------------------------------------------------------------------------------------------- |
| `missing`            | Adds keys used in code but missing from translations                                              |
| `unused`             | Removes keys not referenced in source files                                                       |
| `duplicate-keys`     | Keeps only the last declaration of a key declared twice in one object, the one `JSON.parse` keeps |
| `locale-consistency` | Mirrors default-language keys into missing locales                                                |

New keys go to the file of their group in a project with one directory per
language, as with [`add-missing`](./add-missing), and a key that would overwrite
an object is reported instead of added.

Duplicate values and hardcoded text are reported by `audit` but are not changed
automatically because they require product or code decisions.

## Options

| Option              | Description                                                                                                |
| ------------------- | ---------------------------------------------------------------------------------------------------------- |
| `--include <FIXES>` | Comma-separated fixes to apply (default: all): `missing`, `unused`, `duplicate-keys`, `locale-consistency` |
| `--exclude <FIXES>` | Comma-separated fixes to skip                                                                              |
| `--empty`           | Add missing keys with empty values instead of copies of the default language's text                        |
| `--dry-run`         | Show what would change without writing anything                                                            |

And the [global options](./#global-options).

## Exit codes

- `0`: the changes were written, or shown with `--dry-run`;
- `2`: the command could not run (configuration, options, unreadable file).
