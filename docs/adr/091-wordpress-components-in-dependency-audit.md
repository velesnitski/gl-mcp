# ADR 091: WordPress components in the dependency audit

## Status

Accepted

## Context

The dependency audit reads lockfiles and matches them against OSV. WordPress sites
keep their plugins, themes and core as plain files committed into the repository:
there is no lockfile entry, and OSV has no WordPress feed. A critical advisory against
a widely used plugin therefore never reached the report, though the plugin sat in the
scanned repositories.

The recursive tree walk is capped, and a WordPress install alone is larger than the
cap, so the component folders are often not reached by the walk at all.

## Decision

- A component is found by path: `wp-content/plugins/<slug>/<slug>.php`,
  `wp-content/themes/<slug>/style.css` and `wp-includes/version.php`, under any
  prefix. When the tree shows any WordPress marker (`wp-admin`, `wp-content`,
  `wp-includes`, `wp-config.php`), the plugin and theme folders of that site root are
  listed directly, so the cap does not hide them.
- The version comes from the component's own header (`Version:`), or `$wp_version`
  for core, within the first 8 KiB, as WordPress reads it.
- Components are matched against WPVulnerability, a keyless API that aggregates the
  CVE, Wordfence and Patchstack records with version ranges. Plugin and theme records
  are filtered by range locally; core is asked per version. `WPVULN_API_URL` points at
  a mirror.
- Results become ordinary package findings (ecosystem "WordPress plugin", "WordPress
  theme", "WordPress"): one table, one severity scale, one weekly diff, one fix column.
  Ids are the CVE where there is one; the feed's internal hashes are not shown.
- Partial lookup failures are a warning; all failing fails the audit, as with OSV.

## Privacy

Only slugs and core versions are sent. Unlike internal package names, these are not
private: a deployed site serves every plugin and theme path in its pages. In-house
components are sent the same way and simply return no advisories.

## Consequences

- Vendored components with a non-standard main file name are not found; the common
  `<slug>.php` layout covers the large majority.
- Must-use plugins and drop-ins are out of scope.
- A repository can differ from what runs in production; the report states what is
  committed.
