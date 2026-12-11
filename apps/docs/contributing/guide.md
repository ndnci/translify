# Contributing Guide

Thanks for helping improve Translify.

## Prerequisites

- Rust 1.98 or later ([rustup](https://rustup.rs))
- Node.js 22+ and pnpm 10+, for the runtime library, the documentation and the
  repository's checks
- Git

## Setup

```bash
git clone https://github.com/<your-username>/translify.git
cd translify
pnpm install
cargo build
```

Run the command from the repository on a project:

```bash
cargo run -p translify-cli -- --cwd ../my-app audit
```

## Checks

Before opening a pull request, run the checks that match the change:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm build
pnpm typecheck
pnpm lint
pnpm test
pnpm format:check
pnpm spellcheck
```

## Pull Requests

1. Create a branch, for example `feat/my-feature`
2. Make the change and add focused tests
3. Update the documentation and `CHANGELOG.md` when behavior or configuration
   changes
4. Use a Conventional Commit message and pull request title
5. Open a pull request against `main`

The full contributing guide lives in the repository at
[`CONTRIBUTING.md`](https://github.com/ndnci/translify/blob/main/CONTRIBUTING.md).
