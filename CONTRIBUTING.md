# Contributing to Translify

Thank you for your interest in contributing! This guide explains how to set up
the project, run tests, and submit a pull request.

---

## Prerequisites

- Rust **1.98+** ([rustup](https://rustup.rs)), for the `translify` command
- Node.js **22+** and pnpm **10+**, for the runtime library, the documentation
  and the repository's checks
- Git

---

## Setup

```bash
# 1. Fork the repository on GitHub, then clone your fork
git clone https://github.com/<your-username>/translify.git
cd translify

# 2. Install dependencies (also installs the commit-msg hook)
pnpm install

# 3. Build and test
cargo build
cargo test --workspace
pnpm build
pnpm test
```

---

## Project Structure

```
translify/
├── crates/
│   ├── translify-config/ # .translify/config.yml, .env, the JSON Schema, migration from 1.x
│   ├── translify-core/   # Scanning, key extraction (oxc), catalogs, checks and fixes
│   ├── translify-ai/     # OpenAI and OpenRouter: translate and review
│   ├── translify-cli/    # The translify command and the studio
│   └── translify-desktop/ # The desktop application (GPUI)
├── packages/
│   ├── runtime/          # The application runtime's source (internal)
│   └── cli/              # @ndnci/translify: the runtime library and the binary's launcher
├── apps/
│   ├── docs/             # VitePress documentation and the browser translator
│   └── demo-nextjs/      # Demo Next.js application
├── scripts/              # install.sh, install.ps1, uninstall.sh
└── packaging/            # Release archives, the npm package, the Linux menu entry
```

---

## Development Workflow

Run the command from the repository on a project:

```bash
cargo run -p translify-cli -- --cwd ../my-app audit
```

Test one crate or one package:

```bash
cargo test -p translify-core
pnpm --filter @ndnci/translify test
```

The JSON Schema published with the documentation
(`apps/docs/public/schema/config.json`) is checked by a test; after a change to
the configuration model, regenerate it with
`UPDATE_SCHEMA=1 cargo test -p translify-config`.

---

## Code Standards

- **Rust** — `cargo fmt`, and
  `cargo clippy --workspace --all-targets -- -D warnings` without warnings. The
  minimum supported Rust version is 1.98; the desktop application
  (`crates/translify-desktop`, built with GPUI) needs 1.100. On Linux, building
  it needs the development packages of `libxcb`, `libxkbcommon` (with its X11
  part), `libwayland`, `fontconfig` and `freetype`.
- **TypeScript strict mode** — all code must type-check with zero errors.
- **ESLint** — run `pnpm lint` to check. Fix all warnings.
- **Prettier** — run `pnpm format` before committing.
- **Tests** — write tests for all new functionality (`cargo test`, Vitest).
- **Conventional Commits** — commit messages must follow the format:
  ```
  feat(core): extract keys from Vue templates
  fix(cli): correct missing key display format
  docs(config): add ai examples
  ```
  Checked by the `commit-msg` hook and, on the pull request title, by the **PR
  title** check.
- **English only** — code, comments, documentation and commit messages are
  written in English, checked by CSpell (`pnpm spellcheck`, the **Spelling**
  job). Add unknown technical terms to `.cspell/project-words.txt`; sample
  translations get a `cspell:ignore` comment in their file.

---

## Submitting a Pull Request

1. Create a branch: `git checkout -b feat/my-feature`
2. Make your changes, add tests
3. Run the checks: `cargo fmt --all --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, `pnpm lint && pnpm typecheck && pnpm test`,
   `pnpm format:check` and `pnpm spellcheck`
4. Commit using Conventional Commits
5. Push and open a PR against `main`

`main` is protected: every change goes through a pull request, which must pass
the **CI ok** check and is squash-merged by the maintainer. The PR title becomes
the commit message, so write it as a Conventional Commit too.

A pull request that changes only Markdown, `.github/FUNDING.yml` or the spelling
dictionaries (`cspell.json`, `.cspell/`) skips the Node and Rust jobs: its
spelling and formatting are checked and the documentation site is built when its
pages change. Once merged, it starts no CI run on `main` and publishes no `edge`
image; the documentation site is still published when its pages change.

Describe user-facing changes in `CHANGELOG.md`, under the version being
prepared.

---

## Releasing

The version lives in `Cargo.toml` (`workspace.package`) and
`packages/cli/package.json`, always the same. A release is a tag:

```bash
git tag v2.0.0 && git push origin v2.0.0
```

The tag starts [`.github/workflows/release.yml`](.github/workflows/release.yml):

1. it checks that the tag matches both versions and that `CHANGELOG.md` has a
   `## X.Y.Z` section, which becomes the release notes;
2. builds the binary for Linux (x64, arm64, static musl), macOS (x64, arm64) and
   Windows (x64);
3. publishes a GitHub release with the archives, `SHA256SUMS`, the installers
   and build provenance attestations;
4. publishes `@ndnci/translify` to npm, with provenance. The package holds no
   binary: its launcher downloads the one of its version from the GitHub release
   on the first run. A version with a pre-release suffix (`2.1.0-rc.1`) is a
   GitHub pre-release and goes to the `next` npm tag.

[`.github/workflows/container.yml`](.github/workflows/container.yml) publishes
the Docker image `ghcr.io/ndnci/translify` for the tag, and `edge` for `main`.

npm publishing uses **trusted publishing (OIDC)**, configured for
`@ndnci/translify` on npmjs.com (GitHub Actions, repository `ndnci/translify`,
workflow `release.yml`): no token is stored.

---

## Code of Conduct

Be respectful, constructive, and inclusive. We follow the
[Contributor Covenant](https://www.contributor-covenant.org/).
