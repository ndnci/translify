# `translify schema`

Prints the JSON Schema of `.translify/config.yml`, or writes it to a file.

```sh
translify schema
translify schema --out .translify/schema.json
```

The same schema is published at
<https://ndnci.github.io/translify/schema/config.json>, and the files written by
`init` and `migrate` point to it on their first line, so editors with a YAML
language server need nothing more. `schema` is for working offline, or with the
exact version installed:

```yaml
# yaml-language-server: $schema=./schema.json
```

## Options

| Option         | Description       |
| -------------- | ----------------- |
| `--out <FILE>` | The file to write |

And the [global options](./#global-options).

## Exit codes

- `0`: printed or written;
- `2`: the file could not be written.
