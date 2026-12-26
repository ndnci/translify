<!-- Sample translations, not English. cspell:ignore propos -->

<div align="center">
  <img src="https://raw.githubusercontent.com/ndnci/translify/main/assets/logo.png" alt="Translify logo" width="120" />

  <h1>⚡ Translify</h1>
  <p><strong>Complete i18n toolkit — runtime, studio, extract, sync, detect, translate, review.</strong></p>
  <p>One native command for your catalogs, one runtime library for your application.</p>

  <a href="https://ndnci.github.io/translify/">
    <img alt="Documentation" src="https://img.shields.io/badge/docs-ndnci.github.io%2Ftranslify-0070f3?style=flat-square" />
  </a>
  <a href="https://www.npmjs.com/package/@ndnci/translify">
    <img alt="npm version" src="https://img.shields.io/npm/v/@ndnci/translify?style=flat-square&color=0070f3" />
  </a>
  <a href="https://www.npmjs.com/package/@ndnci/translify">
    <img alt="npm downloads" src="https://img.shields.io/npm/dm/@ndnci/translify?style=flat-square&color=0070f3" />
  </a>
  <a href="https://github.com/ndnci/translify/blob/main/LICENSE">
    <img alt="License" src="https://img.shields.io/github/license/ndnci/translify?style=flat-square&color=0070f3" />
  </a>
  <a href="https://github.com/ndnci/translify/actions">
    <img alt="CI" src="https://img.shields.io/github/actions/workflow/status/ndnci/translify/ci.yml?style=flat-square&label=CI&color=0070f3" />
  </a>
</div>

---

## What is Translify?

**Translify** is an i18n toolkit: a native command that checks, fixes,
translates and reviews the translation catalogs of a project, and a runtime
library that renders them in the application.

- **Add missing keys** to translation files across languages, preserving
  existing formatting
- **Split large translation files** into context files while still treating each
  language as one catalog
- **Detect** unused, missing, duplicate, and cross-locale inconsistent
  translation entries, plus hardcoded user-facing text
- **Translate** automatically via AI: OpenAI, OpenRouter, or any service with an
  OpenAI-compatible API, local models included
- **Review** existing translations: an AI model scores them and suggests better
  ones, which you accept, edit or skip
- **Edit and translate visually** in a local browser studio, or in the desktop
  application
- **Audit** your entire i18n health in one command
- **Fix** deterministic audit issues with `--dry-run` previews
- **Render translations** across Vanilla JavaScript, React, Next.js, Vue,
  Svelte, Angular, Solid, and server runtimes with ICU plurals, locale fallback,
  SSR-safe formatting, and typed catalog keys

The `translify` command is a single static binary: it runs without Node.js, in
CI, in a Docker image or on a developer's machine.

Translify also exports a normalized, browser-safe world locale database with 250
country/territory entries and the complete current language registry:

```ts
import { getCountry, getLanguage } from '@ndnci/translify/locales';

getCountry('FR'); // names, codes, currencies, date/week formats, time zones, languages…
getLanguage('ce'); // Chechen (ISO aliases are supported)
```

---

## Install

```sh
# Linux and macOS
curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh

# Windows (PowerShell)
irm https://github.com/ndnci/translify/releases/latest/download/install.ps1 | iex

# npm, globally or in a project next to the runtime library
npm install --save-dev @ndnci/translify

# Docker
docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/work" ghcr.io/ndnci/translify audit
```

The installers check the archive against the release's `SHA256SUMS`;
`translify upgrade` updates an installation the way it was made. See the
[installation guide](https://ndnci.github.io/translify/guide/installation).
Coming from Translify 1? `translify migrate` converts `translify.config.ts`: see
[Migrating from 1.x](https://ndnci.github.io/translify/guide/migrating).

Add `-s -- --desktop` after `sh` to install the
[desktop application](https://ndnci.github.io/translify/guide/desktop) too: edit
every language side by side, audit and fix the project, translate and review
with AI, and edit the configuration with live checking. `translify ui` opens it.

---

## Quick Start

```bash
translify init                    # creates .translify/config.yml
translify audit                   # every check in one pass, exit code 1 on findings
translify add-missing --dry-run   # what add-missing would write
translify add-missing
translify translate               # translates the missing keys with the configured AI model
translify review                  # scores the existing translations
```

### Use translations in the application

```ts
import { createI18n } from '@ndnci/translify/vanilla';
import en from '../messages/en.json';
import fr from '../messages/fr.json';

const i18n = createI18n({ defaultLocale: 'en', messages: { en, fr } });

i18n.t('home.welcome', { name: 'Ada' });
```

React hooks and a provider are available from `@ndnci/translify/react`;
request-isolated Server Component and SSG helpers are available from
`@ndnci/translify/next`. On a server, `@ndnci/translify/server` reads
`.translify/config.yml` and the catalogs directly.

### Split large files

```bash
translify split-translations --dry-run
translify split-translations --groups "tools=tool|foo,auth=auth"
```

Splits files such as `messages/en.json` into context files such as
`messages/en/tools.json`, while audits and fixes continue to treat all files for
one language as a single catalog.

---

## Configuration

`translify init` writes `.translify/config.yml`. Every setting has a default, so
the file holds only what a project changes:

```yaml
# yaml-language-server: $schema=https://ndnci.github.io/translify/schema/config.json

translations:
  default_language: en
  files: ['messages/**/*.json']
  split:
    groups: [auth, { name: tools, match: [tool] }]
    output_pattern: 'messages/{language}/{group}.json'

routing:
  locales: [en, fr]
  pathnames:
    /about: { en: /about, fr: /a-propos }

extraction:
  ignored_words: [OK, API]

ai:
  provider: openrouter
  model: deepseek/deepseek-v4.1-flash
```

The schema line gives completion and validation in editors with a YAML language
server. API keys are never written in the file: `translate` and `review` read
`OPENAI_API_KEY` or `OPENROUTER_API_KEY` from the environment or from the
project's `.env`. Every field is described in the
[configuration guide](https://ndnci.github.io/translify/guide/configuration).

---

## Commands

| Command                        | Description                                                |
| ------------------------------ | ---------------------------------------------------------- |
| `translify init`               | Create `.translify/config.yml`                             |
| `translify migrate`            | Convert a Translify 1 configuration                        |
| `translify check-config`       | Check the configuration                                    |
| `translify schema`             | Print the JSON Schema of the configuration                 |
| `translify audit`              | Full i18n audit (all checks combined)                      |
| `translify check-missing`      | Detect missing translation keys                            |
| `translify check-unused`       | Detect unused translation keys                             |
| `translify check-duplicates`   | Detect duplicate translation values and duplicate keys     |
| `translify check-consistency`  | Detect keys missing in some locales but present in others  |
| `translify check-hardcoded`    | Detect hardcoded user-facing text                          |
| `translify add-missing`        | Add missing keys to translation files across languages     |
| `translify add-languages`      | Create files for one or more new languages                 |
| `translify split-translations` | Split large translation files by context                   |
| `translify audit-fix`          | Fix deterministic audit issues                             |
| `translify hardcoded-fix`      | Replace hardcoded text with i18n calls                     |
| `translify optimize`           | Sort keys and count empty values                           |
| `translify translate`          | Translate missing keys via AI                              |
| `translify review`             | Score existing translations via AI and fix the weak ones   |
| `translify studio`             | Open the local browser translation studio                  |
| `translify ui`                 | Open the project in the desktop application                |
| `translify upgrade`            | Install the latest release the way Translify was installed |

Global options: `--cwd <DIR>`, `-c, --config <FILE>`, `-v, --verbose`,
`-V, --version`, `-h, --help`. Exit codes: `0` success, `1` a check found issues
(or the AI provider failed), `2` the command could not run. See the
[command reference](https://ndnci.github.io/translify/commands/).

---

## Framework Support

| Framework / environment | Status       |
| ----------------------- | ------------ |
| Vanilla JavaScript      | ✅ Supported |
| React / Next.js         | ✅ Supported |
| Vue / Nuxt              | ✅ Supported |
| Svelte / SvelteKit      | ✅ Supported |
| Angular                 | ✅ Supported |
| Solid / SolidStart      | ✅ Supported |
| Vite                    | ✅ Supported |
| Astro                   | ✅ Supported |
| Node / serverless / SSR | ✅ Supported |
| Localized URL routing   | ✅ Supported |
| Symfony                 | 🔜 Planned   |
| Laravel / PHP           | 🔜 Planned   |

---

## AI Translation

Translify uses OpenAI, OpenRouter or any OpenAI-compatible API to translate
missing keys and review existing translations:

```bash
translify translate --locale fr
translify review --lang fr
```

Set `ai.provider` and `ai.model` in the configuration and the provider's API key
(`OPENAI_API_KEY` or `OPENROUTER_API_KEY`) in the environment or `.env`. We
recommend `deepseek/deepseek-v4.1-flash` through OpenRouter for the lowest-cost
default, or `gpt-5.6-luna` when calling OpenAI directly. Model prices change, so
benchmark both against a representative translation catalog before
standardizing.

For another service, such as Vercel AI Gateway, LiteLLM, Ollama or DeepSeek, set
`ai.base_url`: see
[OpenAI-compatible providers](https://ndnci.github.io/translify/providers/openai-compatible).
With a plan whose quota renews, `ai.wait_on_rate_limit` waits for it and goes
on.

See the
[model and real-cost guide](https://ndnci.github.io/translify/guide/models) for
current links and measured Translify runs.

---

## Packages

| Where                                                          | What                                                                 |
| -------------------------------------------------------------- | -------------------------------------------------------------------- |
| [GitHub releases](https://github.com/ndnci/translify/releases) | The `translify` binary for Linux, macOS and Windows, with installers |
| `ghcr.io/ndnci/translify`                                      | Docker image of the binary                                           |
| `@ndnci/translify` (npm)                                       | The runtime library and a launcher for the binary                    |
| `@ndnci/translify-<platform>` (npm)                            | The binary for one platform, installed by the launcher               |

`@ndnci/translify` exposes `@ndnci/translify/locales` for country and language
metadata, plus `/vanilla`, `/react`, `/next`, `/vue`, `/svelte`, `/angular`,
`/solid`, and `/server` runtime entry points. Framework dependencies are
optional peers: only the adapter an application imports is required.

---

## Roadmap

- [x] Key extraction from TS/JS/TSX/JSX
- [x] Native binary, no Node.js required
- [x] AI review of existing translations
- [x] Translation file sync
- [x] Unused / missing / duplicate detection
- [x] AI translation via OpenAI, OpenRouter and compatible APIs
- [x] Full audit command
- [x] Vanilla JavaScript, React, Next.js, Vue, Svelte, Angular, and Solid
      runtimes
- [ ] Vue SFC static extraction
- [ ] Angular template static extraction
- [ ] PHP/Laravel support
- [ ] Translation memory / TM integration
- [x] Local translation studio
- [x] Desktop application
- [ ] VS Code extension

---

## Contributing

Contributions are welcome! See [CONTRIBUTING.md](./CONTRIBUTING.md) for
guidelines.

You can also support the work on
[GitHub Sponsors](https://github.com/sponsors/ndnci): give once or every month
to NDNCI, the organization that makes Translify.

---

## License

MIT License with Trademark Policy — see [LICENSE](./LICENSE) and
[TRADEMARK_POLICY.md](./TRADEMARK_POLICY.md).

The name **Translify** and the `@ndnci/translify` npm scope are trademarks of
their respective owners and may not be used for redistributed or renamed
versions.
