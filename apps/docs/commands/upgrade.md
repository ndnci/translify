# `translify upgrade`

Installs the latest release, or a given version, the way Translify was
installed.

```sh
translify upgrade          # the latest release
translify upgrade 2.0.1    # a given version
```

## How it works

`upgrade` looks at where its own binary is:

- **Installed by `install.sh`** (it finds the installer's manifest under the
  prefix, such as `~/.local/lib/translify/install-manifest.txt`): it downloads
  the release's `install.sh` and runs it for the same prefix. The installer
  checks the archive against the release's `SHA256SUMS`, replaces the files, and
  removes those the new version no longer ships. The
  [desktop application](/guide/desktop) is updated too when it is installed.
- **Installed by `install.ps1`** (Windows): it runs the release's `install.ps1`
  for the same folder, which updates the desktop application too when it is
  there.
- **Installed with npm**: npm owns the files, so `upgrade` prints the command to
  run, `npm install --global @ndnci/translify@latest` for a global installation
  or `npm install --save-dev @ndnci/translify@latest` in a project.
- **Anything else** (`cargo install`, a binary copied by hand): it changes
  nothing and says how to install a release.

In a Docker image, pull a newer tag instead.

## Options

| Argument    | Description                                                     |
| ----------- | --------------------------------------------------------------- |
| `[VERSION]` | The version to install, such as `2.0.1`; defaults to the latest |

And the [global options](./#global-options).

## Exit codes

- `0`: upgraded, or the npm command was printed;
- `2`: the installer could not be downloaded or failed.
