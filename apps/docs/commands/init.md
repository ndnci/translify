<!-- Sample French path, not English. cspell:ignore propos -->

# `translify init`

Creates the configuration of a project.

```sh
translify init
translify init --force   # replace an existing configuration
```

## What it creates

- `.translify/config.yml`: every setting with its default, commented, ready to
  adjust (see [Configuration](/guide/configuration));
- `messages/en.json`, an empty catalog, when the project has no `messages/`
  directory yet.

In a Translify 1 project (with a `translify.config.*`), `init` stops and asks
for [`translify migrate`](./migrate), which converts the old file instead of
starting from the template.

```text
$ translify init
  + .translify/config.yml
  + messages/en.json
✔ Translify is set up. Next:
  1. adjust .translify/config.yml to the project
  2. translify audit          a report of missing, unused, duplicate and inconsistent keys
  3. translify add-missing    adds the keys used in the code to the catalogs
```

## The generated file

```yaml
# yaml-language-server: $schema=https://ndnci.github.io/translify/schema/config.json
# Translify's configuration: https://ndnci.github.io/translify/guide/configuration
# Every setting has a default: remove what you do not change.

source:
  include: ['src/**/*.{ts,tsx,js,jsx}', 'app/**/*.{ts,tsx,js,jsx}']
  exclude:
    [
      '**/*.test.*',
      '**/*.spec.*',
      '**/*.stories.*',
      '**/node_modules/**',
      '**/dist/**',
      '**/build/**',
      '**/.next/**',
      '**/.turbo/**',
    ]

translations:
  default_language: en
  files: ['messages/**/*.json']
  split:
    depth: 1
    groups: []
    # - { name: tools, match: [tool] }
    group_match: keys
    # output_pattern: "messages/{language}/{group}.json"

routing:
  locales: [en]
  locale_prefix: as-needed # always, as-needed or never
  locale_detection: true
  pathnames: {}
  # /about: { en: /about, fr: /a-propos }

extraction:
  translation_functions: [t, i18n.t, translate, $t]
  # Wrappers around these, such as a useFeatureI18n hook, are recognized without settings.
  namespace_functions: [useTranslations, getTranslations]
  ignored_words: [OK, API, ID, URL, HTTP, HTTPS]

# translate and review: the API key comes from OPENAI_API_KEY (or OPENROUTER_API_KEY), in the
# environment or a .env file, never from this file.
ai:
  provider: openai # openai or openrouter
  # base_url: http://localhost:11434/v1 # any other OpenAI-compatible API, with api_key_env
  model: gpt-5.6-luna
  batch_size: 50
```

With OpenRouter, Translify recommends `deepseek/deepseek-v4.1-flash`; see the
[model guide](/guide/models).

## Options

| Option    | Description                       |
| --------- | --------------------------------- |
| `--force` | Replace an existing configuration |

And the [global options](./#global-options).

## Exit codes

- `0`: the configuration was created;
- `2`: it already exists, or the project has a Translify 1 configuration
  (without `--force`), or a file could not be written.
