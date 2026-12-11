# `translify migrate`

Converts a Translify 1 configuration (`translify.config.ts`, `.js`, `.mjs`,
`.cjs` or `.json`) to `.translify/config.yml`, then removes the old file.

```sh
translify migrate             # the project of the current directory
translify migrate --dry-run   # print the new file and the notes, write nothing
translify migrate --all       # every Translify 1 project below the current directory
translify migrate --all ~/code
```

The old file is read without being run, and the values it cannot read that way
are listed instead of being guessed. API keys written in the file are not
copied. [Migrating from 1.x](/guide/migrating) explains what changes and what
the notes mean.

Other commands run in a Translify 1 project migrate it by themselves when they
run in a terminal.

## Options

| Option        | Description                                                                                                                                               |
| ------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--all [DIR]` | Every Translify 1 project below DIR (default: the current directory), skipping `node_modules`, `target`, `dist`, `build`, `vendor` and hidden directories |
| `--dry-run`   | Show the new configuration without writing it                                                                                                             |

And the [global options](./#global-options).

## Exit codes

- `0`: migrated, or nothing to migrate (the project already uses
  `.translify/config.yml`, or `--all` found no Translify 1 project);
- `1`: with `--all`, at least one project could not be converted (the others
  were);
- `2`: no Translify 1 configuration in the directory or above, or it could not
  be converted.
