# ADR 093: Patch lag for images pinned to an exact version

## Status

Accepted

## Context

Images and platform versions were checked for end of life only. A runtime pinned to
an exact patch (`node:X.Y.Z`) on a supported line produced no finding even after the
vendor shipped a security release for that line, so a critical runtime advisory
reached the team through a news article instead of the weekly email. Runtime
advisories are not in OSV, and vendor advisory feeds can lag the release itself by
days; the release data on endoflife.date does not.

Patch lag already existed for the GitLab instance, whose patch releases are
security releases. It was off for images because most tags name only a major or
minor, which pick up the latest patch on every rebuild.

## Decision

- A declared version with at least three numeric components is an exact pin; an
  exact pin behind the latest patch of its (supported) cycle is a finding, with the
  latest patch as the fix.
- Severity is HIGH where the vendor ships security fixes as coordinated patch
  releases (Node.js, GitLab), MEDIUM elsewhere.
- Major or minor tags are not checked for lag: they float.
- `verdict` takes the lag severity instead of a flag, so each caller states it.

## Consequences

- A security release becomes a finding as soon as endoflife.date lists it, without
  waiting for an advisory feed; the report names the patch to move to, not the CVE.
- Exact pins of other products may surface MEDIUM lag findings that are not
  security-relevant; that is the price of exact pinning without automated bumps.
- Version files (`.nvmrc`, `.node-version`) are not read yet.
