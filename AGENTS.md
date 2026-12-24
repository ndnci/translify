# AGENTS.md

Instructions for AI coding agents working in this repository.

- At the end of each task, check whether the documentation needs updating so
  that it stays current.
- Run the checks that match your change before opening a pull request:
  `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, `pnpm typecheck`, `pnpm lint`, `pnpm test`,
  `pnpm format:check`, `pnpm spellcheck` and `pnpm docs:build`. After a change
  to the configuration model, regenerate the published schema with
  `UPDATE_SCHEMA=1 cargo test -p translify-config`.
- Keep `CHANGELOG.md` up to date.
- The version lives in `Cargo.toml` (`workspace.package`) and
  `packages/cli/package.json`, always the same. Update it to the most
  appropriate one in the same pull request. Check the latest published version
  first on https://www.npmjs.com/package/@ndnci/translify so that an unpublished
  version is not incremented during development: if npm has 0.5.0 and the code
  already says 0.6.0, that version is not published yet and can stay, unless the
  new changes call for a major bump.
- If possible, do not modify staged changes or run `git stash`.
- Each commit has a single author, the maintainer's Git identity: never add
  `Co-authored-by` or any trailer attributing work to an agent or tool.

## Language and commit conventions

- Everything in the repository is written in English: code, identifiers,
  comments, documentation, commit messages and pull request titles. The
  **Spelling** job (CSpell, `cspell.json`) enforces it; run `pnpm spellcheck`
  locally. Translation catalogs are the only files in other languages
  (`ignorePaths` in `cspell.json`).
- A technical term the dictionaries do not know goes into
  `.cspell/project-words.txt`. Text that is meant to be in another language
  (sample translations in tests or examples) gets a `cspell:ignore` comment at
  the top of its file listing those words, never an entry in the project words.
- Commit messages and pull request titles follow Conventional Commits:
  `type(scope): summary`, with type one of feat, fix, docs, style, refactor,
  perf, test, build, ci, chore or revert. The **PR title** check enforces it on
  the title, which becomes the squash commit on `main`; the `commit-msg` hook
  (Husky, installed by `pnpm install`) enforces it on every local commit. Both
  run `.github/scripts/check-commit-message.sh`.

## Git workflow

`main` is protected: nobody commits or pushes to it directly, and a pull request
merges only once its **CI ok** check passes. History keeps one squash commit per
pull request.

1. Start every task on a new branch from an up-to-date `main`:
   `git switch main && git pull --ff-only && git switch -c <type>/<short-topic>`
   (`feat`, `fix`, `docs`, `ci`, `refactor`, `test` or `chore`).
2. Commit on that branch and run the relevant checks locally.
3. Push the branch and open the pull request: `git push -u origin HEAD`, then
   `gh pr create` with a clear title (it becomes the squash commit's message)
   and description.
4. For the maintainer's own work, enable auto-merge:
   `gh pr merge --auto --squash`, then follow the checks with
   `gh pr checks --watch`. The pull request merges by itself once they pass.
5. If a check fails, fix it with new commits on the same branch. Never bypass
   the checks.
6. Finish every task by giving the pull request's link.

A pull request runs only the jobs that its files can break: the `changes` job of
`.github/workflows/ci.yml` reads its list of files. Markdown,
`.github/FUNDING.yml` and the spelling dictionaries (`cspell.json`, `.cspell/`)
are not code. When nothing else changed, the Node and Rust jobs are skipped,
**Spelling** and **Formatting** still run, the documentation site is built if
its pages changed, and **CI ok** passes. Once merged, such a change starts no CI
run on `main` and publishes no `edge` image. What is not code is listed three
times, twice in `ci.yml` and once in `container.yml`: change them together, and
take out of them any Markdown file that a test starts to read.

Pull requests from other contributors are reviewed and merged by the maintainer
by hand. Pushing anything other than a work branch (`main`, tags, releases,
packages) still needs an explicit request. Dependabot pull requests merge by
themselves once the required checks pass (`dependabot-auto-merge.yml`).
