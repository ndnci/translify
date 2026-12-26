# `translify studio`

Opens a local translation workspace in your browser.

```sh
translify studio
translify studio --port 5174
translify studio --no-open   # print the URL instead of opening the browser
```

The studio is served by the `translify` binary itself and listens on `127.0.0.1`
only. Stop it with <kbd>Ctrl</kbd> + <kbd>C</kbd>.

## Translator

The landing page is a free-form translator using the provider and model of `ai`
in `.translify/config.yml`. It reports input, output and total tokens when the
provider returns them, plus the cost in USD for OpenRouter requests when
available.

## Catalogs

The sidebar groups the files of every language into one item: for example,
`messages/en/common.json` and `messages/fr/common.json` appear once as
`messages/common`; choose the language in the header.

The catalog view lets you:

- search keys and values;
- show missing or completed entries;
- put the default or current language first;
- edit a value directly, without reformatting the rest of its JSON file;
- translate a value with AI, regenerate it, or request 1 to 10 alternatives;
- choose an alternative or regenerate from one candidate;
- see the tokens and cost of every AI request.

## Requirements

Editing works without AI. The AI actions need the provider's API key in the
environment or `.env`, as [`translate`](./translate) does. When a rate limit or
a quota lasts more than a minute, the page shows when it resets instead of
waiting, even with `ai.wait_on_rate_limit`.

## Options

| Option              | Description                                                             |
| ------------------- | ----------------------------------------------------------------------- |
| `-p, --port <PORT>` | The port to listen on, on 127.0.0.1 (default: 4983; 0 picks a free one) |
| `--no-open`         | Do not open the browser                                                 |

And the [global options](./#global-options).

## Exit codes

- `0`: stopped;
- `2`: the configuration could not be read or the port is taken.
