# Architecture

The repository holds two products: the `translify` command, written in Rust, and
the npm package `@ndnci/translify`, the application runtime written in
TypeScript, which also installs the command.

## Rust crates

| Crate               | Responsibility                                                                                     |
| ------------------- | -------------------------------------------------------------------------------------------------- |
| `translify-config`  | Reading `.translify/config.yml` and `.env`, the JSON Schema, converting Translify 1 configurations |
| `translify-core`    | Finding files, extracting keys and hardcoded text (with oxc), catalogs, checks and fixes           |
| `translify-ai`      | OpenAI and OpenRouter requests: translating catalogs, reviewing translations                       |
| `translify-cli`     | The `translify` command: options, output, reports, the studio and `upgrade`                        |
| `translify-desktop` | The desktop application (GPUI), on top of the other crates                                         |

Most commands follow the same steps:

1. find the project (`.translify/config.yml` here or above) and read its
   configuration;
2. find the source files and the catalogs with the configured globs;
3. extract the keys used in the code and read the catalogs;
4. run the command's check or fix;
5. print the result, write a report or write the catalogs.

A fix never rewrites more than it changes: catalogs keep their indentation, line
endings and key order, and a source file is edited only where the hardcoded text
was.

## npm packages

| Package                    | Responsibility                                                                                   |
| -------------------------- | ------------------------------------------------------------------------------------------------ |
| `@ndnci/translify`         | The runtime library (`/vanilla`, `/react`, `/next`, `/server`, ...) and the `translify` launcher |
| `@ndnci/translify-runtime` | Internal: the runtime's source, bundled into `@ndnci/translify`                                  |

The launcher (`packages/cli/bin/translify.js`) downloads the binary of its
version from the GitHub release on the first run, checks it against
`SHA256SUMS`, keeps it in the package's `vendor/` folder (or the user cache) and
runs it. `packages/cli/test/launcher.mjs` tests it against a local server.

## Applications

- `apps/docs`: this site (VitePress), with the browser translator.
- `apps/demo-nextjs`: a Next.js application using the runtime.

## Releases

A `vX.Y.Z` tag starts `.github/workflows/release.yml`: it builds the binary and
the desktop application for every platform, publishes a GitHub release with the
archives, their checksums and the installers, then the npm packages.
`container.yml` publishes the Docker image.
