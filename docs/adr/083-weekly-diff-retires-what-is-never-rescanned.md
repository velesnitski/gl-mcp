# ADR 083: The weekly diff retires what will never be rescanned; end of life says what it knows

**Status:** Accepted
**Date:** 2026-11-30

## Context

The weekly report carries a finding forward as still open when its repository was
not rescanned. That is right for a scan that failed. It is wrong for anything that
will never be rescanned again, and those findings stayed in every email:

- An archived project, or a project in an archived group: the audit lists only
  active projects.
- A moved project: its old path redirects, so it never reads as deleted, while
  the audit scans it under the new path. Findings under the old path became
  permanent duplicates.
- A deleted project.
- A platform entry whose name changed: "GitLab instance (host)" after a host
  rename, "GitLab runners (n)" after the runner count changed, or an instance
  upgraded to a supported release (no finding, so never "rescanned").

Pipelines worked around the first case with their own pre-run pruning scripts,
duplicated per pipeline.

Separately, an end-of-life cycle was always described as "no security fixes
since". Some vendors keep backporting selected fixes to a cycle past its
end-of-life date; endoflife.date records that as a latest release dated after
the end of life. The sentence was then false, and readers rightly disputed it.

## Decision

- Before the diff, `weekly_report` looks up every project path in last week's
  snapshots that was not scanned this run. It drops the repository when GitLab
  confirms it is archived (project or ancestor group), moved
  (`path_with_namespace` differs) or deleted (404). Any other answer keeps it, so
  an outage never wipes findings. Dropped findings simply stop; they are not
  counted as fixed. Each drop is logged with its reason.
- When the platform answered this run (instance version read, runner list read),
  last week's platform entries count as rescanned whatever their name was, so
  they are judged fixed when no longer reported. If the runner list is not
  readable (no admin token), runner entries carry as before.
- `Cycle` keeps endoflife.date's `latestReleaseDate`. For a cycle past end of
  life whose latest release is newer than that date:
  - on the latest release: MEDIUM, "past end of life, only selected fixes are
    backported, not all", upgrade target unchanged;
  - behind it, where patch numbers are the vendor's own (`patch_lag`): HIGH,
    take the backport now, then upgrade.
  A cycle with no release after its end of life keeps "no security fixes since".

## Consequences

- Archiving, moving or deleting a repository removes its findings from the next
  email with no pipeline change; per-pipeline pruning scripts become redundant.
- One extra API call per unscanned repository in the previous snapshot (plus a
  cached call per ancestor group); usually a handful.
- A partly backported cycle no longer counts toward critical/high totals; it
  remains listed with its upgrade target.

## Addendum (v2.14.0)

- Retirement reasons are a `Retired` enum; the lookup and pruning live in one
  function, `drop_retired`, which logs every repository it keeps because its
  state could not be read. Covered by an offline fake-GitLab test.
- Platform pseudo-repository names have one definition (`platform_repo`,
  `platform_kind`) shared by the code that writes them and the code that reads
  them back.
- Snapshots carry `urgent_new`: the count of new critical/high findings (new
  live credentials for the CI snapshot), `null` on a baseline run, computed by
  the same function as the subject. Mid-week gates read the number instead of
  parsing the subject; a missing or malformed field must read as "send".
