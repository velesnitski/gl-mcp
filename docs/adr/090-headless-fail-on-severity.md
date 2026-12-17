# ADR 090: Headless `--fail-on` for dependency audits

**Status:** Accepted
**Date:** 2026-12-17

## Context

Scheduled CI and factory jobs run `gl-mcp run audit_dependencies …` (ADR 076)
and want the job to fail when the audit finds something serious. Headless mode
exits 0 whenever the tool ran, so a job had to scrape the report text itself to
decide.

## Decision

- `gl-mcp run` takes `--fail-on critical|high|medium|low`, valid only with
  `audit_dependencies`. Other audit tools are left alone until a job needs them.
- A new exit code, `3` (`EXIT_FINDINGS`), means the audit ran and at least one
  vulnerable package's worst advisory is at or above the threshold. `0` means
  none is. `1` (tool error) and `2` (usage error) keep their meaning. The report
  goes to stdout either way.
- The count is read from the report's severity roll-up line ("Vulnerable
  packages by worst advisory: …"), whose wording is one shared constant used by
  the renderer and the reader, so the two cannot drift silently. Headless gets
  the same text as any MCP client; no new structured channel was added.
- The roll-up counts every vulnerable package, so `min_severity` (which only
  filters the table) does not change the decision. Unrated advisories never
  count toward any threshold.
- Fail closed: `summary_only=true` is a usage error (its line has no
  per-severity counts), and a successful report with neither a roll-up nor one of
  the two "no vulnerable package" sentences exits `1`.
- `--json` adds `"fail_on"` (the threshold) and `"at_or_above"` (the count, or
  `null` when it could not be read) to the existing record.

## Consequences

- A job can gate on `--fail-on high` without parsing anything.
- Coverage gaps (no lockfile, unsupported ecosystems) are not findings and do not
  trip the flag; they stay in the report's coverage section.
- Internal packages are still never sent to OSV; the flag only reads the result.
- Rewording the roll-up line changes the constant in one place; the round-trip
  tests on rendered reports catch a broken reader.
