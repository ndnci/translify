# `translify check-hardcoded`

Detect user-facing text that is hardcoded in source files.

## Usage

```bash
translify check-hardcoded
translify check-hardcoded --output report.json
```

## What it checks

Translify scans JSX text, common UI attributes such as `placeholder`, `title`,
`alt`, `label`, and `aria-label`, plus sentence-like string literals. Technical
strings such as imports, class names, routes, and existing translation keys are
ignored where possible.

Use `extraction.ignored_words`, `extraction.ignored_patterns`, and
`extraction.custom_regex_patterns` to exclude accepted words or patterns, and
the [`detection`](/guide/configuration#detection) settings to leave whole files
out (generated files, mocks, stories).

## Example output

```text
✖ Found 2 hardcoded texts

Hardcoded text
  ⚠ "Welcome back"  src/app/page.tsx:12:9
  ⚠ "Search…"  src/components/search.tsx:8:24

ℹ Run `translify hardcoded-fix` to replace them with translation calls.
```

## Options

| Option            | Description                                                                         |
| ----------------- | ----------------------------------------------------------------------------------- |
| `--output <FILE>` | Also write the findings to FILE: JSON when it ends in `.json`, plain text otherwise |

And the [global options](./#global-options).

## Exit code

- `0`: no hardcoded text
- `1`: hardcoded text found
- `2`: the command could not run (configuration, options, unreadable file)
