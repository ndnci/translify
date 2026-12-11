# `translify add-languages`

Creates the catalogs of new languages from the default language's.

## Usage

```bash
translify add-languages it de
translify add-languages it de --empty
translify add-languages it --dry-run
```

## Behavior

Translify uses the default language as the source structure.

- For `messages/en.json`, it creates `messages/it.json`.
- For split files such as `messages/en/auth.json`, it creates
  `messages/it/auth.json`.
- Existing target files are skipped.

By default, values are copied from the default language. Use `--empty` to create
the same key structure with empty string values. Afterwards, add the languages
to `routing.locales` if the application serves them, and fill them with
[`translate`](./translate).

## Options

| Argument / option | Description                                                                         |
| ----------------- | ----------------------------------------------------------------------------------- |
| `<LANGUAGE>...`   | The languages to add, as BCP 47 tags: `fr`, `de`, `pt-BR`                           |
| `--empty`         | Create the files with empty values instead of copies of the default language's text |
| `--dry-run`       | Show what would change without writing anything                                     |

And the [global options](./#global-options).

## Exit codes

- `0`: the changes were written, or shown with `--dry-run`;
- `2`: the command could not run (configuration, options, unreadable file).
