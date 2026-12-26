# `translify check-config`

Checks the configuration and shows its main settings.

```sh
translify check-config
translify check-config --config config/i18n.yml
```

```text
✔ The configuration is valid
  File               /home/ada/shop/.translify/config.yml
  Default language   en
  Catalogs           messages/**/*.json
  Sources            src/**/*.{ts,tsx,js,jsx}, app/**/*.{ts,tsx,js,jsx}
  AI                 openai gpt-5.6-luna
  API key            OPENAI_API_KEY is not set (translate and review need it)
```

## What it checks

- The file is valid YAML with the expected structure: an unknown field, such as
  `translation:` for `translations:`, is an error with its line and column.
- Values are in range: a non-empty default language, at least one catalog
  pattern, a split depth of 1 or more, a `batch_size` from 1 to 500, a
  `request_timeout` from 1 to 1800, a `max_rate_limit_wait` from 1 to 2678400, a
  `temperature` from 0 to 2.
- `ai.base_url` is the root of an HTTP API, without a password, and
  `ai.extra_body` leaves out the fields that Translify sets.
- Regular expressions (`ignored_patterns`, `custom_regex_patterns`,
  `ignore_filenames_matching`, split group matchers) compile.
- Whether the variable of the API key is set, in the environment or `.env`
  (informational: only `translate` and `review` need it).

## Options

Only the [global options](./#global-options).

## Exit codes

- `0`: the configuration is valid;
- `2`: it is missing or not valid.
