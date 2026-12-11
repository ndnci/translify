# `translify ui`

Opens the project in the [desktop application](/guide/desktop).

```sh
translify ui
translify --cwd ../my-app ui
```

It starts `translify-desktop` on the project of the current directory (or of
`--cwd`), or on its list of projects outside a project, and returns at once. A
Translify 1 project is opened too: the application migrates it.

`translify ui` looks for `translify-desktop` next to `translify`, then on the
`PATH`. When the desktop application is not installed, it says how to install
it:

```sh
curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh -s -- --desktop
```

On Windows, in PowerShell:

```powershell
$env:TRANSLIFY_DESKTOP=1; irm https://github.com/ndnci/translify/releases/latest/download/install.ps1 | iex
```

## Options

The [global options](./#global-options).

## Exit codes

- `0`: the application was started;
- `2`: it is not installed, or could not be started.
