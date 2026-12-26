# Changelog

All notable changes to this project will be documented in this file.

Each release has a section, named after its version, which becomes the notes of
its GitHub release.

## 2.2.0

### Features

- Any service with an OpenAI-compatible API can be used, such as a gateway, a
  local model or another provider: `ai.base_url` sets its root, with any model
  name. See
  [OpenAI-compatible providers](https://ndnci.github.io/translify/providers/openai-compatible).
  No key is sent there unless `ai.api_key_env` names one.
- `ai.check_models: false` skips the check of `/models` before a run, and
  `ai.extra_body` adds fields to the requests, such as `reasoning_effort: none`.
- `ai.wait_on_rate_limit` makes `translate`, `review` and the desktop application
  wait until a rate limit or a quota resets, even hours later, and go on by
  themselves. They show why, the time left, the time of the next attempt and the
  translations done and left. `ai.max_rate_limit_wait` limits the wait, 6 hours
  by default.
- The desktop application saves each translated batch in the checkpoint of
  `translate`: a run that was cancelled or failed goes on after its last batch.
- The documentation recommends `deepseek/deepseek-v4.1-flash` for a low cost, in
  place of `deepseek/deepseek-v4-flash`. The browser translator starts with it.

### Bug Fixes

- A request is never made again before the time given by `Retry-After`, which may
  now be a date too. It was shortened to a minute, which wasted the retries. When
  the wait is longer and `ai.wait_on_rate_limit` is off, the run stops at once and
  says when the limit resets.
- An account without credit that answers HTTP 429 (`insufficient_quota`) is no
  longer tried again.

## 2.1.0

### Features

- `translify translate` and the desktop application support several independent
  catalogs in one project, such as one per application:
  `messages/web/en.json` and `messages/mobile/en.json`, or
  `apps/web/messages/en/common.json` and `apps/api/messages/en/common.json`.
  Each file is translated from the source beside it.
- `ai.request_timeout` sets how many seconds the provider has to finish answering
  a request, 180 by default.
- Requests made again are announced on standard error with the reason, the number
  of the retry and the wait, by `translate` (even with `--no-details`), `review`
  and `studio`, and in the desktop application.
- Outside a terminal, `translate` writes the number of keys done every 30 seconds
  or so, even with `--no-details`.

### Bug Fixes

- With several catalogs, every translated file received the keys of the last one
  and its own keys were never translated, without any error. Files filled by
  mistake keep the extra keys: `translate` never removes keys.
- `translate` stops before sending anything, naming the files, when a file has no
  source beside it and the project has several catalogs, instead of picking one.
- `review` warns when a key has different texts in several files of a language:
  it reads the files of a language as one catalog and only sees the last text.
- `translate`, `review` and the studio no longer seem to freeze when the provider
  stops answering. A request could wait for 10 minutes, be made again four times
  without a word, and take 50 minutes to fail. Connecting is now limited to 10
  seconds, an attempt to `ai.request_timeout`, the check before a run to 20
  seconds, and a request with its retries to three times `ai.request_timeout` (at
  least 5 minutes). The error says what was awaited and what to do.
- **Cancel** in the desktop application stops at once, even while a request is
  waiting for an answer or about to be made again.
- An error message never repeats the API key, whatever its format.

## 2.0.0

The `translify` command is rewritten in Rust: one static binary, no Node.js
needed. The npm package becomes the application runtime plus a launcher for the
binary. See [Migrating from 1.x](https://ndnci.github.io/translify/guide/migrating).

### Breaking Changes

- The configuration moves from `translify.config.ts` to
  `.translify/config.yml`, with a published JSON Schema. `translify migrate`
  converts a 1.x configuration (`--all` for every project of a repository), and
  any command run in a terminal in a 1.x project offers to migrate it first.
- `ai_translation` becomes `ai`, and `ai_translation.enabled` is gone: the `ai`
  section is used by `translate` and `review` whenever they run. API keys are no
  longer written in the configuration: they come from `OPENAI_API_KEY` or
  `OPENROUTER_API_KEY` (or the variable named by `ai.api_key_env`), in the
  environment or the project's `.env`.
- `runtime.messages` is no longer part of the configuration: pass the catalogs
  to `createI18n` in the code, or read them on the server with
  `@ndnci/translify/server`.
- Unknown configuration fields are errors, reported with their line and column.
- `@ndnci/translify/config` and `defineConfig` are removed, and
  `@ndnci/translify` has no root export: import a runtime entry point
  (`/vanilla`, `/react`, `/next`, `/server`, …).
- The `config-upgrade` and `version` commands are removed (`translify
  --version` prints the version), as are the deprecated aliases `missing`,
  `unused`, `duplicate` and `sync`.
- `translate --dry-run` no longer calls the model: it shows what would be
  translated.
- Exit codes are `0` (success), `1` (a check found issues, or the AI provider
  failed) and `2` (the command could not run).
- The internal packages `@ndnci/translify-core`, `-config`, `-ai` and `-shared`
  are no longer developed.

### Features

- Install without Node.js: `install.sh` (Linux, macOS) and `install.ps1`
  (Windows) download the release archive for the system, check it against
  `SHA256SUMS` and install it for the current user, with an uninstaller. Static
  binaries for Linux x64 and arm64, macOS x64 and arm64, Windows x64.
- A Docker image, `ghcr.io/ndnci/translify`, holding the static binary alone.
- `npm install @ndnci/translify` still installs one package: its launcher
  downloads the binary for the system from the GitHub release on the first run,
  checks it against `SHA256SUMS` and keeps it in the package.
- `translify upgrade [VERSION]` updates an installation the way it was made:
  the installer for a release, the npm command for an npm installation.
- `translify review` has the AI model score existing translations and suggest
  better ones, after local checks (placeholders, tags, untranslated text,
  length); suggestions are accepted, edited or skipped one by one, or all at
  once with `--yes`. Verdicts are cached in `.translify/review.json`.
- `translify schema` prints the JSON Schema of the configuration; files written
  by `init` and `migrate` point editors to it.
- `translify migrate` converts 1.x configurations, `--all` across a repository.
- Keys are extracted with a full JavaScript and TypeScript parser (oxc), JSX and
  TSX included.
- The `detection` settings filter what `check-hardcoded` and `hardcoded-fix`
  consider.
- `add-missing`, `audit-fix` and `hardcoded-fix` add new keys to the file of
  their group in a project with one directory per language, and report a key
  that would overwrite an object instead of replacing it.
- Every check accepts `--output FILE` for a JSON or text report.
- `@ndnci/translify/server` reads `.translify/config.yml` itself, and exports
  `readConfig` for applications that need the configuration.
- Add the desktop application, `translify-desktop`, built with GPUI: recent
  projects and a new project form (`init` and `add-languages` in one step); a
  grid of every key and language, grouped by file and namespace, with search,
  filters (missing, empty, identical to the source, low review score), inline
  editing that keeps each file's formatting, and adding, renaming, deleting and
  copying keys; the audit as counts to explore, with `add-missing`,
  `audit-fix` and `optimize` previewed before they write; translating the
  missing keys and reviewing translations with AI, with progress, cancelling
  and suggestions to accept, edit or reject; and an editor of
  `.translify/config.yml` checked as you type. It follows changes made to the
  files by other programs. `translify ui` opens it; `install.sh --desktop` and
  `install.ps1` (`TRANSLIFY_DESKTOP=1`) install it from the release archives for
  Linux, macOS and Windows, and keep it on update.

## 1.1.0

### Minor Changes

- Add framework-independent localized URL routing with configurable locale
  prefixes, translated pathnames, language negotiation, preference cookies,
  locale switching, and SEO alternate links.
- Add a Node/serverless entry that automatically loads the centralized config
  and JSON catalogues for request-isolated server translation.
- Add reactive Vue/Nuxt, Svelte/SvelteKit, Angular, and Solid/SolidStart
  adapters with optional framework peer dependencies.
- Centralize application runtime defaults and optional bundled messages in
  `translify.config`, with per-key overrides and an explicit opt-out.

### Patch Changes

- Replace browser translator language-code inputs with complete, readable
  native-name selectors and remove their VitePress layout offset.

## 1.0.0

### Major Changes

- Add the local translation Studio with catalogue navigation, filtering,
  manual editing, AI suggestions, regeneration, token usage, and cost details.
- Export comprehensive country and language metadata, including regional and
  minority languages, from `@ndnci/translify/locales`.
- Add a serverless browser translator suitable for GitHub Pages, with direct
  OpenRouter requests and optional IndexedDB key persistence.
- Add framework-agnostic, React, and Next.js application runtimes with ICU
  messages, locale fallback, SSR-safe formatting, and request-isolated server
  helpers.

### Patch Changes

- Recommend DeepSeek V4 Flash for OpenRouter translation and GPT-5.6 Luna for
  direct OpenAI translation.
- Document real translation costs with privacy-redacted terminal captures.

## 0.6.1

### Patch Changes

- Show detailed OpenAI/OpenRouter provider failures in `translify translate`.
- Explain incomplete provider JSON responses with concrete fixes.
- Show detailed `translate` progress by default, with `--no-details` for the
  compact spinner-only output.
- Add `translify translate --file <path>` for translating specific files.
- Save translate checkpoints so failed/interrupted runs can resume.
- Load project `.env` files before evaluating `translify.config.*`.

## 0.6.0

### Minor Changes

- Add OpenRouter as an AI translation provider via the official
  `@openrouter/sdk`, including configurable model slugs and OpenRouter API key
  support.
- Add `translify config-upgrade` to apply newly supported config keys to an
  existing config without overwriting existing values.
- Add AI translation options for verification (`verify`, `verify_model`) and
  values-only prompts (`values_only`).
- Report provider usage from `translify translate`, including tokens and
  OpenRouter USD cost when available.
- Improve `translate` for split/multi-file translation projects by matching
  target files to their corresponding default-language source files.

## 0.5.2

### Patch Changes

- Fix the README logo not rendering on npmjs.com: npm rewrites relative image
  paths against the package's `repository.directory` (`packages/cli`), so
  `assets/logo.png` resolved to a nonexistent path there even though it worked
  on GitHub and in editor previews. The logo now uses an absolute
  `raw.githubusercontent.com` URL that resolves the same way everywhere.

## 0.5.1

### Patch Changes

- Add the Translify logo to the README and documentation site, and fix broken
  logo/favicon references that previously pointed to a nonexistent `logo.svg`.

## 0.5.0

### Minor Changes

- Add strict config validation, split-file translation support, hardcoded text
  checks and fixes, deterministic audit fixes, language creation, and improved
  audit reporting for `@ndnci/translify`.

## 0.1.0

### Minor Changes

- Initial release of Translify — intelligent i18n CLI.

  Packages released:
  - `@ndnci/translify` (CLI)
  - `@ndnci/translify-core`
  - `@ndnci/translify-config`
  - `@ndnci/translify-ai`
  - `@ndnci/translify-shared`

  Features:
  - `translify init` — initialize config
  - `translify add-missing` — add missing translation keys
  - `translify translate` — AI-powered translation via OpenAI
  - `translify check-unused` — detect unused keys
  - `translify check-missing` — detect missing keys
  - `translify check-duplicates` — detect duplicate values
  - `translify optimize` — sort and format translation files
  - `translify audit` — full i18n health audit
