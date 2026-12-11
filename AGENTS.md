# AGENTS.md

Instructions for AI coding agents working in this repository.

- At the end of each task, check whether the documentation needs updating so
  that it stays current.
- Keep `CHANGELOG.md` up to date.
- Update the CLI version in `package.json` to the most appropriate one in the
  same pull request. Check the latest published version first on
  https://www.npmjs.com/package/@ndnci/translify so that an unpublished version
  is not incremented during development: if npm has 0.5.0 and the code already
  says 0.6.0, that version is not published yet and can stay, unless the new
  changes call for a major bump.
- If possible, do not modify staged changes or run `git stash`.
- Each commit has a single author, the maintainer's Git identity: never add
  `Co-authored-by` or any trailer attributing work to an agent or tool.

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

Pull requests from other contributors are reviewed and merged by the maintainer
by hand. Pushing anything other than a work branch (`main`, tags, releases,
packages) still needs an explicit request.
