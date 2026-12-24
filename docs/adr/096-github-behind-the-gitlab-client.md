# ADR 096: GitHub behind the GitLab client

## Status

Accepted. Supersedes the separate GitHub client of ADR 094.

## Context

Most read tools do not depend on GitLab itself: they need commits, files, merge
requests or issues, and take them from one shared client. ADR 094 already reshaped
GitHub answers into GitLab JSON, but only for the AI adoption scan.

The danger in widening that is silence. Many tools treat a failed request as "no
data", so a request GitHub cannot answer could read as "no findings".

## Decision

1. **The translation sits in the client.** For a GitHub client, `get` maps the GitLab
   path to the GitHub REST API and reshapes the answer. Tools are unchanged, and the
   adoption scan uses the same path.
2. **A repository link is enough.** A GitHub link in `project_id`, or
   `instance: github` with `owner/repo`, selects it. One repository per call. The
   token comes from `GITHUB_TOKEN` only; public repositories work without it.
3. **Only tested tools are allowed.** One check in front of every tool call refuses a
   GitHub target for any tool not on the list. A test drives every listed tool through
   the real server against a fake GitHub.
4. **Incomplete data is said out loud.** Any failure other than "not found", any filter
   that does not exist on GitHub, and any size limit reached is collected during the
   call and put on top of the answer.
5. **Read-only.** A GitHub client refuses every write.

## Consequences

- Not covered: pipelines, code search, activity feeds, HTML reports, whole
  organisations, and CI secrets.
- Commits come from one branch: GitHub has no "every branch" listing. The adoption scan
  now says so.
- Pull requests are filtered here, because GitHub's list cannot filter by merge, author
  or date. At most 1000 are searched per call.
- Reviewers of merged pull requests cost one call each. Without a token, GitHub's low
  hourly limit is reached quickly; the answer then says that requests failed.
- GitHub's open-issue count includes pull requests and is labelled that way.
