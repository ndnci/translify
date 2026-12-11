# Migrating from 1.x

Translify 2 is a rewrite of the command line in Rust: a single native binary
that starts in milliseconds and needs no Node.js. The checks and fixes find the
same issues and write catalogs the same way, but the configuration moves to a
YAML file and a few options change.

## In short

1. Install Translify 2 ([Installation](./installation)). With npm,
   `npm install --global @ndnci/translify@2` replaces the 1.x package.
2. In each project, run:

   ```sh
   translify migrate
   ```

3. Commit `.translify/config.yml` and the removal of `translify.config.*`.
4. Move API keys out of the configuration into the environment or `.env` (see
   below), if `migrate` warned about them.

## What `translify migrate` does

It finds the Translify 1 configuration of the project (`translify.config.ts`,
`.js`, `.mjs`, `.cjs` or `.json`, at the root or in `config/` or `.config/`),
converts it to `.translify/config.yml`, then removes the old file (and the
`config/` or `.config/` directory if that leaves it empty).

The old file is **read, not run**: Translify understands literals, `as const`,
`satisfies`, `defineConfig(...)`, constants declared in the file, spreads of
them and `process.env.X`. Whatever it cannot read this way is left out and
listed, so nothing is copied silently wrong. The converted file holds only the
values the old file set; everything else keeps its default.

```text
$ translify migrate
✔ Migrated translify.config.ts to .translify/config.yml
warning: ai_translation.enabled is gone: `translate` and `review` run when an API key is set
```

| Option        | Description                                                                    |
| ------------- | ------------------------------------------------------------------------------ |
| `--dry-run`   | Print the new configuration and the notes without writing anything             |
| `--all [DIR]` | Migrate every Translify 1 project below `DIR` (default: the current directory) |

`--all` walks the directory tree, skipping `node_modules`, build output and
hidden directories, and migrates each project it finds; a monorepo with several
apps is converted in one command. It exits with `1` if any project failed, after
trying all of them.

### Automatic migration

Any other command run in a Translify 1 project migrates it first when it runs in
a terminal, prints what it did, then goes on. Outside a terminal, such as in CI,
it changes nothing and stops with exit code `2` and a message asking you to run
`translify migrate`, so that a pipeline never rewrites files behind your back.

## What changes

| Translify 1                                          | Translify 2                                                                              |
| ---------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| `translify.config.ts` (or `.js`, `.json`)            | `.translify/config.yml`, the only format read                                            |
| `defineConfig` and `@ndnci/translify/config`         | Gone: the file is YAML, with a [JSON Schema](./configuration#json-schema) for editors    |
| `ai_translation: { ... }`                            | `ai: { ... }`, same fields                                                               |
| `ai_translation.enabled`                             | Gone: `translate` and `review` run when the API key is set                               |
| `openai_api_key`, `openrouter_api_key` in the config | Gone: the key comes from the environment or `.env` (`ai.api_key_env` names the variable) |
| `runtime.messages` in the config                     | Gone: pass the catalogs to `createI18n` in the code                                      |
| `translify config-upgrade`                           | Gone: missing settings simply keep their defaults                                        |
| `translify version`                                  | `translify --version`                                                                    |
| `translify upgrade` (npm only)                       | `translify upgrade` reruns the installer, or prints the npm command                      |
| Node.js 22+ required                                 | No runtime needed for the command; Node.js only for the npm runtime library              |

### API keys

A Translify 1 configuration often had
`openai_api_key: process.env.OPENAI_API_KEY`. That is the default in Translify
2, so `migrate` drops the line and nothing else is needed. A key read from
another variable, such as `process.env.MY_KEY`, becomes
`ai.api_key_env: MY_KEY`. A key written literally in the file is **not** copied:
put it in `.env` (and keep `.env` out of git). See
[The API key](./configuration#the-api-key).

### `translate --dry-run`

`translify translate --dry-run` now sends nothing to the provider: it lists the
languages, files and number of keys that would be translated. It needs no API
key.

### Behavior closer to the configuration

Some differences come from following the configuration more closely:

- `detection.ignore_files_containing`, `ignore_paths_containing` and
  `ignore_filenames_matching` are applied by every command that reports
  hardcoded text (`check-hardcoded`, `audit`, `hardcoded-fix`), and to nothing
  else.
- In a project with one directory per language, `add-missing` and `audit-fix`
  write each new key to the file of its group (`translations.split`), not to the
  first file of the language.
- Commands that add keys refuse to turn an object into a string or the reverse:
  a key `home` cannot be added next to `home.title`. They report the conflict
  instead of overwriting the object.

## The application runtime

`@ndnci/translify/runtime`, `/react`, `/next`, `/vue`, `/svelte`, `/angular`,
`/solid` and `/locales` are unchanged. Code that imported the configuration file
to pass it to `createI18n` or `createNextI18n` now passes the values it needs,
or reads the YAML file on the server with
[`readConfig`](./runtime#reading-the-configuration). `@ndnci/translify/server`
reads `.translify/config.yml` by itself.
