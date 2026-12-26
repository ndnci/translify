# `translify translate`

Translates the missing keys with the AI model of the configuration.

## Requirements

- The provider and model in the [`ai`](/guide/configuration#ai) section of
  `.translify/config.yml` (OpenAI by default).
- The provider's API key in the environment or the project's `.env`:
  `OPENAI_API_KEY` for OpenAI, `OPENROUTER_API_KEY` for OpenRouter, or the
  variable named by `ai.api_key_env`, needed with
  [another service](/providers/openai-compatible) if it uses a key. It is never
  read from the configuration file.

## Usage

```sh
# Translate every missing or empty key of every language
translify translate

# What would be translated: nothing is sent, no API key needed
translify translate --dry-run

# Only French
translify translate --locale fr

# Only some catalog files
translify translate --file messages/fr/common.json --file messages/fr/legal.json
translify translate --file messages/fr/common.json,messages/fr/legal.json

# Translate every key again, filled ones included
translify translate --all

# Only the overall progress
translify translate --no-details

# What to do with a saved checkpoint, without being asked
translify translate --resume
translify translate --restart
```

## How it works

1. The default language is the source.
2. For each other language, the keys that are missing or empty (or every key
   with `--all`) are collected, file by file.
3. They are sent in batches of `ai.batch_size` keys; with `ai.verify`, a second
   pass checks and corrects each batch.
4. Each file is written as soon as its translations are complete, keeping its
   formatting.

With one directory per language, such as `messages/en/auth.json` and
`messages/fr/auth.json`, each target file is translated from its matching file
of the default language; when there is none, from the whole default-language
catalog.

A project can hold
[several catalogs](/guide/configuration#several-catalogs-in-one-project), such
as `messages/web/en.json` and `messages/mobile/en.json`: each file is translated
from the source in its own directory only. If a file has no source there,
`translate` stops before sending anything and names the files, since it cannot
tell which catalog the file translates: create its source, or exclude it with a
`!` pattern in `translations.files`.

By default, `translate` shows the progress of each file of each language, with
counts such as `(126/2396)`; `--no-details` shows only the overall progress.
Outside a terminal, such as in CI, the number of keys done is written every 30
seconds or so. When the provider reports usage, the tokens are printed at the
end, and with OpenRouter the cost in USD.

If the provider rejects a request, the error shows the HTTP status, the
provider's code and message, and what to change (an unknown model, a quota, a
response cut short by the token limit), never the API key.

## When the provider is slow or stops answering

A request that gets no complete answer within
[`ai.request_timeout`](/guide/configuration#time-limits) (180 seconds by
default), or that fails because of the network, a short rate limit or a server
error, is made again. Each new attempt is announced on standard error, even with
`--no-details` and outside a terminal:

```text
warning: openrouter did not finish answering within 180 s: trying again in 1 s (retry 1 of 4)
```

When the attempts run out, or after three times `ai.request_timeout` (at least
five minutes), the command stops with an error and exits with `1`. The finished
batches are kept, and `ai.request_timeout` can be changed before resuming.

## When a quota is used up

By default, a rate limit that lasts more than a minute stops the command, with
the time at which it resets. With
[`ai.wait_on_rate_limit`](/guide/configuration#rate-limits-and-quotas), the
command waits, even for hours, and goes on by itself with the batch that was
refused:

```text
warning: ai-gateway.vercel.sh answered HTTP 429: window used up: trying again at 18:04, in 4 h 59 min (126 of 1000 done, 874 left)
```

In a terminal, the time left is counted down; elsewhere, it is written every ten
minutes. Ctrl+C stops the wait: the finished batches are kept.

## Resuming

During a run, translated batches are saved to
`.translify/translate-checkpoint.json`. If the provider fails, the network drops
or the command is interrupted, run the same command again to resume without
paying for the finished batches again. In a terminal, Translify asks whether to
resume; elsewhere it resumes when the checkpoint matches the same command,
configuration and files. A checkpoint is never resumed with another provider,
`ai.base_url`, model or `ai.extra_body`; the settings about time, rate limits
and the API key can change. `--resume` and `--restart` decide without asking.
The checkpoint is removed after a successful run.

## Options

| Option                 | Description                                                          |
| ---------------------- | -------------------------------------------------------------------- |
| `--locale <LANGUAGES>` | Only these languages, comma-separated or repeated (alias: `--lang`)  |
| `--file <FILE>`        | Only these catalog files, comma-separated or repeated                |
| `--all`                | Translate every key again, not only the missing and empty ones       |
| `--no-details`         | Show only the overall progress                                       |
| `--resume`             | Resume a saved checkpoint without asking                             |
| `--restart`            | Discard a saved checkpoint and start over                            |
| `--dry-run`            | Show what would be translated, without sending anything to the model |

And the [global options](./#global-options).

## Settings

```yaml
ai:
  provider: openrouter
  model: deepseek/deepseek-v4.1-flash
  temperature: 0
  batch_size: 50
  verify: true
  verify_model: deepseek/deepseek-v4.1-flash
  values_only: true
```

| Setting               | Description                                                                     |
| --------------------- | ------------------------------------------------------------------------------- |
| `batch_size`          | Keys per request (1 to 500)                                                     |
| `verify`              | A second pass checks and corrects each translated batch                         |
| `verify_model`        | The model of that pass (default: `model`)                                       |
| `values_only`         | Send only the source values, without their keys, and match the answers by order |
| `request_timeout`     | Seconds the provider has to finish answering a request (default: 180)           |
| `wait_on_rate_limit`  | Wait until a rate limit or a quota resets (default: `false`)                    |
| `max_rate_limit_wait` | The longest of these waits for one request, in seconds (default: 21600)         |

See [Choosing an AI model](/guide/models) and the [OpenAI](/providers/openai),
[OpenRouter](/providers/openrouter) and
[OpenAI-compatible](/providers/openai-compatible) pages. To check translations
that already exist, use [`review`](./review).

## Exit codes

- `0`: translated, nothing to translate, or `--dry-run`;
- `1`: the provider failed, a rate limit was not waited for, or a file could not
  be written (finished batches are kept in the checkpoint);
- `2`: the configuration is not valid, the API key is not set, or the source of
  a file cannot be told.
