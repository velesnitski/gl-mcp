# ADR 080: Unmasked CI/CD variables, judged by value

**Status:** Accepted
**Date:** 2026-11-12

## Context

`audit_ci_security` reported a CI/CD variable as an unmasked secret when its name
contained a word such as KEY, PRIVATE or PASS. Names alone mislead both ways:
`STORAGE_PRIVATE_BUCKET` and `DEPLOY_PUB_KEY` are not secrets, a variable holding
`$OTHER_VAR` or `true` holds nothing, and a single-line value under a `PRIVATE_KEY`
name can be masked while a multi-line one cannot. The CI-literal email (ADR 079)
listed credentials typed into CI files but not these variables, which its readers
also act on.

## Decision

- The variable check reads the value the API returns, decides what it is, and keeps
  only its length and a per-run fingerprint (ADR 078). Nothing about the value is
  printed or stored.
  - Empty values, references to other variables, booleans, placeholders and paths
    are not secrets, whatever the name.
  - Multi-line or PEM-armoured values are key material: HIGH, fixed by file type.
  - JSON values (`DOCKER_AUTH_CONFIG`) cannot be masked: MEDIUM, fixed by
    protection, scoping and a robot credential.
  - Other values are single-line secrets: MEDIUM, fixed by masking.
  - Without a readable value the name decides, as before.
- A value holding only public SSH keys or certificates is not a secret; neither is
  a reference to a secret store (GCP `name:latest`, `projects/…/secrets/…`, AWS
  Secrets Manager or SSM ARNs, Vault paths, `op://`), nor an address: an email, a
  hostname or IP, or a URL without user info, query or a token-length segment. A
  webhook's long path segment is its secret, so webhooks still count. These rules
  apply to CI-file literals too.
- For variables the last word of the name decides: one ending in USER, LOGIN,
  EMAIL, NAME, TYPE, TTL, PATH, FILE, VERSION, MODE and similar describes a secret
  rather than holding one, so `DB_USER_PASSWORD` still counts.
- Names that locate a resource (`_BUCKET`, `_ENDPOINT`, `_REGION`, `_HOST`,
  `_PORT`, `_DIR`) and public keys (`PUB_KEY`) are not secrets.
- A secret-named variable skipped because of its value or name is listed with the
  reason, never the value, so a skip can be verified by whoever owns the variable.
- Whether a variable is protected is stated. Masking keeps a value out of logs;
  protection keeps it from pipelines on unprotected branches.
- The weekly scan reads each project's variables and adds them to the CI-literal
  email, grouped by value, and to its snapshot so new ones are tracked. A project
  whose variables the token cannot read is listed as not checked, and its earlier
  variable findings carry over rather than reading as fixed.

## Consequences

- One request more per project in the weekly scan.
- Fewer false positives, and a severity that matches what fixing it takes.
- Key material in an unmasked variable counts as a new live finding and so trips
  the mid-week CI email; ordinary unmasked secrets do not.

## Addendum (2.22.1): rows grouped by owning group

The CI email is one list for the whole instance, and a lead reading it could not
tell at a glance which rows were theirs: a table forwarded to one team read as that
team's findings. Both CI tables (credentials written into CI files, unmasked
variables) now show their rows under a heading per owning group, the repository's
namespace without the repo name, with the row count. A value found in several
groups sits under "several groups". Which rows are shown, and their order within a
group, do not change; groups follow the order of their first row, so the most
severe group still comes first. No team list is kept: the group path is the owner.

## Addendum (2.23.0): variables set on groups

Only project variables were read, so a secret set on a group, which every project
below it inherits, was invisible although it reaches the most pipelines.

- The groups are the namespaces above the scanned projects, so no extra selection or
  listing is needed. Each is read once and goes through the same check.
- A group is listed as `group/*`; no project path can end like that. The same value
  on a group and on a project stays one secret in several places.
- Listing group variables usually needs Owner on the group. A refusal or an outage is
  reported as not checked, and earlier findings carry over. A 404 is a personal
  namespace, not a group, and is left out.
- Variables are read page by page, up to 1000 per project or group; before, only the
  first 100 were seen.
- Instance-level variables need an administrator token and are still not read.

The first run after the upgrade can list existing group secrets as new.
