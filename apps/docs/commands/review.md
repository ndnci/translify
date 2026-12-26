# `translify review`

Has the AI model of the configuration read the existing translations, score each
one from 0 to 100 and suggest a better text for those below a threshold; you
then accept or reject the suggestions. It is meant for catalogs filled by
machine translation, or by many hands, whose quality nobody has checked.

```sh
translify review                      # every language but the default one
translify review --lang fr,de         # only these languages
translify review --keys 'auth.*' home # only these keys
translify review --min-score 90       # stricter
translify review --output review.json # also write the report
translify review --yes                # accept every suggestion
```

It needs the provider's API key, like [`translate`](./translate): see
[The API key](/guide/configuration#the-api-key). Requests have the same
[time limits](/guide/configuration#time-limits) and
[waits for rate limits](/guide/configuration#rate-limits-and-quotas), which are
announced.

## What it checks

Each translation is compared with the text of the default language under the
same key. All the files of a language are read as one catalog: in a project with
[several catalogs](/guide/configuration#several-catalogs-in-one-project), a key
with different texts in two of them is reviewed once, with the last text, and
`review` warns about it. Before anything is sent, free **local checks** look for
what is certainly wrong:

| Check        | Severity        | Example                                                                   |
| ------------ | --------------- | ------------------------------------------------------------------------- |
| Empty        | error           | `""` where the source has text                                            |
| Placeholders | error           | `{name}`, `{count, plural, ...}`, `{{x}}` or `%s` lost, added or changed  |
| Tags         | error           | `<b>…</b>` or `<0>…</0>` that differ from the source                      |
| Identical    | warning or hint | The source text left as is (a hint for names and short labels)            |
| Length       | warning         | Over three times longer or shorter than a source of 20 characters or more |

Their findings go to the model as hints, and a translation with a local error
scores 50 at most, whatever the model says.

The **model** then reads the translations and reports, for each one, a score and
its issues: meaning, grammar, tone, placeholder, terminology (a term translated
unlike the rest of the catalog) or untranslated text. Below the threshold
(`--min-score`, 80 by default) it proposes a corrected text. The placeholders
and tags of every suggestion are checked again locally; a suggestion that breaks
them is flagged.

### Batches per language, with a glossary

Requests are made **per language**: each batch holds up to 60 keys
(`--batch-size`) of one language, in key order so that a namespace stays
together, each with its source text, its current translation and the local
findings. Reviewing one language at a time lets the model judge consistency
between keys. Each batch also carries:

- a **glossary** of that language: the frequent terms of the source texts and
  the translation the catalog uses most for each, limited to the terms found in
  the batch;
- a few translations of other keys, as examples of the catalog's tone and
  register.

### Scores

The model is asked to use the whole scale, with these marks:

| Score | Meaning                                                                                                    |
| ----- | ---------------------------------------------------------------------------------------------------------- |
| 100   | Perfect: accurate, natural and consistent                                                                  |
| 90    | Correct; at most a small stylistic preference                                                              |
| 80    | Acceptable: correct meaning, minor issues such as awkward wording                                          |
| 50    | Wrong in a way users would notice: ungrammatical, wrong register, inconsistent terms, a broken placeholder |
| 20    | Misleading: the meaning is partly wrong                                                                    |
| 0     | Wrong meaning, gibberish, or left untranslated                                                             |

At the end, a table gives for each language the number of translations reviewed,
how many came from the cache, the average score, the number below the threshold
and the number of suggestions, then lists the lowest scores (all of them with
`--verbose`).

## Accepting suggestions

In a terminal, `review` then asks what to do with the suggestions:

- `a` accepts them all, `r` rejects them all;
- `o` goes through them one by one: for each, `a` accepts, `r` rejects, `e` lets
  you type another text (checked for placeholders too), `s` skips the rest of
  the language and `q` stops.

Accepted texts are written to the file of their language that holds the key,
keeping the file's formatting. `--yes` accepts everything without asking;
`--dry-run` shows the review without writing anything.

## The cache

Verdicts are saved in `.translify/review.json`, keyed by a hash of the language,
key, source text, translation and model. A translation that has not changed
since its last review is not sent again: running `review` twice costs nothing
the second time, and after a change only the changed pairs are paid for. After a
review of every language and key, the entries of translations that changed or no
longer exist are dropped. The verdicts already received are kept even when a run
stops half way. `--no-cache` neither reads nor writes it. You can commit the
file to share the verdicts with the team, or ignore it.

## In CI

Outside a terminal, `review` writes nothing unless `--yes` is given: it shows
the report, writes it with `--output` (JSON when the file ends in `.json`, plain
text otherwise), and **exits with `1` when a translation scores below the
threshold**:

```yaml
- name: Translation quality
  env:
    OPENROUTER_API_KEY: ${{ secrets.OPENROUTER_API_KEY }}
  run: translify review --min-score 70 --output review.json
```

With the cache committed, a pipeline only pays for the translations that
changed.

## Options

| Option                | Description                                                                                        |
| --------------------- | -------------------------------------------------------------------------------------------------- |
| `--lang <LANGUAGES>`  | The languages to review, comma-separated or repeated (default: every language but the default one) |
| `--keys <GLOB>...`    | Keys to review: `auth.*`, or `home` for a key and the keys under it                                |
| `--min-score <SCORE>` | Translations scoring below it get a suggestion, 0 to 100 (default: 80)                             |
| `--model <MODEL>`     | The reviewing model (default: `ai.model`)                                                          |
| `--batch-size <N>`    | Keys per request (default: 60)                                                                     |
| `-y, --yes`           | Accept every suggestion without asking                                                             |
| `--output <FILE>`     | Also write the report to a file                                                                    |
| `--no-cache`          | Neither reuse nor save the verdicts of `.translify/review.json`                                    |
| `--dry-run`           | Review and report without writing the accepted suggestions                                         |

And the [global options](./#global-options).

## Exit codes

- `0`: done; in a terminal or with `--yes`, whatever the scores;
- `1`: outside a terminal without `--yes`, a translation scored below the
  threshold; or the provider failed;
- `2`: the configuration, the API key or an option is wrong.
