# ADR 086: Dormant repositories are marked in the weekly emails

**Status:** Accepted
**Date:** 2026-12-03

## Context

ADR 083 removed archived, moved and deleted repositories from the weekly diff.
What remained were repositories nobody archived but nobody had touched for years.
They are still listed as active by GitLab, so they are scanned, and old lockfiles
carry many advisories: in practice they can hold a large share of the open
critical/high total, while readers cannot tell them from live services.

Dropping them would hide risk: a repository with no commits may still be what
runs in production.

## Decision

- `resolve_targets` returns a `Targets` struct that also carries each project's
  `last_activity_at` (already in the listing; no extra API call).
- A repository with no activity for more than 365 days (`DORMANT_DAYS`) is
  **dormant**. It stays in every count and list, and wherever the emails show a
  repository name (`repo_cell`, one helper) it carries a small
  "dormant · last change YYYY-MM" tag.
- When dormant repositories hold any open runtime critical/high, one line under
  the headline says how many and in how many repositories, and what to do:
  archive the retired ones (they then leave the report, ADR 083); upgrade the
  ones still deployed.
- An unparseable date is never guessed dormant.

## Consequences

- Readers can tell old code from live services at a glance, and the archive
  action is spelled out; nothing is hidden from the totals.
- Archiving a dormant repository removes its findings from the next email.
