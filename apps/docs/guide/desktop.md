# Desktop application

Translify's desktop application does what the command line does, in one window:
edit every language of a project side by side, see its health and fix it,
translate and review it with AI, and edit its configuration with live checking.
It works on the same files as the command line, so you can switch between the
two at any time.

## Installing

The desktop application is a separate download, for Linux (x64, arm64), macOS
and Windows:

```sh
curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh -s -- --desktop
```

On Windows, in PowerShell:

```powershell
$env:TRANSLIFY_DESKTOP=1; irm https://github.com/ndnci/translify/releases/latest/download/install.ps1 | iex
```

It installs `translify-desktop` next to `translify`, and on Linux an entry in
the applications menu. [`translify upgrade`](/commands/upgrade) keeps it up to
date with the command line.

Start it from the menu, or from a terminal:

```sh
translify ui              # the project of the current directory, or the list of projects
translify-desktop DIR     # the project in DIR
```

On Linux it needs a graphical session (Wayland or X11) and the usual system
libraries: `libxkbcommon`, `libwayland-client`, `libxcb`, `fontconfig`,
`freetype` and a Vulkan driver, present on desktop distributions.

## Projects

The first screen lists the projects opened recently and opens a project folder
with **Open a project**. **New project** sets Translify up in an application, as
[`translify init`](/commands/init) does, with the default language, the folder
of the catalogs and the other languages, whose catalogs it creates as
[`add-languages`](/commands/add-languages) does.

A Translify 1 project is [migrated](/guide/migrating) when it opens; the
application says what changed.

## Translations

**Translations** shows every key of the project with its value in each language,
the default language first. The sidebar narrows the list to a file group (as the
[studio](/commands/studio) groups the files of every language) or to a
namespace, the first segment of the keys.

![Every key of a project with its value in each language](/desktop/translations.png)

- Search keys and values, and keep only the keys a shown language lacks, empty
  values, translations identical to the source text, or translations the last
  [review](/commands/review) scored below 80. The language chips hide columns.
- Click a value, or press Enter on it, to edit it: Enter keeps it and goes down,
  Escape cancels. Line breaks are typed as `\n`. Unsaved values are marked;
  **Save** (Ctrl+S) writes them without reformatting the rest of each file, and
  a language that has no file for the key gets one.
- **Add a key** adds a key to every language, with the default language's text.
  Select a key to copy it (Ctrl+Shift+C), rename it or delete it in every
  language.
- The arrow keys move between cells.

The list is virtualized: catalogs of thousands of keys scroll smoothly.

## Health

**Health** runs the [audit](/commands/audit) and shows what it finds as counts:
missing keys, gaps between languages, unused keys, duplicate values, keys
declared twice and hardcoded text. Click a count to list its items: a key opens
in Translations, and a hardcoded text shows its line in the source file.

![The audit of a project, with a hardcoded text shown in its source](/desktop/health.png)

The fixes, [add-missing](/commands/add-missing),
[audit-fix](/commands/audit-fix) and [optimize](/commands/optimize), show the
lines they would change in each file first: nothing is written before you
**Apply**.

## AI

**AI** shows the provider and model of the configuration, and whether its API
key is set. When it is not, it names the environment variable to set, in the
shell that starts Translify or in the project's `.env`; **Check again** reads it
once more.

![The AI tab, without an API key](/desktop/ai.png)

- **Translate missing keys** translates the keys each chosen language lacks or
  leaves empty, as [`translate`](/commands/translate) does, with the progress of
  each file. Each file is written as soon as it is done. A run that stops
  half-way keeps its finished batches in the same
  [checkpoint](/commands/translate#resuming): translate the same languages again
  to go on after them.
- **Review translations** has the model score the translations of the chosen
  languages, as [`review`](/commands/review) does, and lists those below the
  minimum score with the model's issues and a suggestion. Accept, reject or edit
  each one, or accept them all, then **Apply** writes the accepted ones.
  Verdicts are kept in `.translify/review.json`.

Requests run in the background: the window stays responsive. A request that
fails and is [made again](/guide/configuration#time-limits) is shown with its
reason, and so is one that
[waits for a quota](/guide/configuration#rate-limits-and-quotas), with the time
left. **Cancel** stops a run at once, even during such a wait or while a request
is waiting for its answer, which the provider may still bill. What was written
stays.

## Settings

**Settings** edits `.translify/config.yml` with YAML highlighting. It is checked
as you type: lines with a problem are marked, the problems are listed next to
the editor, and a click on one moves to its line. Saving a configuration with
problems is allowed; until they are fixed, the project keeps its last valid
configuration.

## Changes made elsewhere

The application watches the configuration, the catalogs and the review cache:
when another program changes them, such as the command line or a text editor, it
reads them again. Values typed and not saved stay; closing the window saves
them.

## Shortcuts

| Shortcut (⌘ on macOS) | Action                                              |
| --------------------- | --------------------------------------------------- |
| Ctrl+O                | Open a project                                      |
| Ctrl+N                | New project                                         |
| Ctrl+1 to Ctrl+4      | Translations, Health, AI, Settings                  |
| Ctrl+F                | Search the translations                             |
| Ctrl+S                | Save the values and the configuration               |
| Arrows, Enter, Escape | Move between cells, edit a value, cancel            |
| Ctrl+Shift+C          | Copy the selected key                               |
| Ctrl+Z, Ctrl+Shift+Z  | Undo, redo (Settings)                               |
| Ctrl+/                | Comment or uncomment (Settings)                     |
| Tab, Shift+Tab        | Next, previous control; indent, outdent in Settings |
| Ctrl+Q                | Quit                                                |
