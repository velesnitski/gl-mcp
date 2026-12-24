# ADR 094: AI adoption scan for GitHub repositories

## Status

Accepted. The GitHub client described here was replaced by ADR 096.

## Context

The AI adoption scan reads GitLab only. Repositories hosted on GitHub could not be
scored, even one at a time, without mirroring them into GitLab first. Organisation
scans on GitHub are not needed; the need is a one-off report on a single
repository, optionally for one person.

## Decision

- `get_ai_adoption` and `generate_ai_adoption_report` accept a GitHub repository
  link (`https://github.com/owner/repo`, `github.com/owner/repo.git`,
  `git@github.com:owner/repo.git`, or any page of the repo) in `group_path`. The
  `--adoption-report` CLI accepts the same. A link is never resolved as a GitLab
  instance, so no GitLab client is needed for it.
- The repository is read through the GitHub REST API and each answer is reshaped
  into the GitLab JSON the scan already reads: directory listings, file objects
  (same `size`/base64 `content`), commits, branches and pull requests. A small
  `Source` enum in the fetch layer picks the host; detection, scoring and rendering
  are shared, and report links drop GitLab's `/-/` segment on GitHub.
- The token comes from the `GITHUB_TOKEN` environment variable only, marked
  sensitive on the request. It is never a tool argument, because arguments reach
  transcripts and the analytics log. Public repositories work without it at
  GitHub's lower unauthenticated rate limit.
- A new optional `author` parameter (both hosts) keeps only commits and merge or
  pull requests whose author name, email or username contains the given text,
  case-insensitively, and names the filter in the report title.

## Consequences

- GitHub has no "commits on every branch" listing, so trailers that squash-merge
  removed from the default branch are not recovered there; the commit share is
  default-branch only.
- Pull request reviewers come from submitted reviews, fetched only for merged
  AI-marked pull requests (the list carries pending review requests only), so the
  unreviewed-merge check costs at most one call per such pull request.
- One repository per call; GitHub organisations are not scanned.
