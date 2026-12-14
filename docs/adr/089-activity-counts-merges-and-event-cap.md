# ADR 089: Activity counts exclude merge pushes and say when history is capped

**Status:** Accepted
**Date:** 2026-12-14

## Context

The people tools (`get_user_activity`, `get_team_activity`,
`get_group_activity`, `compare_developers`) count work from a user's events.
Three problems made the numbers misleading:

- Events were read newest first, ten pages at most, with no date filter. A busy
  developer's window was silently cut, and every call read all ten pages even
  for a one-day window.
- A push was treated as a merge only when it carried more than 20 commits. A
  push whose head is a merge commit (a lead merging a feature branch, a
  developer merging the default branch into theirs) was credited in full,
  including commits other people wrote. Group activity had no merge rule at all.
- Small teams: with two or three active members, one heavy contributor dominates
  any share or ratio derived from the table.

## Decision

- Events are requested with GitLab's `after` date filter (one day early, since it
  is exclusive and date-only, then trimmed exactly), and up to `MAX_EVENT_PAGES`
  pages are read. If the ceiling is reached while the oldest event read is still
  inside the window, the output names the affected users and says their counts
  are a lower bound.
- One classifier, `classify_push`, decides what a push contributes, used by all
  four tools. A push is a merge when its head commit title is a git or GitLab
  merge title, or when it is a bulk push (more than 20 commits). A merge push
  credits no commits; it is counted as a merge. A title that only mentions the
  word "merge" is ordinary work.
- The team table states that commits exclude merge pushes, and adds a note when
  fewer than three members were active.

## Consequences

- Commit counts drop for people who merge often, leads in particular; merges stay
  visible in their own column.
- A merge push that also carried the pusher's own commits credits none of them:
  undercounting is preferred over crediting other people's work.
- Activity remains a volume measure, not a quality measure.
