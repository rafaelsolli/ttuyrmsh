# ttuyrmsh-work

Your lists of Jira issues and GitHub issues and pull requests, on top of
[`ttuyrmsh-core`](../ttuyrmsh-core)'s cache:

- `jira`, `github`: each service's requests, neither knowing of the other.
- `accounts`: Jira's accounts and GitHub's tokens.
- `lists`: your lists, and what the front-ends ask of one, whichever
  service it is of.

The requests are described in [`docs/api/work.md`](../../docs/api/work.md).
