# Contributing Guide

Thanks for helping improve Translify.

## Prerequisites

- Rust 1.98 or later ([rustup](https://rustup.rs)); 1.100 for the desktop
  application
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

The desktop application is built with [GPUI](https://www.gpui.rs) and needs a
newer Rust than the rest (its own `rust-version`). On Linux, building it needs
the development packages of `libxcb`, `libxkbcommon` (with its X11 part),
`libwayland`, `fontconfig` and `freetype`; `cargo run -p translify-desktop`
starts it.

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
