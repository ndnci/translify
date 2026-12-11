# Command reference

```text
translify [OPTIONS] <COMMAND>
```

`translify --help` lists the commands and `translify <command> --help` the
options of one.

## Commands

| Command                                      | What it does                                                                           |
| -------------------------------------------- | -------------------------------------------------------------------------------------- |
| [`init`](./init)                             | Creates `.translify/config.yml`, and `messages/en.json` when there are no catalogs yet |
| [`migrate`](./migrate)                       | Converts a Translify 1 configuration (`translify.config.*`) to `.translify/config.yml` |
| [`check-config`](./check-config)             | Checks the configuration and shows its main settings                                   |
| [`schema`](./schema)                         | Prints the JSON Schema of `.translify/config.yml`, or writes it to a file              |
| [`check-missing`](./check-missing)           | Keys used in the code and missing from a language                                      |
| [`check-unused`](./check-unused)             | Keys defined in the catalogs and used nowhere in the code                              |
| [`check-duplicates`](./check-duplicates)     | Values shared by several keys, and keys declared twice in one file                     |
| [`check-consistency`](./check-consistency)   | Keys that some languages have and others lack                                          |
| [`check-hardcoded`](./check-hardcoded)       | Text shown to users and left hardcoded in the source files                             |
| [`audit`](./audit)                           | Runs every check in one pass                                                           |
| [`add-missing`](./add-missing)               | Adds the keys used in the code to the languages that lack them                         |
| [`add-languages`](./add-languages)           | Creates the catalogs of new languages from the default language's                      |
| [`split-translations`](./split-translations) | Splits catalogs into one file per group of keys                                        |
| [`audit-fix`](./audit-fix)                   | Fixes what needs no judgment: missing keys, locale gaps, unused keys, duplicate keys   |
| [`hardcoded-fix`](./hardcoded-fix)           | Replaces hardcoded text with translation calls and adds the keys to the catalogs       |
| [`optimize`](./optimize)                     | Sorts the keys of the catalogs and counts their empty values                           |
| [`translate`](./translate)                   | Translates the missing keys with the AI model of the configuration                     |
| [`review`](./review)                         | Has the AI model score the existing translations and suggest better ones               |
| [`studio`](./studio)                         | Opens the studio in the browser: browse and edit every catalog side by side            |
| [`ui`](./ui)                                 | Opens the project, or the list of projects, in the desktop application                 |
| [`upgrade`](./upgrade)                       | Installs the latest release, or a given version, the way Translify was installed       |

## Global options

Every command accepts them, before or after its name.

| Option                  | Description                                                                             |
| ----------------------- | --------------------------------------------------------------------------------------- |
| `--cwd <DIR>` (`--dir`) | The project's directory (default: the current one; the nearest project upwards is used) |
| `-c, --config <FILE>`   | The configuration file (default: `.translify/config.yml` of the project)                |
| `-v, --verbose`         | List every item, key and file instead of the first ones                                 |
| `-h, --help`            | Print help                                                                              |
| `-V, --version`         | Print the version                                                                       |

A command run in a Translify 1 project migrates it first when it runs in a
terminal; elsewhere it stops and asks for `translify migrate`. See
[Migrating from 1.x](/guide/migrating#automatic-migration).

## Exit codes

| Code | Meaning                                                                                                                                                                                          |
| ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `0`  | Success; for a check, nothing was found                                                                                                                                                          |
| `1`  | A check found issues; `translate` or `review` could not finish (provider error); `review` outside a terminal found translations below the threshold; `migrate --all` could not convert a project |
| `2`  | The command could not run: invalid configuration or options, no project, missing API key, unreadable file                                                                                        |

Checks (`check-*` and `audit`) are meant for CI: they exit with `1` when they
find something. Commands that write (`add-missing`, `audit-fix`, …) exit with
`0` once they have written, or shown with `--dry-run`, their changes.

## Reports

`check-*` and `audit` print a readable report. `--output FILE` also writes the
findings to a file: JSON when its name ends in `.json`, plain text otherwise.
Colors are used in a terminal only, and turned off by `NO_COLOR`.
