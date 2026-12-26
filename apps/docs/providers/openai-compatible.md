# OpenAI-compatible providers

Translify works with any service that offers the OpenAI Chat Completions API: a
gateway, another provider's API, or a model on your own machine. Set its root in
`ai.base_url`; nothing else depends on the service.

```yaml
# .translify/config.yml
ai:
  base_url: https://api.example.com/v1
  api_key_env: EXAMPLE_API_KEY
  model: any-model-name
```

Translify sends its requests to `<base_url>/chat/completions` and checks the
service before a run with `<base_url>/models`. The model is any name the service
knows. Messages name the service by its host, such as `api.example.com`.

## The API key

`ai.api_key_env` names the variable that holds the key, in the environment or in
the project's `.env`. **Without it, no key is sent**, which suits a local
server: the key of `OPENAI_API_KEY` or `OPENROUTER_API_KEY` never goes to
another service unless `api_key_env` names it. If the variable is named but not
set, the command stops: Translify never tries another key or another provider.

## Without a list of models

Turn the check off when the service has no `/models`, or when the key may not
read it:

```yaml
ai:
  check_models: false
```

## More request fields

`ai.extra_body` adds fields to the JSON body of each request, for instance to
turn off the reasoning of a model, which is slow and costly for translations:

```yaml
ai:
  extra_body:
    reasoning_effort: none
```

The names and values are those of the service. `model`, `messages`, `stream` and
`n` cannot be set there. `temperature` and `response_format`, which Translify
sends, can only be `null`: they are then left out, for a service that refuses
them.

```yaml
ai:
  extra_body:
    temperature: null
    response_format: null # the prompt still asks for JSON
```

The file is meant to be committed: never write a key in `extra_body`.

## Subscriptions and quotas

A plan with a quota that renews, such as every five hours, answers HTTP 429 once
it is used up. `wait_on_rate_limit` waits until it renews and goes on by itself:

```yaml
ai:
  wait_on_rate_limit: true
  max_rate_limit_wait: 21600 # seconds: 6 hours
```

See [Rate limits and quotas](/guide/configuration#rate-limits-and-quotas).

## Examples

These follow the documentation of each service, in December 2026; check it for
the current models and fields.

### Vercel AI Gateway

```yaml
ai:
  base_url: https://ai-gateway.vercel.sh/v1
  api_key_env: AI_GATEWAY_API_KEY
  model: deepseek/deepseek-v4.1-flash # a creator/model slug of the gateway
  wait_on_rate_limit: true
  extra_body:
    reasoning_effort: none
```

With a
[Token Pass](https://vercel.com/docs/ai-gateway/token-pass/models-and-routing),
create the key with **Restrict to Token Pass only**, and use one of the models
the pass covers, such as `deepseek/deepseek-v4.1-flash`: any other one answers
HTTP 403. Such a key gets HTTP 429 until the 5-hour window resets, which
`wait_on_rate_limit` waits for, and HTTP 403 once the monthly allowance is used
up, which stops the run. With any other key, the gateway itself goes on with
your paid credits when the pass runs out: Translify cannot see it.

### LiteLLM

```yaml
ai:
  base_url: http://localhost:4000/v1
  api_key_env: LITELLM_API_KEY
  model: my-model # a model_name of the proxy
```

### Ollama

```yaml
ai:
  base_url: http://localhost:11434/v1
  model: qwen3:8b
  request_timeout: 600 # a local model can be slow
  batch_size: 10
  extra_body:
    reasoning_effort: none
```

No key is needed.

### DeepSeek

```yaml
ai:
  base_url: https://api.deepseek.com
  api_key_env: DEEPSEEK_API_KEY
  model: deepseek-flash
  extra_body:
    thinking: { type: disabled }
```

An empty account answers HTTP 402, which stops the run at once.
