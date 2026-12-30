# ADR 098: Bun lockfiles in the dependency audit

## Status

Accepted

## Context

`audit_dependencies` did not know `bun.lock`. A project that uses bun was listed as
having no lockfile, so its packages were never checked, while code search already
treated the same file as a lockfile.

## Decision

1. `bun.lock` is parsed as JSON with trailing commas and comments. Every entry of
   `packages` with a version number is matched against OSV as an npm package, nested
   versions included.
2. Workspaces, git checkouts, tarballs and paths are internal: their names are not sent
   out. The same goes for a registry on the GitLab host.
3. Runtime, build and dev follow the declared dependencies of every workspace, as for
   npm and pnpm. An aliased package is reported under its real name.
4. The old binary `bun.lockb` is not parsed. The report names it as not auditable, with
   the command that converts it.

## Consequences

- Repositories that looked empty can now show findings.
- No new dependency and no extra request: the lockfile lists its own roots.
