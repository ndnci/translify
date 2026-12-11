# `translify split-translations`

Splits catalogs into one file per group of keys.

## Usage

```bash
translify split-translations --dry-run
translify split-translations --groups "tools=tool|foo,auth=auth"
translify split-translations --groups "legal=privacy|terms" --group-match both
translify split-translations --output-pattern "messages/{language}/{group}.json"
```

## Grouping

By default, Translify groups by the first dot-key segment:

```json
{
  "auth": { "login": "Log in" },
  "tools": { "title": "Tools" }
}
```

becomes:

```text
messages/en/auth.json
messages/en/tools.json
```

Use `--groups` when several contexts should share a file. For example,
`--groups "tools=tool|foo"` puts keys such as `ToolsPage.*`,
`AiImageGeneratorTool.*`, and `FooPage.*` into `tools.json`.

By default, custom group matchers inspect full dot-keys. Use
`--group-match values` to match translated values instead, or
`--group-match both` to allow either keys or values to match.

The options default to the
[`translations.split`](/guide/configuration#translations-split) settings, so a
project can keep its grouping in the configuration; `--groups` adds to the
configured groups. The same settings decide which file receives the keys added
later by `add-missing`, `audit-fix` and `hardcoded-fix`.

## Options

| Option                       | Description                                                                                                                                                         |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--depth <N>`                | Dot-key depth of the default grouping (default: `translations.split.depth`, 1)                                                                                      |
| `--groups <GROUPS>`          | More custom groups, after those of `translations.split.groups`: `tools=tool\|foo,auth=auth`                                                                         |
| `--group-match <MODE>`       | What custom groups look at: `keys`, `values` or `both` (default: `translations.split.group_match`)                                                                  |
| `--output-pattern <PATTERN>` | A group file's path, with `{language}` and `{group}` (default: `translations.split.output_pattern`, else a directory named after the language next to each catalog) |
| `--keep-source`              | Keep the catalogs that were split instead of removing them                                                                                                          |
| `--dry-run`                  | Show what would change without writing anything                                                                                                                     |

And the [global options](./#global-options).

## Exit codes

- `0`: the changes were written, or shown with `--dry-run`;
- `2`: the command could not run (configuration, options, unreadable file).
