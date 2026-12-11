# OpenRouter Provider

`translify translate` and `translify review` call the OpenRouter Chat
Completions API directly, which gives access to the models of many providers
with one key.

## Setup

```yaml
# .translify/config.yml
ai:
  provider: openrouter
  model: deepseek/deepseek-v4-flash
  temperature: 0
  batch_size: 50
  verify: false
  values_only: false
```

The API key is never written in the configuration. Set it in the environment, or
in a `.env` file of the project:

```bash
export OPENROUTER_API_KEY=sk-or-...
```

`ai.api_key_env` names another variable to read instead.

## Models

For translation, we recommend starting with `deepseek/deepseek-v4-flash`: it is
optimized for efficient, high-throughput workloads and is currently one of the
lowest-cost capable options in the OpenRouter catalog. Prices and routed
providers can change, so check the live model page and validate quality against
your own catalog.

Use any model slug from the OpenRouter catalog:

```yaml
model: deepseek/deepseek-v4-flash # recommended
# model: openai/gpt-5.6-luna
# model: anthropic/claude-sonnet-4
# model: google/gemini-2.5-flash
```

## Usage and cost

OpenRouter reports token usage and cost. After each file and at the end of a
run, `translify translate` and `translify review` print the prompt, completion
and total tokens and the cost in USD.

## Verification

Enable a second LLM pass when you want the translated batch checked and
corrected before writing:

```yaml
ai:
  provider: openrouter
  verify: true
  verify_model: deepseek/deepseek-v4-flash
```

If `verify_model` is omitted, Translify uses the same `model` for translation
and verification.

## Values only

By default, Translify sends key-value pairs to the provider. If you want to send
only source text values, enable:

```yaml
ai:
  values_only: true
```

The provider must return the same number of translated values in the same order;
Translify then maps them back to the original keys.
