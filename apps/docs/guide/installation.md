# Installation

The `translify` command is a single native binary: it needs neither Node.js nor
any other runtime. Install it the way that suits you; every method installs the
same program.

| Method                          | Systems                                | Updates               |
| ------------------------------- | -------------------------------------- | --------------------- |
| [install.sh](#linux-and-macos)  | Linux (x64, arm64), macOS (x64, arm64) | `translify upgrade`   |
| [install.ps1](#windows)         | Windows (x64)                          | `translify upgrade`   |
| [npm](#with-npm)                | The five above, through Node.js 22+    | `npm install`         |
| [Docker](#with-docker)          | Any system with Docker (amd64, arm64)  | `docker pull`         |
| [From source](#from-the-source) | Any system with Rust 1.98+             | `cargo install` again |

## Linux and macOS

```sh
curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh
```

The script installs for the current user only, without `sudo`:

1. it downloads the archive of the latest release for your system and the
   release's `SHA256SUMS`;
2. it checks the archive against its checksum and stops if they differ;
3. it copies the files under `~/.local` (the binary goes to
   `~/.local/bin/translify`) and lists every file it wrote in
   `~/.local/lib/translify/install-manifest.txt`.

It changes no shell profile: if `~/.local/bin` is not on your `PATH`, it says
so. Read it before running it if you like; it is short.

| Option             | Default            | Description                                         |
| ------------------ | ------------------ | --------------------------------------------------- |
| `--version X.Y.Z`  | the latest release | The release to install                              |
| `--prefix DIR`     | `~/.local`         | Where to install; the binary goes to `DIR/bin`      |
| `--desktop`        |                    | Also install the desktop application                |
| `--archive FILE`   |                    | Install a downloaded archive instead of downloading |
| `--checksums FILE` |                    | The `SHA256SUMS` to check that archive against      |

Pass options after `sh -s --`:

```sh
curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh -s -- --version 2.0.0
```

The environment variables `TRANSLIFY_VERSION`, `TRANSLIFY_PREFIX` and
`TRANSLIFY_DESKTOP=1` do the same as `--version`, `--prefix` and `--desktop`.
`--archive` can be given twice, for the command's archive and the desktop
application's.

**Updating.** `translify upgrade` runs the installer again for the same prefix.
The manifest lets it remove the files of the old version that the new one no
longer ships, so an update never leaves stale files behind.

**Uninstalling.** The installer puts an uninstaller next to its manifest:

```sh
sh ~/.local/lib/translify/uninstall.sh   # add --prefix DIR for another prefix
```

It removes every file in the manifest, then the directories the installer
created if they are empty. Your projects are not touched.

## Windows

In PowerShell:

```powershell
irm https://github.com/ndnci/translify/releases/latest/download/install.ps1 | iex
```

The script checks the archive against `SHA256SUMS`, copies `translify.exe` to
`%LOCALAPPDATA%\Programs\translify\bin` and adds that folder to your user `PATH`
(open a new terminal afterwards). No administrator rights are needed.
`$env:TRANSLIFY_VERSION` chooses a release and `$env:TRANSLIFY_PREFIX` another
folder. To uninstall, delete the folder and remove it from your `PATH`.

## Desktop application

The [desktop application](./desktop) is installed on request: add `--desktop` to
the script (`... install.sh | sh -s -- --desktop`), or set
`$env:TRANSLIFY_DESKTOP=1` before running `install.ps1` on Windows.
`translify ui` then opens it, and `translify upgrade` updates it with the
command. It is not part of the npm packages or the Docker image.

## With npm

```sh
npm install --global @ndnci/translify
# or in a project, next to the runtime library
npm install --save-dev @ndnci/translify
```

`@ndnci/translify` is both the [application runtime](./runtime) and a small
launcher for the binary. On its first run, the launcher downloads the binary for
your system from the GitHub release of the same version, checks it against the
release's `SHA256SUMS` and keeps it in the package (or in your user cache when
the package is read-only), so later runs start at once and npm removes it with
the package. The first run therefore needs access to `github.com`:

- `TRANSLIFY_DOWNLOAD_URL` downloads from a mirror of
  `https://github.com/ndnci/translify/releases/download` instead;
- `TRANSLIFY_BINARY=/path/to/translify` runs a binary you installed yourself,
  without downloading anything;
- behind a proxy, set `NODE_USE_ENV_PROXY=1` so that Node.js uses `HTTPS_PROXY`.

Without installing anything:

```sh
npx @ndnci/translify@latest audit
pnpm dlx @ndnci/translify@latest init
```

## With Docker

`ghcr.io/ndnci/translify` is an image of the static binary alone, for
`linux/amd64` and `linux/arm64`. Mount the project on `/work`:

```sh
docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/work" ghcr.io/ndnci/translify audit
```

Tags: `latest` (the latest release), `X.Y.Z`, `X.Y` and `X` for releases, and
`edge` for the `main` branch. For `translate` and `review`, pass the API key
with `-e OPENAI_API_KEY` (or keep it in the project's `.env`). The studio
listens on `127.0.0.1` inside the container, so it is not reachable from the
host: run it with a native installation.

## From the source

With [Rust](https://rustup.rs) 1.98 or later:

```sh
cargo install --locked --git https://github.com/ndnci/translify translify-cli
```

## Check the installation

```sh
translify --version
```

## Verifying a download

Every release lists `SHA256SUMS` and carries build provenance attestations. The
installers check the checksum for you; to check an archive yourself:

```sh
sha256sum --check --ignore-missing SHA256SUMS
gh attestation verify translify-2.0.0-x86_64-unknown-linux-musl.tar.gz --repo ndnci/translify
```

## Coming from Translify 1

Translify 1 was a Node.js package with a `translify.config.ts`. See
[Migrating from 1.x](./migrating) for what changed and how `translify migrate`
converts a project.

## Next steps

Continue with the [Quick Start](./getting-started).
