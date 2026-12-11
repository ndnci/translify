<!-- Sample translations, not English. cspell:ignore Accueil confidentialité Politique -->

# `translify check-unused`

Detect translation keys that are defined in your JSON files but never referenced
in source code.

## Usage

```bash
translify check-unused
translify check-unused --verbose
translify check-unused --output report.json
```

## Example output

```text
✖ Found 5 unused keys

  messages/en.json [en]
    ⚠ old.navbar.home          "Home"
    ⚠ deprecated.footer.link   "Privacy Policy"
    ⚠ beta.banner.text         "This feature is in beta"

  messages/fr.json [fr]
    ⚠ old.navbar.home          "Accueil"
    ⚠ deprecated.footer.link   "Politique de confidentialité"

ℹ Review them, then remove the stale keys (`translify audit-fix --include unused` removes them all).
```

## Options

| Option            | Description                                                                         |
| ----------------- | ----------------------------------------------------------------------------------- |
| `--output <FILE>` | Also write the findings to FILE: JSON when it ends in `.json`, plain text otherwise |

And the [global options](./#global-options).

## Exit code

- `0`: no unused keys
- `1`: unused keys found
- `2`: the command could not run (configuration, options, unreadable file)

## Notes

Unused keys do not always mean they should be deleted. Some keys may be:

- Used dynamically: `t(\`${key}\`)` — Translify can't detect these statically
- Used in a part of your codebase not covered by `source.include`
- Intentionally kept for future use

Always review before removing.
