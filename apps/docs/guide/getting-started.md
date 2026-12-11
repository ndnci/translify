# Quick Start

Get Translify running in an existing project in a few minutes.

## 1. Install Translify

```sh
curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh
```

On Windows, with npm or Docker: see [Installation](./installation).

## 2. Create the configuration

In your project's root:

```sh
translify init
```

This writes `.translify/config.yml`, every setting with its default, and
`messages/en.json` when the project has no `messages/` directory yet. A project
that still has a Translify 1 `translify.config.ts` is converted with
`translify migrate` instead: see [Migrating from 1.x](./migrating).

```yaml
# yaml-language-server: $schema=https://ndnci.github.io/translify/schema/config.json
source:
  include: ['src/**/*.{ts,tsx,js,jsx}', 'app/**/*.{ts,tsx,js,jsx}']

translations:
  default_language: en
  files: ['messages/**/*.json']

extraction:
  translation_functions: [t, i18n.t, translate, $t]
  namespace_functions: [useTranslations, getTranslations]
```

Adjust the patterns to your project, then check the result:

```sh
translify check-config
```

Every setting is described in [Configuration](./configuration). The first line
gives editors with a YAML language server completion and validation.

## 3. Run a health audit

```sh
translify audit
```

Every check in one pass: missing keys, unused keys, duplicate values and keys,
keys inconsistent across languages, and text left hardcoded in the code. Each
check also exists on its own (`check-missing`, `check-unused`, …).

## 4. Fix what needs no judgment

```sh
translify add-missing --dry-run
translify add-missing
translify audit-fix
```

`add-missing` adds the keys used in the code to the catalogs that lack them,
keeping the formatting of each file. `audit-fix` also removes unused keys and
duplicate declarations. Every command that writes has `--dry-run`.

## 5. Translate and review with AI

Set the API key of the configured provider in the environment or in the
project's `.env` (never in the configuration file):

```sh
echo 'OPENAI_API_KEY=sk-...' >> .env
translify translate --dry-run   # what would be sent; nothing is sent
translify translate
translify review                # score the existing translations
```

See [`translate`](/commands/translate), [`review`](/commands/review) and
[Choosing an AI model](./models).

## Using in CI

```yaml
- name: i18n audit
  run: |
    curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh
    ~/.local/bin/translify audit
```

Or with the image:
`docker run --rm -v "$PWD:/work" ghcr.io/ndnci/translify audit`. Checks exit
with code `1` when they find issues; see [exit codes](/commands/#exit-codes).
