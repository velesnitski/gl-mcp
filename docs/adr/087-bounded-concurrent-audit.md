# ADR 087: The dependency audit scans repositories concurrently, in a fixed order

**Status:** Accepted
**Date:** 2026-12-03

## Context

`--dependency-audit` scanned repositories in fixed batches, each batch waiting for
its slowest member, and fetched every file of a repository one after another.
On large groups almost all the run time was waiting on the GitLab API, and a few
large repositories set the pace for everything else.

## Decision

- Repositories are scanned through a bounded pool (`REPO_CONCURRENCY`), started
  as slots free up, not in batches. Results carry their index and are sorted back
  into target order, so the report is identical to a one-at-a-time scan. An
  order-preserving stream was tried first: finished scans then hold their slots
  behind one slow repository, which caps the useful parallelism.
- Within a repository, file downloads run through a small bounded pool
  (`FILE_CONCURRENCY`), consumed in their original order; a failed lockfile
  download still fails that repository's scan, as before.
- Advisory records are fetched the same way as repositories
  (`ADVISORY_CONCURRENCY`, index-sorted).
- Each phase logs its duration (`phase: … in …`) and each repository its scan time
  at debug level, so a slow run shows where the time went.
- GitLab rate limits stay handled by the client's 429 retry.

## Consequences

- Run time is bounded by GitLab's capacity rather than by batch barriers.
- A test with a fake GitLab whose earlier repositories answer slowest proves the
  order is restored; it fails if the sort is removed.
- Reusing unchanged repositories across runs is not part of this change: CI
  credential findings carry a per-process fingerprint by design (ADR 081), so they
  cannot be cached; only the dependency side could be.
