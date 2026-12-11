# `translify hardcoded-fix`

Replaces hardcoded text with translation calls and adds the keys to the
catalogs.

## Usage

```bash
translify hardcoded-fix --dry-run
translify hardcoded-fix --function t
translify hardcoded-fix --context MarketingPage
translify hardcoded-fix --empty
```

## Behavior

Translify scans the same hardcoded text detected by `check-hardcoded`. For each
replaceable occurrence it:

- reuses an existing default-language translation when the value already exists,
- otherwise generates a key from a context and the text value,
- adds the generated key to every language,
- replaces JSX text and visible string literals with translation calls.

When a file already has a local translator from `useTranslations` or
`getTranslations`, that translator and namespace are reused. Otherwise,
Translify derives a context from the file path and uses the configured
translation function, or `--function` when provided.

## Options

The source files are edited in place, only where the text was; files left out by
the [`detection`](/guide/configuration#detection) settings are not touched.

| Option              | Description                                                                                                            |
| ------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| `--function <NAME>` | The function to call in files without a translator variable (default: the first of `extraction.translation_functions`) |
| `--context <NAME>`  | The context (first key segment) of every new key, instead of the file's                                                |
| `--empty`           | Add empty values to the other languages instead of the text itself                                                     |
| `--dry-run`         | Show what would change without writing anything                                                                        |

And the [global options](./#global-options).

## Exit codes

- `0`: the changes were written, or shown with `--dry-run`;
- `2`: the command could not run (configuration, options, unreadable file).
