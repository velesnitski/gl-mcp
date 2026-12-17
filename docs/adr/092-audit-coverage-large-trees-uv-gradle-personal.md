# ADR 092: Audit coverage — large trees, uv, Gradle build scripts, personal projects

## Status

Accepted

## Context

A coverage survey of a real instance, comparing what the audit read with what the
repositories hold, found four places where vulnerable dependencies went unseen
without any note in the report:

1. **Large trees.** The recursive tree walk stops at a page budget. Repositories
   with a vendored install, checked-in SDKs or generated assets exceed it, and the
   walk order does not put root files first, so a project's own root lockfile could
   be the file left out. Nothing in the report said so.
2. **uv.lock** was not recognised, though it is the lockfile of a growing share of
   Python projects.
3. **Gradle build scripts.** Android projects without a version catalog or
   `gradle.lockfile` declare their dependencies only in `build.gradle(.kts)`, so
   the whole app was reported as having no supported lockfile.
4. **Personal namespaces.** `*` meant every top-level group; projects owned by a
   user belong to no group and were never in scope.

## Decision

- When the recursive walk fills its budget, the root is listed, and each top-level
  folder is walked on its own budget, skipping folders that hold installed
  dependencies, generated output or media. Repositories where a folder walk still
  fills its budget are named in the coverage notes ("very large trees"), never
  silently truncated.
- `uv.lock` is parsed like `poetry.lock`; only packages with a public registry
  source are queried. The project itself, workspace members and git or path
  sources are internal and stay out of the query.
- `build.gradle(.kts)` contributes literal `group:artifact:version` coordinates of
  direct dependencies. Test configurations are dev-only; versions from variables,
  ranges and dynamic versions are counted as unversioned. Build scripts sort after
  real lockfiles under the per-repository cap, and a script that only references a
  catalog is not listed. Like a catalog, they are reported as direct-only coverage.
- Paths under `fixtures/` and `testdata/` are test data, not the project's
  dependencies, and are skipped like `vendor/`.
- `*` also covers non-archived projects in personal namespaces; `-name` excludes a
  user namespace as it does a group.

## Consequences

- Large repositories cost more API calls, but only those past the first budget,
  and small folders cost one call each.
- First reports after the upgrade show findings that existed before but were not
  visible; the weekly diff lists them as new.
- Still not covered, and stated as such: CocoaPods (no advisory feed), Swift
  packages without `Package.resolved`, npm and Composer manifests without a
  lockfile (ranges, not versions), JavaScript libraries copied into a repository,
  branches other than the default, and anything that runs but is not in GitLab
  (server packages, container image contents).
