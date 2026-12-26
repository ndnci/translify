# OpenAI Provider

`translify translate` and `translify review` call the OpenAI Chat Completions
API directly.

## Setup

```yaml
# .translify/config.yml
ai:
  provider: openai
  model: gpt-5.6-luna # recommended for cost-sensitive workloads
  temperature: 0 # deterministic, best for translations
  batch_size: 50 # keys per request
  verify: false
  values_only: false
```

The API key is never written in the configuration. Set it in the environment, or
in a `.env` file of the project:

```bash
export OPENAI_API_KEY=sk-...
```

`ai.api_key_env` names another variable to read instead. See
[the API key](/guide/configuration#the-api-key) for the order in which the
places are read.

## Models

| Model           | Best fit                                      |
| --------------- | --------------------------------------------- |
| `gpt-5.6-luna`  | Cost-sensitive, high-volume translation       |
| `gpt-5.6-terra` | Higher quality while balancing cost           |
| `gpt-5.6-sol`   | Quality-first translation and difficult cases |

We recommend `gpt-5.6-luna` as the direct OpenAI starting point. OpenAI
describes it as the GPT-5.6 model for cost-sensitive, high-volume workloads.
Model pricing changes; follow the live OpenAI model page and run a
representative translation sample before choosing a production default.

## Interpolation variables

The prompt tells the model to keep interpolation variables exactly as they are;
[`translify review`](/commands/review) reports a translation whose placeholders
differ from the source's.

```json
{ "greeting": "Hello, {name}!" }
```

Translates to French as:

```json
{ "greeting": "Bonjour, {name} !" }
```

## Rate limits and batching

`batch_size` controls how many keys are sent per API call (default: `50`).
Reduce this if you hit rate limits on your OpenAI plan, or let Translify
[wait for them](/guide/configuration#rate-limits-and-quotas) with
`wait_on_rate_limit`.

OpenAI reports token usage, so `translify translate` prints prompt, completion,
and total tokens when the API returns them. Cost reporting is provider-specific
and is currently available with OpenRouter.
