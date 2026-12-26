<!-- Sample French paths, not English. cspell:ignore actualites propos -->

# Configuration

A Translify project is a directory with a `.translify/config.yml`. Commands run
in a subdirectory use the nearest project above it; `--cwd DIR` and
`--config FILE` choose another. `translify init` creates the file and
`translify check-config` checks it.

Every setting has a default, so an empty file is a valid configuration: keep
only what you change. Unknown fields are errors, so a typo such as
`translation:` instead of `translations:` is reported with its line and column
instead of being ignored.

## JSON Schema

The schema of the file is published at
[`https://ndnci.github.io/translify/schema/config.json`](https://ndnci.github.io/translify/schema/config.json).
Files written by `init` and `migrate` start with the line that tells editors
with a YAML language server (VS Code's YAML extension, JetBrains IDEs, Zed,
Neovim) to use it for completion, descriptions and validation:

```yaml
# yaml-language-server: $schema=https://ndnci.github.io/translify/schema/config.json
```

`translify schema` prints the schema of the installed version, and
`translify schema --out FILE` writes it.

## A complete file

Every field, with its default unless a comment says otherwise:

```yaml
# yaml-language-server: $schema=https://ndnci.github.io/translify/schema/config.json

source:
  include: ['src/**/*.{ts,tsx,js,jsx}', 'app/**/*.{ts,tsx,js,jsx}']
  exclude:
    - '**/*.test.*'
    - '**/*.spec.*'
    - '**/*.stories.*'
    - '**/node_modules/**'
    - '**/dist/**'
    - '**/build/**'
    - '**/.next/**'
    - '**/.turbo/**'

translations:
  default_language: en
  files: ['messages/**/*.json', 'locales/**/*.json', 'i18n/**/*.json']
  split:
    depth: 1
    groups: [] # example: [auth, { name: tools, match: [tool, '^admin\.'] }]
    group_match: keys
    # output_pattern: "messages/{language}/{group}.json"   (not set by default)

routing:
  locales: [] # example: [en, fr]
  locale_prefix: as-needed
  locale_detection: true
  locale_cookie:
    name: translify_locale
    max_age: 31536000
    same_site: lax
    secure: false
  pathnames: {} # example: { /about: { en: /about, fr: /a-propos } }
  base_path: ''
  trailing_slash: preserve

runtime:
  locale: auto
  missing_message: key
  # time_zone: Europe/Paris   (not set by default)

extraction:
  translation_functions: [t, i18n.t, translate, $t]
  namespace_functions: [useTranslations, getTranslations]
  ignored_words: [OK, API, ID, URL, HTTP, HTTPS]
  ignored_patterns: ['^v\d+', '^\d+(\.\d+)*$', '^[A-Z_]+$', '^https?://']
  custom_regex_patterns: []
  include_comments: false

detection:
  ignore_files_containing: []
  ignore_paths_containing: []
  ignore_filenames_matching: []

ai:
  provider: openai
  model: gpt-5.6-luna
  # base_url: http://localhost:11434/v1   (another OpenAI-compatible API)
  # api_key_env: MY_OPENAI_KEY   (default: OPENAI_API_KEY or OPENROUTER_API_KEY)
  check_models: true
  # extra_body: { reasoning_effort: none }
  temperature: 0
  batch_size: 50
  verify: false
  # verify_model: gpt-5.6-luna   (default: model)
  values_only: false
  request_timeout: 180
  wait_on_rate_limit: false
  max_rate_limit_wait: 21600
```

## `source`

The files scanned for translation keys and hardcoded text, as glob patterns
relative to the project. JavaScript and TypeScript files are parsed, JSX and TSX
included.

| Field     | Type          | Default                                                                   | Description            |
| --------- | ------------- | ------------------------------------------------------------------------- | ---------------------- |
| `include` | list of globs | `src/**/*.{ts,tsx,js,jsx}`, `app/**/*.{ts,tsx,js,jsx}`                    | The files to scan      |
| `exclude` | list of globs | tests, specs, stories, `node_modules`, `dist`, `build`, `.next`, `.turbo` | The files to leave out |

## `translations`

The JSON catalogs.

| Field              | Type          | Default                                                     | Description                                                    |
| ------------------ | ------------- | ----------------------------------------------------------- | -------------------------------------------------------------- |
| `default_language` | string        | `en`                                                        | BCP 47 tag of the reference language, the source of the others |
| `files`            | list of globs | `messages/**/*.json`, `locales/**/*.json`, `i18n/**/*.json` | The catalogs; a pattern starting with `!` excludes files       |
| `split`            | mapping       | see below                                                   | How keys are distributed between the files of a language       |

A language has either one file (`messages/en.json`) or one directory
(`messages/en/auth.json`, `messages/en/common.json`). The language is the file
name when it looks like a language tag (`en`, `pt-BR`, `zh_Hant`), otherwise the
nearest directory that does. A directory named after the default language marks
its parent as holding one directory per language, so that a group file with a
short name, such as `messages/fr/faq.json`, belongs to `fr`. In both layouts a
file holds full dot keys: the keys of `messages/en/auth.json` start with `auth.`
only if its JSON does. `*` and `**` skip names starting with a dot unless the
pattern names them.

### Several catalogs in one project

A project can hold independent catalogs, such as one per application, each in
its own directory:

```text
messages/web/en.json      apps/web/messages/en/common.json
messages/web/fr.json      apps/web/messages/fr/common.json
messages/mobile/en.json   apps/api/messages/en/common.json
messages/mobile/fr.json   apps/api/messages/fr/common.json
```

[`translate`](/commands/translate) and the desktop application translate each
file from the source in its own directory. The other commands that compare
languages still read **all the files of a language as one catalog**:

- [`review`](/commands/review) reviews only the last text of a key that several
  catalogs hold with different texts, and warns about it;
- [`check-missing`](/commands/check-missing),
  [`check-consistency`](/commands/check-consistency) and
  [`audit`](/commands/audit) do not report a key missing from one catalog when
  another one of the same language has it;
- [`add-missing`](/commands/add-missing) and [`audit-fix`](/commands/audit-fix)
  add a missing key to one catalog of each language only.

To use these commands on each application separately, give each one its own
`.translify/config.yml`.

### `translations.split`

Used by [`split-translations`](/commands/split-translations), and by the
commands that add keys (`add-missing`, `audit-fix`, `hardcoded-fix`) to decide
which file of a split language receives a new key.

| Field            | Type                     | Default | Description                                                                                                                |
| ---------------- | ------------------------ | ------- | -------------------------------------------------------------------------------------------------------------------------- |
| `depth`          | integer, 1 or more       | `1`     | Dot-key depth of the default grouping: 1 puts `auth.login.title` in `auth.json`                                            |
| `groups`         | list                     | `[]`    | Custom groups, written to their own file; checked before the default grouping                                              |
| `group_match`    | `keys`, `values`, `both` | `keys`  | What the matchers of custom groups look at: the dot keys, the default language's values, or both                           |
| `output_pattern` | string                   | not set | A group file's path with `{language}` and `{group}`; by default, a directory named after the language next to each catalog |

A group is a name (`tools`, short for `{ name: tools, match: [tools] }`) or a
mapping with `name` (the file name, without `.json`) and `match`, a list of
case-insensitive substrings or regular expressions.

## `routing`

How the [application runtime](./runtime) maps locales to URLs. The command line
does not use it.

| Field              | Type                           | Default     | Description                                                                 |
| ------------------ | ------------------------------ | ----------- | --------------------------------------------------------------------------- |
| `locales`          | list of tags                   | `[]`        | The locales the application serves; must include the default language       |
| `locale_prefix`    | `always`, `as-needed`, `never` | `as-needed` | Whether URLs carry the locale: always, except for the default one, or never |
| `locale_detection` | boolean                        | `true`      | Detect the locale from the cookie, then the `Accept-Language` header        |
| `locale_cookie`    | mapping or `false`             | see below   | The cookie that remembers a chosen locale; `false` for none                 |
| `pathnames`        | mapping                        | `{}`        | Internal paths mapped to one public path, or to one per locale              |
| `base_path`        | string                         | `''`        | The application's base path, such as `/shop`                                |
| `trailing_slash`   | `preserve`, `always`, `never`  | `preserve`  | Trailing slashes of the generated URLs                                      |

`locale_cookie` fields: `name` (`translify_locale`), `max_age` in seconds
(`31536000`, a year), `same_site` (`lax`, `strict` or `none`; `lax`) and
`secure` (`false`).

```yaml
routing:
  locales: [en, fr]
  pathnames:
    /about: { en: /about, fr: /a-propos }
    /blog/[slug]: { en: /blog/[slug], fr: /actualites/[slug] }
```

Dynamic segments keep the same name in every locale.

## `runtime`

Options of the application runtime, read by
[`@ndnci/translify/server`](./runtime#node-and-serverless).

| Field             | Type                    | Default | Description                                                              |
| ----------------- | ----------------------- | ------- | ------------------------------------------------------------------------ |
| `locale`          | string                  | `auto`  | The initial locale, or `auto` to detect it                               |
| `missing_message` | `key`, `empty`, `throw` | `key`   | What a missing message renders as: its key, nothing, or an error         |
| `time_zone`       | IANA time zone          | not set | A fixed time zone, so that the server and the browser render dates alike |

## `extraction`

How translation calls are recognized in the source files.

| Field                   | Type            | Default                                   | Description                                                                                            |
| ----------------------- | --------------- | ----------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `translation_functions` | list            | `t`, `i18n.t`, `translate`, `$t`          | Functions or member expressions whose first argument is a key                                          |
| `namespace_functions`   | list            | `useTranslations`, `getTranslations`      | Functions whose first argument (or `namespace` property) prefixes the keys of the function they return |
| `ignored_words`         | list            | `OK`, `API`, `ID`, `URL`, `HTTP`, `HTTPS` | Words never reported as hardcoded text                                                                 |
| `ignored_patterns`      | list of regexes | versions, numbers, constants, URLs        | Strings matching one are never reported as hardcoded text                                              |
| `custom_regex_patterns` | list of regexes | `[]`                                      | More patterns, added to `ignored_patterns`                                                             |
| `include_comments`      | boolean         | `false`                                   | Include comments in the reports                                                                        |

With `namespace_functions`, `const t = useTranslations('Home')` makes
`t('title')` the key `Home.title`. Wrappers around these functions, such as a
`useFeatureI18n` hook that returns several translators bound to different
namespaces, are recognized without settings: Translify follows the hook's own
definition through relative imports and `tsconfig` path aliases. Regular
expressions follow JavaScript syntax, lookarounds included.

## `detection`

Files to leave out of hardcoded-text detection (`check-hardcoded`, `audit`,
`hardcoded-fix`). Keys are still extracted from them.

| Field                       | Type            | Default | Description                                                             |
| --------------------------- | --------------- | ------- | ----------------------------------------------------------------------- |
| `ignore_files_containing`   | list            | `[]`    | Files whose content contains one of these strings, such as `@generated` |
| `ignore_paths_containing`   | list            | `[]`    | Files whose path contains one of these strings, such as `__mocks__`     |
| `ignore_filenames_matching` | list of regexes | `[]`    | Files whose name matches one of these                                   |

## `ai`

The provider and model used by [`translate`](/commands/translate),
[`review`](/commands/review) and the [studio](/commands/studio).

| Field                 | Type                   | Default        | Description                                                                                      |
| --------------------- | ---------------------- | -------------- | ------------------------------------------------------------------------------------------------ |
| `provider`            | `openai`, `openrouter` | `openai`       | The provider                                                                                     |
| `base_url`            | URL                    | none           | The root of another [OpenAI-compatible API](/providers/openai-compatible)                        |
| `model`               | string                 | `gpt-5.6-luna` | The model: an OpenAI model, any slug of openrouter.ai/models, or any name `base_url` knows       |
| `api_key_env`         | string                 | see below      | The environment variable that holds the API key                                                  |
| `check_models`        | boolean                | `true`         | Check the provider and the key before a run, with its list of models                             |
| `extra_body`          | mapping                | none           | [More fields](/providers/openai-compatible#more-request-fields) of the JSON body of each request |
| `temperature`         | number, 0 to 2         | `0`            | Sampling temperature: 0 gives the most consistent translations                                   |
| `batch_size`          | integer, 1 to 500      | `50`           | Keys sent in one `translate` request                                                             |
| `verify`              | boolean                | `false`        | Ask a second pass to check and correct each translated batch                                     |
| `verify_model`        | string                 | `model`        | The model of that second pass                                                                    |
| `values_only`         | boolean                | `false`        | Send only the source values, without their keys                                                  |
| `request_timeout`     | integer, 1 to 1800     | `180`          | Seconds the provider has to finish answering one request                                         |
| `wait_on_rate_limit`  | boolean                | `false`        | Wait until a rate limit or a quota resets, even for hours                                        |
| `max_rate_limit_wait` | integer, 1 to 2678400  | `21600`        | The longest of these waits for one request, in seconds                                           |

For the lowest cost with OpenRouter, start with `provider: openrouter` and
`model: deepseek/deepseek-v4.1-flash`. See [Choosing an AI model](./models). For
any other service, such as a gateway or a local model, see
[OpenAI-compatible providers](/providers/openai-compatible).

### Time limits

`request_timeout` covers a whole request, from the connection to the last byte
of the answer: a provider that keeps the connection open without answering does
not extend it. A request that takes longer is made again, like one that fails
because of the network or a server error: up to four times, and for no longer in
all than three times `request_timeout`, or five minutes if that is longer. Each
new attempt is announced with its reason.

Raise it for a slow model, or reduce `batch_size` so that each answer is
shorter. Two limits are fixed: 10 seconds to connect, and 20 seconds for the
check of the provider that `translate` makes before it starts (a minute with its
retries).

The provider may bill a request that was given up and made again twice.

### Rate limits and quotas

A provider answers HTTP 429 when requests come too fast, or when the quota of a
plan is used up until it renews. Translify never makes the request again before
the time given by the `Retry-After` header, in seconds or as a date.

By default, it only waits when that takes a minute at most, up to four times.
Beyond, it stops, says when the limit resets, and keeps the finished batches.

With `wait_on_rate_limit: true`, it waits until the limit resets, even hours
later, then goes on by itself:

- `max_rate_limit_wait` limits the waits of one request, added up. When the
  limit resets later than that, the run stops at once instead of waiting for
  nothing; the next request starts from zero, so that a long run can use several
  windows of a quota.
- These waits do not count in `request_timeout`, nor in the retries after a
  failure.
- When the provider does not say when the limit resets, up to eight more
  attempts are made in some twenty minutes, further and further apart.
- A computer that sleeps during the wait goes on when it wakes up, if the time
  has come.

A refused key (HTTP 401), an account without credit (402, or 429 with a code
such as `insufficient_quota`) and a forbidden request (403) are never tried
again. A run never moves to another provider, model or key.

The [studio](/commands/studio) does not make these long waits: it shows when the
limit resets.

### The API key

The API key is never written in the configuration file: the file is meant to be
committed. Translify reads it from the environment variable named by
`ai.api_key_env`, by default `OPENAI_API_KEY` with OpenAI and
`OPENROUTER_API_KEY` with OpenRouter. With `ai.base_url` there is no default: no
key is sent unless `ai.api_key_env` names one. When the variable is not set in
the environment, it is read from the project's `.env` files: `.env`,
`.env.local`, then `.env.$NODE_ENV` and `.env.$NODE_ENV.local` when `NODE_ENV`
is set, a later file overriding an earlier one. A variable set in the
environment wins over the files.

```sh
# .env (keep it out of git)
OPENROUTER_API_KEY=sk-or-...
```

`translate --dry-run` and every command but `translate`, `review` and the
studio's AI actions work without a key.

## Checking the file

```sh
translify check-config
```

prints the main settings and whether the API key is set. A file that is not
valid stops every command with an error pointing to the line and field:

```text
error: .translify/config.yml:4:3: unknown field `translation`, expected one of `source`, `translations`, `routing`, `runtime`, `extraction`, `detection`, `ai`
```

## Reading the configuration in an application

The [application runtime](./runtime) does not read YAML in the browser. On the
server, `@ndnci/translify/server` finds `.translify/config.yml` the same way the
command does and applies the same defaults:

```ts
import { readConfig } from '@ndnci/translify/server';

const { root, config } = readConfig(); // config.translations, config.routing, config.runtime
```
