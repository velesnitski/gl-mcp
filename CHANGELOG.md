# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.26.0] - 2026-12-30

### Added

- `audit_dependencies` reads `bun.lock`. A project that uses bun was reported as having no
  lockfile. The binary `bun.lockb` is named as not auditable. (ADR 098)

### Security

- The Docker image uses a minimal base with no shell or package manager, and runs as a
  non-root user. Mounted files must be readable by that user. (ADR 097)
- Yanked dependency versions replaced. (ADR 097)

## [2.25.0] - 2026-12-24

### Added

- 34 more read tools accept a GitHub repository: pass its link as `project_id`. Covers files,
  commits, branches, pull requests, issues, commit and code checks, and the dependency
  audit. Read-only, one repository per call; other tools refuse a GitHub target.
  (ADR 096)
- When GitHub data is incomplete, the answer starts with a warning that says why.
  (ADR 096)

### Fixed

- `search_issues` no longer prints the issue number twice.
- `list_labels` no longer prints "issues: 0" when the count was not returned.

## [2.24.0] - 2026-12-23

### Added

- `diagnose_job`: why a failed job could not connect to a server over SSH or Ansible.
  Compares which runners reached which servers in the project's job logs, then
  recommends a runner tag, a retry, or the access to ask for. (ADR 095)
- `fix_job_runner`: opens a merge request pinning the job to a tag its logs prove.
  Never merges. (ADR 095)

## [2.23.0] - 2026-12-22

### Added

- The CI security audit and the CI email read variables set on groups, which every
  project below inherits, and list them as `group/*`. Groups the token cannot read
  are named as not checked. (ADR 080 addendum)

### Fixed

- Projects with more than 100 CI/CD variables are read in full. (ADR 080 addendum)

## [2.22.1] - 2026-12-22

### Changed

- The CI email shows credentials and unmasked variables under a heading per owning
  group, so each team finds its own rows. (ADR 080 addendum)

## [2.22.0] - 2026-12-22

### Added

- The AI adoption scan and report accept a GitHub repository link and read that
  repository from GitHub, with the same markers, levels and report as for GitLab.
  Private repositories need a read-only `GITHUB_TOKEN` in the environment; the
  token is never a tool argument. (ADR 094)
- `author` on both adoption tools limits commits and merge or pull requests to one
  person. (ADR 094)

## [2.21.1] - 2026-12-18

### Fixed

- Release builds no longer reuse compiled C objects across runner images, which
  carried newer glibc symbols into the Linux link. The 2.20.1 and 2.21.0 tags have
  no release binaries because of this; 2.21.1 ships both changes. (ADR 088 addendum)

## [2.21.0] - 2026-12-18

### Added

- Images and platform versions pinned to an exact patch are flagged when their
  supported line has a newer patch release: HIGH for Node.js and GitLab, whose patch
  releases are security releases, MEDIUM otherwise. A runtime security release is
  reported as soon as it ships, without waiting for an advisory feed. (ADR 093)

## [2.20.1] - 2026-12-17

### Fixed

- The Linux release binary runs on glibc 2.35 again (Debian 12, Ubuntu 22.04).
  Since 2.16.0 it required glibc 2.38; it is now built on the oldest supported
  Ubuntu, and the release fails if the requirement creeps up. (ADR 088 addendum)

## [2.20.0] - 2026-12-17

### Fixed

- Large repositories no longer hide lockfiles: past the tree-walk budget, the root
  and each top-level folder are walked separately, and repositories still too large
  are named in the coverage notes instead of being truncated silently. (ADR 092)

### Added

- `uv.lock` support (registry packages only).
- Direct dependencies declared in `build.gradle(.kts)` with literal versions.
- Group `*` also covers projects in personal namespaces.
- `fixtures/` and `testdata/` paths are skipped as test data.

## [2.19.0] - 2026-12-17

### Added

- `audit_dependencies` and the weekly dependency email now cover WordPress plugins, themes and core committed into a repository. They are found under `wp-content/` and `wp-includes/`, versioned from their own headers, and matched against WPVulnerability (keyless). Before this, vendored components were invisible to the audit: no lockfile, and no WordPress feed in OSV. `WPVULN_API_URL` points at a mirror. (ADR 091)

## [2.18.0] - 2026-12-17

### Added

- Headless `run` takes `--fail-on critical|high|medium|low` for
  `audit_dependencies`: exit 3 when a vulnerable package is at or above that
  severity, 0 when none is, the report printed either way. `--json` adds
  `fail_on` and `at_or_above` (the count). Unknown severities, other tools and
  `summary_only=true` are usage errors (exit 2); an unreadable report fails
  closed (exit 1) (ADR 090).

## [2.17.0] - 2026-12-14

### Fixed

- Activity tools no longer cut a busy developer's history at a fixed event count:
  events are filtered by date on the GitLab side, and output says when a window is
  still capped (counts are then a lower bound).
- Merge pushes (merge head commit or bulk branch sync) no longer count as
  commits in user, team, group and developer-comparison activity; they are
  counted as merges. One shared classifier replaces four separate rules.

### Added

- Team activity notes that commits exclude merges, and warns when fewer than
  three members were active, since shares are then dominated by one person
  (ADR 089).

## [2.16.0] - 2026-12-04

### Changed

- Outbound TLS (GitLab, OSV, endoflife.date) now uses rustls with the aws-lc-rs
  provider: hybrid post-quantum key exchange (X25519MLKEM768) where the server
  supports it, classical fallback otherwise, OS trust roots kept. native-tls and
  OpenSSL are no longer dependencies (ADR 088).

## [2.15.1] - 2026-12-03

### Changed

- Dependency audit: repositories are scanned through a bounded concurrent pool
  with results restored to target order, file downloads within a repository and
  advisory lookups run concurrently, and each phase logs its duration. Same
  report, much shorter runs on large groups (ADR 087).

## [2.15.0] - 2026-12-03

### Added

- Weekly emails mark dormant repositories (no activity for over a year) with
  "dormant · last change YYYY-MM" wherever a repository is named, and say how
  much of the open critical/high total they hold. They stay in every count:
  archive the retired ones, upgrade the ones still deployed (ADR 086).

## [2.14.1] - 2026-11-30

### Security

- url 2.5.8 → 2.5.9 (RUSTSEC-2026-0592: stack overflow in `Url::origin()` on
  nested `blob:` URLs). Lockfile only. Found by the new audit gate.

### Changed

- CI gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
  and `cargo deny check` (advisories, licences, duplicate versions, sources;
  policy in `deny.toml`) on dependency changes and weekly. The toolchain is pinned in
  `rust-toolchain.toml` (MSRV declared as `rust-version`); one mechanical
  `cargo fmt` commit (in `.git-blame-ignore-revs`) and all clippy warnings fixed,
  with no behaviour change (ADR 084).
- No Rust file over 1000 lines: large modules became directories (`mod.rs` +
  `fetch.rs` / `logic.rs` / `render.rs` + `tests.rs`), the server's tools one
  `#[tool_router]` file per area combined into one router, parameters one file
  per group. Pure move: public paths, tools (122) and behaviour unchanged; a
  hygiene test keeps the limit (ADR 085).

## [2.14.0] - 2026-11-30

### Added

- Snapshots carry `urgent_new` (new critical/high, or new live credentials;
  `null` on a baseline), so alert gates need not parse the subject (ADR 083
  addendum).

### Changed

- Retirement of never-rescanned repositories is one function with a typed
  reason, logs what it keeps on a failed lookup, and has an offline test;
  platform entry names have a single definition.

## [2.13.0] - 2026-11-30

### Fixed

- Weekly report: findings of archived (project or group), moved and deleted
  repositories are no longer carried forward as open; GitLab must confirm the
  state, any other answer keeps them (ADR 083).
- Weekly report: platform entries ("GitLab instance (host)", "GitLab runners (n)")
  are judged fixed after a rename or upgrade instead of carrying forever.
- End of life: a cycle that still receives backports after its end-of-life date
  is no longer described as "no security fixes since"; on the latest backport it
  is MEDIUM, behind it HIGH (patch-level products only).

## [2.12.1] - 2026-11-12

### Security

- rmcp 3.7.0 → 3.9.0 (RUSTSEC-2026-0462: unbounded response body buffering in
  Streamable HTTP clients) and rustix 1.1.5 → 1.1.6 (RUSTSEC-2026-0486, unsound
  xattr functions). Lockfile only; no API change (ADR 069 addendum).

## [2.12.0] - 2026-11-12

### Changed

- Fewer false positives in CI secret checks (ADR 082). Front-end build variables
  (`NUXT_PUBLIC_`, `NEXT_PUBLIC_`, `VITE_`, `REACT_APP_` and similar) are public by
  design and no longer reported, unless the name says SECRET, PRIVATE or PASSWORD.
  An access key ID in a CI file, and a test service-container password with a
  trivial value, are skipped with their reason instead of reported as MEDIUM.
- The skip line in `audit_ci_security` now covers CI-file values as well as
  variables.

## [2.11.1] - 2026-11-12

### Fixed

- A build secret mount (`--secret id=name,env=VAR` or `id=name,src=path`) names
  where the build reads a secret from and is no longer reported as a literal
  (ADR 081 addendum).

## [2.11.0] - 2026-11-12

### Added

- Each CI-file finding carries what its value suggests, without showing it: a known
  credential format (near-certain), a random-looking value, or a trivial one (a
  default word, a repeated or sequential run, a short number, the key's own name).
  Trivial values are MEDIUM and not counted as live. Shown in `audit_ci_security`,
  `audit_dependencies` and the CI email (ADR 081).

## [2.10.0] - 2026-11-12

### Added

- The CI-literal email also lists secret CI/CD variables that are not masked,
  grouped by value (one token stored in many projects is one row), with whether
  each copy is protected. Repositories whose variables the token cannot read are
  named as not checked (ADR 080).

### Changed

- The unmasked-variable check looks at the value without keeping it: empty values,
  references to other variables, booleans and paths are not secrets; multi-line or
  PEM-armoured values are key material (HIGH, file type); JSON such as
  `DOCKER_AUTH_CONFIG` is reported as unmaskable. Bucket, endpoint, region and host
  names, public keys and values holding only public SSH keys are not secrets.
  Unprotected variables say so (ADR 080).
- More values recognised as not secrets, in CI files and variables alike:
  references to a secret store (GCP `--set-secrets KEY=name:latest`,
  `projects/…/secrets/…`, AWS Secrets Manager / SSM ARNs, Vault paths, 1Password
  `op://`), public certificates, email addresses, hostnames and IPs, URLs with no
  credentials or token-length segment (webhooks still count), and `<placeholder`
  text cut at its first space. For variables the name's last word decides:
  `REGISTRY_TOKEN_USER`, `API_TOKEN_TTL`, `SIGNING_KEY_PATH` describe a secret,
  `DB_USER_PASSWORD` holds one (ADR 080).
- `audit_ci_security` names every secret-named variable it did not report and why
  ("reference to another variable", "empty", "names a location"…), so each skip can
  be checked without seeing the value; its footer says values are inspected, never
  kept or reported.
- `audit_ci_security` accepts the same `group_path` as `audit_dependencies`:
  several groups (`a,b`), or `*` for every top-level group with `-name` exclusions.

### Fixed

- Access key IDs, public and publishable keys and client IDs are identifiers, not
  secrets: written into a CI file they are MEDIUM and not counted as live; unmasked
  as CI variables they are not reported (ADR 077 addendum).
- A password equal to a database service container's password in the same CI file
  is the job's connection to that test database: MEDIUM, like the container's own.

## [2.9.0] - 2026-11-11

### Changed

- Credentials written into CI files are a separate email, no longer part of the
  dependency email: `--ci-out`, `--ci-previous` and `--ci-snapshot-out` on
  `--dependency-audit`, with their own snapshot and subject (`CI credentials — …:
  baseline | N new live | nothing new live · N live`). A previous dependency
  snapshot that still holds them does not report them as fixed (ADR 079).

## [2.8.0] - 2026-11-11

### Added

- Credentials written into CI files are grouped by value: the weekly email lists
  each distinct credential once, with every place it is written and whether any copy
  is live, so a value copied into several repositories is one rotation. The
  `audit_dependencies` table numbers rows so copies share a number. Copies are
  matched with a per-process random hash key that is never stored (ADR 078).
- A CI credential that disappears is reported as "no longer in the file — rotate it
  if that has not been done", not as fixed: git history keeps the value.

## [2.7.2] - 2026-11-11

### Fixed

- Release builds: the Intel macOS binary is cross-compiled on the current macOS
  runner. The previous runner image was retired, which left 2.7.0 and 2.7.1 without
  published binaries; 2.7.2 carries their changes (ADR 071 addendum).

## [2.7.1] - 2026-11-11

### Fixed

- CI-file literal check: an escaped reference inside an `echo`, `key: value` in
  prose, key-file paths and values under three characters are no longer reported;
  database service-container passwords are reported as MEDIUM (ADR 077 addendum).

## [2.7.0] - 2026-11-11

### Added

- **Secrets written into CI files** (ADR 077). `audit_ci_security` now reads the
  root CI file and its local includes for literal credentials: secret-named
  assignments, auth headers, `--password`-style flags, `user:password@` URLs and
  well-known key formats; commented-out ones count, one level lower. References
  (`$NAME`, `Bearer $TOKEN`), placeholders and paths are not reported. Values are
  never shown — file, line, key and length only.
- The same check runs in `audit_dependencies` and the weekly email: each credential
  is an item tracked as new / fixed / open; a live one is urgent, so it trips
  mid-week alerts.

## [2.6.0] - 2026-11-11

### Added

- **Headless mode** (ADR 076): `gl-mcp tools [--json]` and
  `gl-mcp run <tool> [key=value ...] [--args JSON|-] [--json] [--timeout 5m]` call
  any tool once from the command line, through the real server and MCP protocol
  in-process — same gating (`GITLAB_READ_ONLY`, `DISABLED_TOOLS`,
  `GITLAB_TOOLSET`), no per-tool wiring. Arguments are typed by each tool's schema;
  unknown or missing keys are refused with the valid ones listed. `--json` prints
  `{tool, args, ok, text}`. Exit codes 0 / 1 (tool error) / 2 (usage).

## [2.5.0] - 2026-11-04

### Added

- **`commit_files`** (write): several files created, updated or deleted in one
  commit on a feature branch, optional MR; a commit touching `.gitlab-ci.yml` comes
  back with the new branch's CI Lint verdict (ADR 075).
- **`lint_ci_config`**: CI Lint for a ref, or for YAML before it is committed.
- **`list_runners`**: instance-wide runner inventory — version per runner machine
  and its lag behind the instance (older major flagged unsupported), state,
  platform, last contact, tags, scope, optional 30-day job counts.
- **AI spend in the adoption report**: `AI-Cost` / `AI-Tokens` commit trailers
  (claude-token-trailers convention) are summed per repository into an "AI Spend"
  section, shown only when present.

### Fixed

- `create_merge_request` no longer reports "0 files" right after creation: diff
  stats come from the compare endpoint.
- `update_pipeline_schedule` no longer heads its answer with a count that read as
  the project's total.

## [2.4.0] - 2026-10-29

### Added

- **`group_path = "*"` audits every top-level group the token can see**, with
  `-name` exclusions (`"*,-sandbox"`), in `audit_dependencies` and
  `--dependency-audit`. The scope label stays stable as groups are added, so a new
  group's findings read as new instead of restarting the weekly baseline
  (ADR 074).
- Email subjects and titles use a short name: the group, "first + N groups", or the
  instance host for `*`.

### Fixed

- "error sending request for url" (DNS, refused connection, VPN-only host while the
  VPN is off) is no longer reported to error tracking: the request never left the
  caller's machine.
- HTTP errors lead with their root cause (DNS failure, refused connection,
  timeout, TLS) instead of reqwest's bare "error sending request for url", so the
  reason survives log truncation.

## [2.3.1] - 2026-10-27

### Fixed

- `create_pipeline`: GitLab 18's refusal for rules that leave no job ("The resulting
  pipeline would have been empty…") was explained as an invalid configuration. It
  now reads as a rules mismatch, and the JSON envelope is reduced to its text
  (ADR 073 addendum).

## [2.3.0] - 2026-10-26

### Added

- **`create_pipeline`** (write tool): start a pipeline on a branch or tag with
  optional pipeline variables. Values are never echoed back. A pipeline GitLab
  refuses to create is explained: rules that leave no job, an invalid
  configuration, or a missing ref (ADR 073).
- **`get_pipeline` explains a pipeline that failed with zero jobs.** It shows
  `yaml_errors`, then GraphQL `failureReason`, then, for a configuration error, CI
  Lint run against the pipeline's own commit, naming the offending keys.

### Fixed

- **The runner check no longer reports an unrunnable job as queued.** The project
  runner list omits `tag_list` and `run_untagged`, and a missing `run_untagged` was
  taken as `true`. Both are now read from each runner's own record. When that record
  is not readable, the verdict is "cannot tell" instead of a guess. Paused runners
  no longer count as able to take jobs.

## [2.2.1] - 2026-10-26

### Changed

- Runner end-of-life findings are grouped per release line, one row naming the
  runners on it, instead of one row per runner.
- End-of-life fixes recommend the newest supported LTS line when the product marks
  LTS lines, not a short-lived current or innovation release.

### Fixed

- Empty projects are no longer counted as failed repository scans, and the coverage
  note no longer attributes unscanned repositories to `max_projects` (ADR 072
  addendum).

## [2.2.0] - 2026-10-26

### Added

- **Infrastructure end of life in `audit_dependencies` and the weekly email.**
  - Covers base images in Dockerfiles (with `ARG` defaults), compose,
    `.gitlab-ci.yml`, Kubernetes YAML and Helm values.
  - Covers Kubernetes and managed-database versions in Terraform.
  - Everything is checked against endoflife.date: past end of life → HIGH, within
    90 days → MEDIUM, unpinned → LOW.
  - Terraform providers from `.terraform.lock.hcl` are matched in OSV as Go modules.
  - **The GitLab instance checks itself.** It is flagged when its minor version is
    end of life or behind its latest patch release (GitLab patch releases carry
    security fixes). Runner versions are checked too where the token may list them.
  - Only public product names are sent to endoflife.date. `ENDOFLIFE_API_URL` points
    at a mirror (ADR 072).
- `group_path` accepts several comma-separated groups, producing one report.

### Fixed

- The weekly email uses `background-color` instead of the `background` shorthand.
  Gmail strips the shorthand, which left severity badges as white text on white.

## [2.1.1] - 2026-10-26

### Added

- Releases publish `SHA256SUMS` and a signed build-provenance attestation for every
  binary. Consumers that sync releases into another system can verify them with
  `gh attestation verify` (ADR 071).

### Fixed

- Composer branch aliases (`12.x-dev`, `1.x-dev`) are counted as unversioned instead
  of being matched against OSV as versions. That match reported CRITICAL advisories
  for branch names (ADR 066 addendum).

## [2.1.0] - 2026-10-26

### Changed

- **npm findings are classified runtime, build tooling or dev by reachability**,
  not by the lockfile's `dev` flag. That flag is missing in yarn v1 and older pnpm
  locks, and wrong when webpack, babel or vite sit under `dependencies`.
  - Packages reached only through build tools are labelled "· build", weigh a
    quarter in the weekly ranking, and no longer count as runtime critical/high.
  - Packages a runtime dependency can reach stay runtime.
  - Covers package-lock v1–v3, yarn v1 and berry, and pnpm v5–v9. yarn and
    package-lock v1 read their roots from the `package.json` beside them (ADR 070).

## [2.0.0] - 2026-10-23

### Security

- **HTTP transport binds loopback by default and requires a bearer token anywhere
  else.**
  - `--transport http` used to listen on `0.0.0.0` without authentication, and every
    tool ran with the server's GitLab token.
  - It now binds `127.0.0.1` unless `--host` says otherwise.
  - Any other address requires `GL_MCP_HTTP_TOKEN` (24+ characters). Clients send
    `Authorization: Bearer <token>`. Without the token the server refuses to start.
  - `GL_MCP_ALLOWED_HOSTS` can restrict accepted `Host` values (ADR 069).
- **rmcp 0.11 → 3.7.** This fixes DNS rebinding and unauthenticated session-table
  growth in the HTTP server, plus three client-side advisories that did not apply.
- Lockfile refreshed within semver: openssl 0.10.81, rustls 0.23.46, rustls-webpki
  0.103.16, quinn-proto 0.11.19 and rand 0.8.8 clear their open advisories.

### Changed (breaking)

- HTTP deployments must pass `--host` and set `GL_MCP_HTTP_TOKEN` to stay reachable
  off loopback. The Dockerfile and compose file now do this. Stdio is unchanged.
- Tool input schemas use `type: [T, "null"]` for optional fields instead of
  `nullable: true`, and no longer carry a `title`. Names, descriptions and required
  fields are unchanged.

### Fixed

- Read-only mode, `GITLAB_TOOLSET` and `DISABLED_TOOLS` keep hiding tools on rmcp 3,
  whose handler macro would otherwise route through an unpruned router.

## [1.17.0] - 2026-10-23

### Added

- **`--dependency-audit GROUP` CLI**: the weekly dependency-vulnerability email for
  scheduled jobs, built on the same audit as `audit_dependencies`.
  - It reports what is new and what got fixed since the previous snapshot
    (`--previous`), and how many weeks each finding has been open.
  - It ranks repositories to fix first by exposure, and lists coverage gaps.
  - The body stays under Gmail's clipping limit. `--full-out` writes the complete
    list for the attachment.
  - `--snapshot-out` writes next week's snapshot, including the subject line.
  - A repository that fails to scan is carried over, never counted as fixed
    (ADR 068).

### Changed

- Upgrade targets cover partial fixes. When some advisories against a package have
  no fix, the row still names the version that resolves the rest, for example
  `→ 0.45.0 (1 advisory has no fix yet)`. Previously it said "no fix for every
  advisory yet".

## [1.16.0] - 2026-10-23

### Changed

- **`audit_dependencies` reports one row per vulnerable package**, not one per
  advisory. Each row shows:
  - the worst severity;
  - the advisory count with CVE ids;
  - the lowest version that fixes every advisory, flagged when it is a major
    upgrade;
  - whether any lockfile pins the package as a runtime dependency.

  Runtime packages sort ahead of dev-only ones at the same severity. Advisories that
  describe one issue under several ids (GHSA, GO-, RUSTSEC-) are merged into one.
- **Go is read from `go.mod`**, with `replace` directives applied. `go.sum` is
  skipped in a directory that has a `go.mod`. It lists every version ever seen in
  the module graph, which inflated findings with versions the build does not use.

### Added

- Swift `Package.resolved` (v1–v3, OSV `SwiftURL` ecosystem) and Gradle version
  catalogs (`libs.versions.toml`, direct dependencies only).
- `audit_dependencies` parameters:
  - `min_severity` filters the table while totals still count everything.
  - `summary_only` returns a one-line sweep with the five packages to fix first.
- Coverage notes for catalogs (direct dependencies only) and for dependencies pinned
  to a branch, commit or range (ADR 067).

## [1.15.0] - 2026-10-23

### Added

- **`audit_dependencies`**: known vulnerabilities in pinned dependencies, for one
  project or a whole group. Lockfiles are read over the API, with no clone:
  `Cargo.lock`, `package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `composer.lock`,
  `go.sum`, `poetry.lock`, `Pipfile.lock`, `requirements*.txt`, `Gemfile.lock` and
  `gradle.lockfile`. Every pinned public package is matched against OSV.dev, which
  aggregates GitHub, RustSec, Go, PyPA and other advisory feeds.
  - The report gives each finding's severity, CVE alias, fixed version, and every
    place it is pinned, most severe first.
  - A coverage section lists repos with no lockfile, lockfiles that cannot be audited
    (CocoaPods has no feed), capped monorepos, and skipped internal dependencies.
  - Internal packages are never sent out: those resolved from the GitLab host itself,
    a git URL or a local path.
  - An unreachable OSV fails the tool rather than reporting a clean result
    (ADR 066).
- **`get_vulnerability`**: one advisory by id (CVE, GHSA, RUSTSEC, GO, PYSEC), with
  severity, aliases, affected packages, fixed versions and references.
- **`OSV_API_URL`** points the audit at an OSV mirror.

## [1.14.1] - 2026-10-23

### Security

- `webpki-roots` 1.0.11: the compiled-in trust store no longer contains the root whose
  intermediate keys were generated weak (065).

## [1.14.0] - 2026-10-19

### Fixed

- **AI-commit detection no longer counts human pairings.** A commit used to count as
  AI-assisted if it had any co-author trailer and "AI" anywhere in the message. MR
  descriptions counted any co-author trailer at all. Attribution is now decided per
  trailer line: by the tool's email domain, or by an unambiguous tool name. Names that
  are also people's names (Claude, Devin, Cline) need the tool's domain or, for Claude,
  a model word (ADR 064).

### Added

- **More coding agents recognised.** Trailers from Codex, OpenHands, Aider, Gemini,
  Windsurf, Kilo Code, Roo Code, opencode and Devin are now recognised, as are config
  markers `.kilocode/`, `.roo/`, `.roomodes`, `opencode.json`, `.opencode/` and
  `.openhands/`.
- **Unreviewed AI changes.** AI-marked MRs merged with no reviewer, or by their own
  author, are reported per repo, as an organisation recommendation, and as a
  practice-check row. The scan makes no extra requests for this.
- **The methodology names what a repository scan cannot see:** prompts, chat or IDE
  use that never reaches a commit, and per-person usage outside git.

## [1.13.1] - 2026-10-14

### Added

- **The AI-adoption report has a Practice checks section.** It appears in both the
  markdown and the HTML report, and scores the scanned repos against five published
  Claude Code practices that a scan can verify:
  - CLAUDE.md within 200 lines;
  - CLAUDE.md more than a stub;
  - procedures in skills;
  - team setup committed to the repo;
  - no credential in a committed `.mcp.json`.

  Each row shows how many applicable repos follow the practice and names up to five
  that don't. The section cites its source and adds no requests (ADR 063).

## [1.13.0] - 2026-10-14

### Added

- **`get_blame`**: who last changed each line of a file, with commit, date, author and
  subject. It works over the API, so an agent can answer "why is this line like this"
  without cloning. It reads a line window (start alone gives 100 lines), rolls up
  lines per author, and caps output at 300 lines with a note (ADR 062).
- **`get_merge_base`**: the common ancestor of two or more refs, as a starting point
  for `compare_branches`. Fewer than two refs is a user error.

## [1.12.3] - 2026-10-14

### Changed

- **The AI-adoption report judges CLAUDE.md length in lines.** A file over 200 lines
  is flagged, per Anthropic's guidance that CLAUDE.md loads on every request. The
  previous 15 KB threshold let through files of roughly 300 or more lines. Bytes
  remain the fallback when the content cannot be read (ADR 061).
- **The no-config advice asks for a short CLAUDE.md** that says what the repo is and
  lists its gotchas, not a generic org template.

### Added

- **The adoption report flags a credential committed in `.mcp.json`** when a server's
  `env` or `headers` holds a literal instead of a `${VAR}` reference. It is reported
  as a risk and leads the recommendations. Only presence is reported, never the value.

## [1.12.2] - 2026-10-14

### Fixed

- **An unreachable GitLab is an error, not an empty result.** `get_team_activity`,
  `get_team_timezone`, `compare_developers`, `get_org_mr_dashboard`,
  `get_cross_instance_dashboard`, `generate_team_report`, `audit_ci_security`,
  `sweep_spec_audit` and `generate_sweep_report` used to answer an outage with "no
  users", tables of zeros, or an all-clear audit. They now fail when every lookup
  fails, and say how many failed when only some did. "Not found" answers are still
  treated as empty (ADR 060).
- **`audit_ci_security` names the projects whose CI variables could not be read**
  (listing them needs Maintainer), instead of counting them as clean.
- **Token redaction in job logs works again.** A stray control character in the token
  pattern meant it matched nothing.
- **`sweep_spec_audit` and `generate_sweep_report` reject an empty target list** as a
  user error, instead of reporting on nothing.
- **The HTML escaper also escapes `'`.** This is hardening; no current template quotes
  attributes with `'`.

### Internal

- End-to-end tests over the MCP protocol with GitLab unreachable: every tool must
  answer, without panicking or hanging, and without reporting success.
- A contract snapshot of the tool surface: names, descriptions and input schemas.
- Property-based tests (proptest) for escaping, truncation, base64, redaction,
  scoring and file analysis.
- Golden snapshots for the renderers of 28 read tools, now split from their fetches.
- A source-hygiene test that rejects control characters.
- Line coverage rose from 39% to above 60%.

## [1.12.1] - 2026-10-02

### Fixed

- **`search_code` group sweeps** state scope and finding separately
  (`N repos searched, M match(es) in K repo(s)`); `0 matches in 0 of 104
  repos searched` read as no search at all (ADR 059).
- **`list_projects`** marks a page as long as its cap as a first page and says
  how to see more, instead of presenting it as the whole list (ADR 059).

## [1.12.0] - 2026-09-28

### Added
- **Access-token lifecycle.** `list_project_access_tokens` shows role, scopes, expiry and last use, flags active tokens expiring within 7 days, and returns metadata only. `revoke_project_access_token` requires the token's exact name (`confirm_name`), so a mistyped id cannot revoke a neighbouring token. See ADR 057.
- **Pipeline-schedule lifecycle.** `list_pipeline_schedules`, `update_pipeline_schedule`, `delete_pipeline_schedule`, `set_pipeline_schedule_variable` (upsert; the value is never echoed) and `delete_pipeline_schedule_variable`. Updates validate a new ref and cron exactly as creation does. The list marks schedules that will not run despite showing a next-run time, because their owner is blocked, deactivated or missing.
- **`get_pipeline` explains pending jobs.** When a job is pending, one extra call checks the project's runners, and each pending job is labelled as queued, no runner attached, all runners offline, or no tag match. If the runner list cannot be read (it needs Maintainer), the check says so rather than reporting "no runners".

### Fixed
- **`search_code` no longer prints binary garbage.** Hits in images and other binary files are listed by path with the preview omitted, and lockfile hits are listed after source hits. Every hit is still reported. See ADR 058.
- **`list_commits` `summary_only` includes the date** (`sha|date|author|title`), so a scan no longer needs a second call per commit to place it in time.
- **`get_tree` says when it stopped at `per_page`**, instead of presenting a truncated listing as the whole directory.

### Internal
- `search_code` passing `ref_name` through to GitLab is now covered by a test.
- Test modules sit at the end of their files (`items_after_test_module`).
- `writeln!` replaces `write!(…"\n")` (83 sites); report output is unchanged, pinned by the golden masters.

## [1.11.1] - 2026-09-25

### Changed
- **Caller errors are now tool errors.** Nineteen tools returned validation failures as successful text (`**Error:** …`), so clients saw `isError: false`. They now return a typed user-input error, reported with `isError: true` and kept out of Sentry.

### Fixed
- **Seven lint rules never fired.** Their patterns used lookaround syntax the `regex` crate rejects, and the loader dropped the compile error. The patterns are rewritten, invalid patterns are logged, and a test fails the build if any rule file does not parse or any pattern does not compile.
- **File contents are decoded with the `base64` crate.** A hand-rolled decoder cut a file off at the first bad character and scored the rest as if it were the whole file. Malformed content is now an error.
- **`analyze_file` and `analyze_project` grade a file identically.** The two score calculations had drifted: a double length penalty, and an off-by-one on the last function. Both now use one computation.
- **The ticket-reference rate in reports matches commit validation.** The report accepted any capital letters (`A-1`, `UTF-8`).
- **Swift initializers are counted as functions.** `init(` was never matched.
- **HTML reports escape branch names, display names, project names, language names and SHAs.** Git allows `<` and `>` in branch names.
- **Medians are correct for an even number of values.** Two reports used the upper middle element.
- **The same branch-naming typo is listed once** in the developer report, instead of once per non-adjacent commit.
- **Long non-ASCII file paths no longer panic the project report.** A byte-offset slice could land inside a multi-byte character.
- **Float sorts use `total_cmp`.** Two sorts would panic on NaN.

### Internal
- Report renderers are pure functions split into sections and pinned by golden-master snapshots (`tests/golden/`; regenerate with `UPDATE_GOLDEN=1`). See ADR 056.
- CI test failures now fail the build; previously the test step ended in `|| true`.
- Optional API fetches log failures (`or_default_logged`) instead of silently defaulting to empty data.
- `Grade`, `RuleSeverity` and security `Severity` are enums. Regexes are compiled once. `write!` replaces `push_str(&format!(..))`. `tokio::fs` replaces blocking `std::fs` in async code. The binary uses the library crate instead of recompiling every module.

## [1.11.0] - 2026-09-11

### Added
- **`audit_ci_security` — configuration-level exposure audit** for a project or a whole group. Four detectors, each derived from a failure that actually happened rather than from a checklist: secret-shaped CI variables that are neither masked nor file-type (nothing would stop a job from writing them to its log in cleartext); debug tracing left enabled, which prints every variable including masked ones; floating image tags, where a rebuild changes the build environment with no diff and no warning; and unpinned remote artifacts downloaded and executed inside CI, where registry and secret-store credentials are in scope. **Reports variable names and locations only — values are never read or returned**, because a scanner that prints the credentials it finds has reproduced the bug it hunts. Key-material variables are detected separately and told to become file-type: masking cannot apply to them, and recommending it yields a failed API call and a reader who concludes the finding was noise. Every report states the blind spot: this can tell that nothing would prevent an exposure, never that one occurred. See ADR 055.
- **`offset` and `full_sweep` on `search_code` group sweeps.** The 60-repo cap printed a warning but offered no way to reach the rest — no offset, no cursor, no opt-in full pass. A sweep that cannot be completed is the worst shape this server takes: "no matches" over an unstated subset reads as proof of absence, which is the exact claim a sweep is run to establish. The response now states the window covered and prints the literal next invocation when repos remain, and an offset past the end is reported instead of returning an empty, successful-looking result.

## [1.10.0] - 2026-09-02

### Added
- **`get_file_content` can read part of a file.** `start_line`/`end_line` return one window, and `pattern` returns only the lines matching a case-insensitive regex across the whole file. Both report the file's **true** line count, and a window keeps its original line numbers so it can be quoted without re-fetching — which is what makes a line number from `search_code` directly usable instead of pulling the entire file. A `start_line` past the end of the file is an error rather than an empty success; an `end_line` past it clamps. See ADR 054.

### Fixed
- **The large-response warning no longer recommends parameters the tool does not have.** It was emitted by the shared wrapper for all 106 tools and always suggested `summary_only=true`, but only 19 parameter structs have it — so on ~87 tools the server recommended a parameter it does not accept, and following the advice produced a no-op or an error. The hint is now derived from the tool's own `JsonSchema`, naming only levers that exist, ordered by effect; a tool with no lever says so instead of inventing one. Derived rather than listed on purpose: a table kept beside the structs drifts back into the same bug.

## [1.9.1] - 2026-09-01

### Fixed
- **`list_commits` now accepts `ref_name` as an alias for `branch`.** The two sibling code-search/pipeline tools and the GitLab API all name this `ref_name`, and `list_commits` maps `branch` onto GitLab's `ref_name` internally — but a caller who passed `ref_name` to `list_commits` had it silently dropped by deserialization, and the call fell back to the default branch, returning a plausible commit list with no error. A branch audit built on that reached a confident wrong conclusion. `branch` now carries `#[serde(alias = "ref_name")]`; the canonical name and internal behaviour are unchanged, and a deserialization test guards it. See ADR 053.

## [1.9.0] - 2026-08-25

### Changed
- **BREAKING (`create_deploy_token`): the token value is no longer returned by default.** It now follows the same delivery contract as `create_project_access_token` — pass `store_as_ci_variable` to have the value written into a masked CI/CD variable with only metadata returned, or `reveal_token: true` to receive it in the response. Two tools minting credentials in the same file disagreed about whether a secret may be written to a logged channel, and the unsafe one was the older, more-used path. Callers relying on the value must now pass `reveal_token: true`. See ADR 052.

### Added
- **`list_project_runners` — tells four identical-looking failures apart.** A job no runner can accept renders as `pending (0s)`, byte-identical to a job in a busy queue. The verdict now distinguishes *no runners attached*, *all offline*, *no tag match* and *genuinely queued* — four different fixes. Eligibility requires all of a job's tags on a single runner (not spread across two), and an untagged job requires a runner that accepts untagged work.
- **`update_project`** — CI runner toggles (`shared_runners_enabled`, `group_runners_enabled`), default branch, visibility, merge method, description. Without it, a project created through this server could not be made able to run a pipeline at all.
- **`create_project` warns when no runner is attached**, at the moment that is cheapest to fix. Creating a project, adding CI config, a variable and a schedule, and having the result silently never execute, was a poor end to an otherwise complete automation.

### Internal
- Credential delivery is now a type (`CredentialDelivery`) rather than a documented convention: in the stored arm the secret is not in scope for the response builder, so it cannot be leaked by a later edit, and a test asserts the rendered response contains neither the value nor its prefix. Route selection, key-shape validation and rollback-on-failure are shared by both credential tools.

## [1.8.0] - 2026-08-25

### Added
- **`create_project_access_token` — the credential that can actually push.** Deploy tokens have no `write_repository` scope, so any workflow automating up to a push broke to the UI at exactly the step that mattered. **The value is not returned by default:** output from an MCP server lands in a model's context and in the conversation transcript, both retained and logged, so a credential that arrives there is disclosed from that moment. The caller instead names a CI/CD variable (`store_as_ci_variable`) and the token is written there masked with only metadata coming back — or passes `reveal_token: true` and is told in the response that it is now disclosed. Choosing neither is refused *before* creation, since a token nobody can reach is litter. If the variable write fails the token is **revoked** rather than orphaned; if revocation also fails, the response says so and names the id. See ADR 051.
- **`create_pipeline_schedule` + `play_pipeline_schedule`.** GitLab accepts a schedule pointing at a nonexistent ref, returns success, shows it in the UI, and then never fires it — a green result nobody investigates. The ref is now resolved first (via the commits endpoint, so branches, tags and SHAs are all covered) and an unresolvable one is refused. `play` runs a schedule immediately, so a new one can be proven once instead of waiting an interval to learn it was misconfigured.

### Fixed
- **`search_code` no longer reports an absence it did not establish.** The parameter description advertised "regex supported"; GitLab search is term/substring matching, so `foo|bar` was matched literally and returned nothing. The failure direction is the damaging one — a zero-result sweep reads as "this string appears nowhere in the group", which is the exact claim such sweeps exist to make. The query still runs verbatim first (a literal `a|b` may be the text being sought, and a query that works is never second-guessed); only when it returns nothing *and* looks like alternation is it split, each alternative searched, and the substitution stated in the output. The description now says what the search actually does.

## [1.7.2] - 2026-08-19

### Security
- **Job logs are now redacted.** `get_pipeline` renders trigger variables default-deny, but a CI job running under `set -x` echoes the same payload into its trace — served by a different endpoint that never saw that rule. The gap is structural: a value shown as `<redacted>` by `get_pipeline` can be read in full from the log of a job on that pipeline, and a payload echo is exactly what puts key and certificate bodies there. `redact_log` now runs on every trace fetch, before the text is used for anything (the root-cause signature becomes a visible cluster label, so it has to be clean too): PEM blocks, secret-ish assignments, bare token shapes, then any long base64 run — the last catches key material whose field name gave nothing away (`*_CRT`, `payload`, an array element). `CRT`/`PEM` added to the secret-ish key list. **Short values are deliberately left visible**: a credential is not six characters long, and blanking them erases the evidence for the commonest CI fault of all — the variable was never set. See ADR 050.

### Fixed
- **Median duration was permanently `n/a`.** `GET /projects/:id/pipelines` returns `created_at` and `updated_at` — no `finished_at`, no `duration`. Aggregates are built from that listing, so the timing sample was always empty and the median printed `n/a` on every run regardless of input. ADR 048's claim that wall clock is something "every pipeline has" holds for the pipeline object and not for the list response, which is all the aggregate sees. `pipeline_end_ts` now falls back to `updated_at` for pipelines in a terminal state, and refuses it for running ones, where it is a heartbeat rather than a completion.
- **`error: <code>` was not classified.** ADR 049's status-code triage required a status word beside the number, but the word list omitted `error` and allowed only four characters of separation — so `curl: (22) The requested URL returned error: 422`, the commonest form in a shell pipeline, fell through to `unknown` on the first live run after shipping.

## [1.7.1] - 2026-08-18

### Added
- **`source` filter on `list_pipelines`.** ADR 048 established that child pipelines (`source=pipeline`) must not be counted as independent runs, but no tool let a caller act on that — the correction lived inside `analyze_pipeline_failures` and nowhere else. Child pipelines can now be excluded or selected deliberately, and the applied filter is echoed in the response header so a filtered count is never mistaken for a total. See ADR 049.
- **`pattern` search on `get_job_log`.** A case-insensitive regex that scans the **whole** log and returns only matching lines, numbered, capped at `tail` matches and keeping the last ones. Previously, an error above the tail window could only be reached by paying for a larger tail — thousands of lines to read one. The response reports matches against total lines, so a truncated result cannot look complete; an invalid regex is reported as such rather than surfacing as a tool error.

### Fixed
- **Status-code markers could never fire.** `failure_class` listed `502`/`503`/`504` as transient markers tested against the cluster signature — but signatures come from `normalize_signature`, which masks runs of two or more digits so identical faults cluster together. The codes were erased before they were tested, leaving the markers inert except on the short-signature fallback path. Status codes are now read from the log itself and triaged: 408/425/429/500/502/503/504 transient, 400/401/403/404/405/409/422 config. A bare three-digit number is not accepted as evidence — a code counts only beside a status word or with its canonical reason phrase, so "took 403 ms" is not read as a permission error. State-drift checks still run first, so a delete that 404s remains reconciliation rather than misconfiguration. See ADR 049.

## [1.7.0] - 2026-07-30

### Added
- **Downstream pipeline tracing in `get_pipeline`.** A provisioning run spans several projects via bridge jobs, and in a live sample **a large share of runs** were `source=pipeline` children analyzed in isolation — a failure two hops down showed only as a red parent. `get_pipeline` now lists bridge jobs with each downstream pipeline's id, status and URL, and explicitly flags a bridge that spawned **no** downstream (the trigger itself failed — otherwise invisible). Uses `trigger_jobs` (superseded `bridges` in GitLab 19.2) with a `bridges` fallback for older instances. See ADR 048.
- **Wall-clock and queue timing.** GitLab's `duration` counts job execution only: one observed run showed well over an hour of elapsed time for a handful of seconds of execution — and bridge pipelines report a *null* duration, so aggregate timing had no sample. `get_pipeline` now shows created→finished plus `queued_duration`, and flags runs that spent an order of magnitude longer waiting than executing (runner starvation). `analyze_pipeline_failures` medians on wall clock, which every pipeline has.

### Changed
- **`state` is now a distinct failure class from `config`.** Create → `400 already exists` and delete → `404 not found` were both bucketed as config. They share "do not retry" but nothing else: config is *edited*, drift is *reconciled* (import, state rm, delete ordering) — and in practice the two shapes are halves of one loop, where a partial destroy leaves an orphan the next apply collides with. Classification now reads the **whole log**, not just the cluster signature, because the decisive evidence sits below the `Error:` header. Retry guidance names the reconciliation actions. See ADR 048.

## [1.6.1] - 2026-07-30

### Fixed
- **`analyze_pipeline_failures` classifier calibrated against real failures.** Its first live run exposed three defects invisible to synthetic tests: (a) **most clusters fell to `unknown`** because the config markers matched `"missing required"` but not a bare `"Missing …"`, and `"undefined"` but not `"undeclared"` — real provider/Terraform config errors went unrecognized; (b) one cluster rendered as **`error: …`** because the volatile-value masker ate a mostly-numeric message whole; (c) **median duration printed `0s`** when bridge/child pipelines report null durations and the sample was empty. Now: config markers broadened, the masker keeps the original text when masking would leave almost no words, and an absent duration sample reports `n/a` instead of a fabricated `0s`. Recurring secret-store folder errors deliberately stay `unknown` — undeterminable from the log line, and the tool refuses to guess. See ADR 047.

## [1.6.0] - 2026-07-30

### Added
- **`analyze_pipeline_failures`** — pipeline health + root-cause clustering for a project or a whole group. Where infra is provisioned by API-triggered pipelines, a red pipeline is a *customer resource that failed to provision*, but two populations were being conflated: a shared CI-template repo can show every recent run failed while production is healthy, because those are all `merge_request_event`/`push` runs. The tool **splits by source** (`trigger|api|schedule|pipeline|web|external` = production signal; `push|merge_request_event` = dev CI, excluded from the success rate, with the full source mix printed so the split is auditable), reports success rate and median duration, then **clusters recent automated failures by root cause** from their job logs — preferring the first specific error over the generic `ERROR: Job failed: exit code N` trailer, and normalizing UUIDs/hashes/numbers so repeats of one fault group together. Each cluster is triaged **transient** (retry likely works), **config/state** (the same run will fail identically), or **unknown** — conservatively, so anything unrecognized is never advertised as retryable, plus a warning against blind retries of plans containing destroys. See ADR 046.
- **Trigger variables in `get_pipeline`, default-deny redacted.** For trigger/API pipelines these are often the only link from a CI failure back to the business object it was acting on. Values render only when the key is not secret-ish **and** identifier-shaped **and** the value is short and plain; everything else shows `<redacted>`. Key names are always listed. The secret-ish check runs first, so `..._CLIENT_ID` is denied despite ending in `_ID`. Needs elevated scope; a 403 omits the section. Tests pin that secret-ish keys never render values.

## [1.5.2] - 2026-07-30

Documents three fixes whose **code shipped in 1.5.1** alongside an unrelated
change, without their rationale. This release supplies it and corrects the
in-code ADR references, which pointed at 044 (a different decision).

All three shared one failure mode: **an absent value rendered as a real one.**
Each returned well-formed output that did not mean what it appeared to mean, and
none of them errored. Found by spot-checking the read surface after a GitLab
upgrade; two are long-standing defects rather than upgrade regressions.

### Fixed
- **`check_branch_protection` reported a nonexistent branch as "not protected".** `GET /protected_branches/:branch` returns 404 both when a branch has no protection rule *and* when the branch isn't there — the handler assumed the former, so an invented branch name produced the same sentence as a real unprotected one. This is the expensive direction of wrong for a compliance check: "not protected" reads as a genuine gap, inviting protection on a branch that never existed, or a finding against a repo that is fine, while an actual typo passes unnoticed (asking about `main` on a project whose default branch is something else hit exactly this). Now probes the branch on 404 and answers the question asked — *exists but NOT protected* / *does not exist* / *unverified* if the probe itself fails. One extra request, only on the 404 path. See ADR 045.
- **`get_contributors` rendered Additions/Deletions columns that are always 0.** GitLab's contributors endpoint reports both as `0` for every entry on every project; the tool read them anyway, so each row ended `+0 -0` and the header read `Total: N commits, +0 -0`. Verified across multiple projects — the zeros are structural, not a quiet repository. "This project changed no lines" and "the API does not supply this" are opposite claims and the output made them identical. The columns are gone; the table reports commits and share, with one line stating why line counts are absent and where to get them. **Output shape changed** — anything parsing this table positionally needs a look. See ADR 045.
- **`list_environments` never showed the deploy info it advertises.** `last_deployment` is not in the environments *list* payload (only the single-environment endpoint carries it), so reading it off each list entry always yielded null and printed `no deployments` — including for live environments with an external URL. The tool's own description promises SHA, branch, status and deployer. Now resolved from the project's deployments feed, newest-first, taking the first sighting per environment: **one** extra request for the whole project rather than one per environment. The list payload still wins when present, so a future GitLab that includes the field needs no change. See ADR 045.

## [1.5.1] - 2026-07-30

### Fixed
- **`list_merge_requests` (`summary_only`) duplicated the MR IID** — lines read `group/project!42!42|…`. The compact line appended `!{iid}` to GitLab's `references.full`, which is the *full* reference and already contains the IID; the verbose path (which prints the reference as-is) was always correct, so the two modes disagreed. Besides reading wrong, the duplicated form isn't a valid GitLab reference, so anything parsing the summary line to recover project + IID got a malformed value. Extracted a tested `mr_reference()` helper with a bare-`!iid` fallback. Long-standing defect, found in a post-upgrade smoke test — not an upgrade regression. See ADR 044.

## [1.5.0] - 2026-07-27

### Added
- **`get_ai_adoption` / `generate_ai_adoption_report` now scan a single repo.** Both were group-only, so "how is *this* repo doing?" could not be answered by the tool at all — it had to be done by hand. The existing path argument now accepts a **project path** as well as a group: when the group listing yields nothing, the path is resolved as a project and scanned as a one-element list, with every downstream step (markers, commits, benchmark, flags) unchanged. No new parameter; if the path is neither, the original error is preserved. See ADR 043.
- **`search_code` gains `group_path` — org-wide code sweeps.** Searching for a string across an org (a rename, a stale identifier) previously had to be run repo by repo, so coverage was whatever repos someone remembered. Now one call sweeps every non-archived project in the group. Implemented as a **per-project fan-out** (bounded concurrency, most-recently-active first), *not* GitLab's `/groups/:id/search`: group-level blob search requires advanced search (Elasticsearch), and without it that endpoint returns an empty list — indistinguishable from "no matches", i.e. it reports "clean" without searching. A per-repo failure yields no hits for that repo instead of aborting the sweep, and the 60-repo cap is **always disclosed** when it truncates. `project_id` is now optional (either it or `group_path` is required); existing calls are unaffected. See ADR 043.

## [1.4.4] - 2026-07-27

### Fixed
- **Benchmark "To advance" bullets invisible in email dark mode.** The suggestion `<li>`s (and the tier fallback) had no explicit text color — they relied on inheriting the report's light body color. In a browser that cascades fine, but email clients rendering the dark design don't propagate the body color into un-styled elements, so the bullets fell back to the client's default dark color → dark-on-dark, invisible. Added explicit `color:#c9d1d9` to `.bench`, `.bench-adv-list`, and the `li` so every benchmark text node is self-colored and email-robust. Tier colour classes (g/b/y/r) unchanged.

## [1.4.3] - 2026-07-24

### Changed
- **Benchmark footer adds [12-Factor Agents](https://github.com/humanlayer/12-factor-agents)** — a production-LLM engineering-principles reference (the "12-Factor App" of agents) — and drops the redundant Claude Code *docs* link (best-practices already covers it). Final list: Claude Code best practices · AGENTS.md · 12-Factor Agents · Pragmatic Engineer AI-tooling survey (2026) · DORA 2025. Both renderers; test pins the set.

## [1.4.2] - 2026-07-24

### Changed
- **Benchmark reference links now cite substantive AI-adoption sources.** The "Benchmarks & practices" footer dropped `llms.txt` (llmstxt.org) — a repo file-format convention the scan already detects as a marker, not an adoption benchmark — and now links two current industry references with real data: the [Pragmatic Engineer AI-tooling survey](https://newsletter.pragmaticengineer.com/p/ai-tooling-2026) (900+ engineers on AI-tool adoption) and the [DORA 2025 State of AI-assisted Software Development](https://dora.dev/dora-report-2025/) report (replacing the generic DORA homepage). The `llms.txt` *detection* marker is unchanged. Both renderers updated; test pins the specific URLs. See ADR 041 addendum.

## [1.4.1] - 2026-07-24

### Fixed
- **Industry Benchmark now appears in the HTML adoption report.** The section shipped in 1.4.0 (ADR 041) was only ever emitted by the markdown `get_ai_adoption` path — the HTML `generate_ai_adoption_report` (what `--adoption-report` and the emailed weekly report use) never rendered it, so leadership saw the metrics without the verdict. Root cause was two divergent copies of the section; fixed by extracting one `compute_benchmark()` + two thin renderers (`render_benchmark_md` / `render_benchmark_html`) that both paths call, with a test pinning that **both** formats emit the section and tier. See ADR 042.

## [1.4.0] - 2026-07-17

### Added
- **Industry Benchmark section in the adoption report.** Turns the two headline metrics into a verdict + roadmap: a **maturity tier** from the developer-adoption rate (Nascent <15% · Emerging 15–29% · Mainstream 30–49% · Advanced 50–74% · Leading ≥75%), a **config-coverage** band (ad-hoc / partial / standardized — share of active repos configured), a **depth** read (agentic / memory-backed / structured / …), and **top-3 gap-driven suggestions** generated from the actual data (invisible usage, squash-hidden attribution, devs-to-next-tier, coverage), plus reference links (Claude Code best practices/docs, AGENTS.md, llms.txt, DORA). Stated inline: the bands are directional reference points (not a cited statistic) and the grade is a **floor** — squash-hidden and local-only usage sit above it.
- **More AI-tool markers.** JetBrains **Junie** (`.junie/`), **Gemini** (`GEMINI.md`/`.gemini/`), **Cline** (`.clinerules`), an **agent-memory** signal folding `.codebase-memory/` + Cline's `memory-bank/` + Serena's `.serena/`, Claude Code **`.claude/output-styles`** and **`.claude/plugins`**, and **`llms.txt`**. A team on any of these no longer reads as "no AI". Known gap noted in the methodology: only root `CLAUDE.md` is detected (nested per-directory memory is undercounted).

See ADR 041.

## [1.3.0] - 2026-07-17

### Added
- **`get_ai_adoption` / `generate_ai_adoption_report` are now tool-agnostic and more honest.** The scan was effectively Claude-centric and missed several markers, so a team using another assistant — or maintaining AI infra outside `.claude/` — was reported as **L0 "no AI."** It now also detects **GitHub Copilot** (`.github/copilot-instructions.md`), **Aider** (`.aider.conf.yml`/`.aiderignore`), **Continue** (`.continue/`), a committed **code-graph index** (`.codebase-memory/`), and hook-driven automation in a root `githooks/`/`.githooks/` (previously only `.claude/hooks`). Non-Claude configs are collected, deduped, and surfaced in the marker list; any of them now counts as a marker (≥ L1 Exploring instead of L0). Copilot's nested file costs one extra tree read, gated on `.github/` existing.
- **A "How to read this" methodology footer** that states the three axes explicitly — **config ≠ usage ≠ visibility** — and that the commit share is a **lower bound**: squash-merge strips attribution, teams disable trailers, and a developer's local-only tooling (uncommitted `.codebase-memory/`, hooks, commands) is invisible to any repo scan. Prevents reading "has `.claude/`" as "adopting" or the commit share as total AI usage.

See ADR 040.

## [1.2.1] - 2026-07-17

### Fixed
- **`update_file` can now initialize an empty repository.** It previously assumed a repo already had history — it committed to a feature branch created with `start_branch=main`, which is impossible when the repo has no commits (no `main` to branch from, and `start_branch=main` is rejected). Empty repos are now detected via the project's `default_branch` (null ⇒ empty), the first commit creates the default branch directly (no `start_branch`), the protected-branch guard is bypassed for that one case (creating `main` is the only way to initialize), and the MR is skipped with a note (there is no base branch to merge against). Non-empty repos are unchanged. Fixes the "needs a human `git init`" dead-end. See ADR 038.
- **`merge_mr` now interprets its failure codes instead of surfacing raw HTTP status.** A failed merge returned a bare `GitLab API error (401)`/`(405)` that had to be reverse-engineered. It now translates the merge endpoint's documented codes into actionable messages (401/403 → Maintainer role required here; 405 → not mergeable, check pipeline/approvals/conflicts/draft via `get_merge_request`; 406 → merge conflict, rebase) while preserving GitLab's original text. Success path and output shape unchanged. See ADR 039.

## [1.2.0] - 2026-07-17

### Added
- **People-based adoption headlines** in `get_ai_adoption` and `generate_ai_adoption_report` — the two metrics industry AI-adoption reporting leads with, computed from the commit data the scan already fetches (zero extra API calls):
  - **Developer adoption rate** — distinct non-bot commit authors with ≥1 AI-trailed commit / distinct non-bot commit authors, union across repos and teams (a dev active in several repos counts once). Automation identities (`[bot]`, renovate, dependabot, CI) are excluded from both sides; the filter is deliberately conservative so a human named e.g. "Abbott" is never dropped.
  - **AI commit share, commit-weighted** — Σ AI-trailed / Σ total commits across all scanned repos, immune to the tiny-repo skew of per-repo averages.
  Surfaced as a bold markdown headline + `Devs (AI/all)` team-table column + `summary_only` suffix, and in the HTML report as two leading summary cards + a By-Team column (green when every active committer has AI-assisted work). Methodology documents both metrics and their telemetry-lower-bound caveat. Repo-centric maturity metrics are unchanged — config quality and people adoption are separate axes.

See ADR 037.

## [1.1.4] - 2026-07-13

### Added
- **`get_merge_request` and `list_merge_requests` now show the assignee.** v1.1.3 added the ability to *set* an assignee but not to *see* one — the MR detail and list views never rendered the field, so "is this already assigned?" was unanswerable from the tool. Both views now show the assignee, and — deliberately — render `(unassigned)` explicitly rather than blank: once a field can be set, the *absence* of a value has to be visible or a "only assign where not assigned" workflow is just guessing. Reads the modern `assignees` array (joining multiple) and falls back to the deprecated single `assignee` field.

See ADR 036.

## [1.1.3] - 2026-07-13

### Added
- **`update_merge_request` can now set (or clear) the assignee.** Previously only `create_merge_request` could assign, so an already-open MR could not be assigned to anyone through the tool at all. The new `assignee` parameter takes a username (leading `@` optional) or a numeric id, and accepts `none`/`unassigned` to clear the assignee. Unlike `create_merge_request` — where the assignee is optional enrichment and an unknown username is silently dropped so the MR still gets created — here the assignee **resolves hard**: an unknown username fails loudly rather than reporting success while changing nothing. The resulting assignee is echoed back so the outcome is visible instead of assumed.

See ADR 035.

## [1.1.2] - 2026-07-13

### Fixed
- **`update_file` lost the merge request whenever the commit message had a body.** It passed the entire commit message through as the MR title, but GitLab caps titles at 255 characters and rejects the whole create call with `400 Bad Request`. The failure scaled with quality: a one-line message worked, while a properly written git message (subject, blank line, rationale) reliably exceeded the cap — so the commit landed and the MR silently did not. `update_file` now splits the message the way git defines it: **subject → title** (truncated to 255 *characters*, not bytes, so Cyrillic subjects cannot panic mid-codepoint) and **body → MR description**, which is where the rationale belonged in the first place. An empty subject is backfilled with `Update <file_path>` rather than sent blank.

See ADR 034.

## [1.1.1] - 2026-07-10

### Fixed
- **`get_merge_request` reported a bogus `mergeable` for merge requests in archived projects.** GitLab keeps returning a normal `detailed_merge_status` (e.g. `mergeable`) even when the project is **archived** and therefore read-only — any merge, push, or comment is rejected. Acting on that status silently wastes work (we chased four "ready to merge" MRs, two of which were in archived repos and could never land). The MR API never exposes the project's archived flag, so `get_merge_request` now looks the project up — **only while the MR is open** (where the lie is harmful) and **cached** (60s, so repeated calls on one project don't refetch) — and replaces the status with an explicit `⚠️ BLOCKED — project is ARCHIVED` line that still shows what GitLab claimed.
- `get_project` now surfaces **archived** state with a prominent warning. It was previously invisible, despite invalidating every write operation.

See ADR 033.

## [1.1.0] - 2026-07-09

### Added
- `audit_readmes` — scan a group (with subgroups) and classify each project's README as **missing**, **small/stub** (`< small_bytes`, default 300), or **Russian/Cyrillic** (alphabetic chars ≥ `cyrillic_pct`% Cyrillic, default 20), else ok. Fetches and classifies **server-side** (two calls per repo: root tree + raw README), so the caller gets a compact table + counts instead of N READMEs — the same shape as `get_ai_adoption`. Archived projects skipped; `include_ok` optionally lists healthy repos. First minor release under the 1.0 stability contract (additive). See ADR 032. 100 tools total.

## [1.0.1] - 2026-07-09

### Security (hardening — not a vulnerability fix)
- Reviewed gl-mcp against yt-mcp advisory **GHSA-99mq-fjjc-6v9j** (path traversal in a `file_path` tool, CWE-22/73). gl-mcp is **not affected**: no tool reads a caller-controlled *local* file (`update_file` takes content directly; `get_file_content`/`analyze_file` operate on the *remote* GitLab repo via URL-encoded API paths), so the read-and-exfiltrate class does not exist here. The only local write from caller input — spec-audit snapshot filenames (`~/.gl-mcp/spec_maps/…`) — was already traversal-safe (separators were replaced). Hardened it anyway from a denylist to an **allowlist by construction** (`[A-Za-z0-9._-]`, leading dots stripped), so a snapshot can never escape `spec_maps/` regardless of `project`/`ref`/`key` input. Pinned by `snapshot_path_is_traversal_proof` + `safe_component_allowlist` tests. Note: the filename scheme changed slightly, so the first spec audit after upgrade re-baselines its snapshot. See ADR 031.

## [1.0.0] - 2026-07-03

**Stability milestone.** The tool surface (99 tools: names, parameters, output shapes) is now a semver contract: additive changes bump minor, breaking changes bump major with a deprecation note. This release caps the v0.28→v0.38 hardening arc — architecture pass (one retry core, typed error classification, shared user resolution), fence-safe compact mode, Sentry hygiene, honest adoption metrics, project/member lifecycle, CI debugging, and toolset profiles — with all known defects fixed and the task backlog empty.

### Added
- `GITLAB_TOOLSET` — toolset profiles for schema-token savings. `full` (default), `core` (~33 everyday dev tools: navigate/read/search, issues, MRs, commits, CI, basic writes — selected from usage analytics), or an explicit comma-separated tool list. Pruning happens **at router construction**, so filtered tools are absent from `tools/list` itself: the measured ~77 KB (~20k-token) full schema payload drops ~70% under `core`. Matters for MCP clients that load all schemas up front (Claude Code defers schemas, so it was already unaffected). Unknown names in a custom list are warned about at startup.

### Changed
- `DISABLED_TOOLS` and `GITLAB_READ_ONLY` now also prune the affected tools from `tools/list` (previously they were listed but rejected at call time). The model no longer sees tools it cannot call, and their schemas cost nothing. Call-time guards remain as defense in depth.

See ADR 030. 99 tools total (`full`); `core` exposes 33.

## [0.37.0] - 2026-07-03

### Changed (internal refactor — no tool-surface changes)
- **One retry core.** All six HTTP verbs (`get`, `get_text`, `get_cached`, `post`, `put`, `delete`) now funnel through a single `send_with_retry`; the 429/Retry-After loop previously hand-copied into each verb lives in exactly one place. (This duplication is what originally broke `get_job_log` — adding a verb meant re-copying the loop.)
- **Typed user-error classification.** New `Error::UserInput` variant + `Error::is_user_error()` (UserInput/NotFound/GitLab-4xx-except-408/429). `tool_call!` reports such failures with status `user_error`, which Sentry never captures — the ADR 026 string heuristic is demoted to a fallback for string-only error paths. Analytics now distinguishes `user_error` from `error`.
- **One user-resolution implementation.** New `tools/users.rs` with `resolve_user_id` (hard — errors on unknown user; member grants) and `lookup_user_id` (soft — `Ok(None)`; assignee/reviewer enrichment), plus access-level parsing moved from `projects.rs`. Replaces 5 scattered inline implementations across issues/merge_requests/projects.

See ADR 029. Behavior-preserving: 175 tests pass; tool surface unchanged (99 tools).

## [0.36.0] - 2026-07-03

### Changed
- `generate_ai_adoption_report` (HTML) mirrors the v0.35.0 active/configured split: a new **AI-Active** summary card (config markers OR usage evidence — trailed commits on any branch incl. squash-hidden, `.tasks/` activity, AI-marked MRs) alongside the marker-based card (renamed **Configured (L1+)**), and an **AI-Active** column in the By-Team table (highlighted green when it exceeds Configured — real adoption the config number misses). Methodology section documents both axes. Leadership slides built from the report no longer inherit the undercount.

### Added
- `get_group_activity` gains `include_commit_messages` (default false): lists head-commit titles per push (`branch: title`, cap 10/member) under each member, straight from the events payload — no extra API calls. Enables text correlation (e.g. issue IDs in commit messages).

See ADR 028. 99 tools total.

## [0.35.0] - 2026-07-03

### Changed
- `get_ai_adoption` no longer undercounts real usage in the per-team roll-up. The team table now has an **Active** column (config markers **OR** any usage evidence — AI-trailed commits on any branch incl. squash-hidden feature branches, `.tasks/` commits, or AI-marked MRs) next to the marker-based **Configured** column. Previously a team could read "0/6 adopting" while a repo had 100% AI-trailed commits, because usage-without-config landed only in a side "Invisible usage" section and was excluded from the headline. The `summary_only` line is now `active/repos · configured (best L…)`. "Best level" stays marker-based (config quality is a separate axis). See ADR 027.

## [0.34.1] - 2026-07-02

### Fixed
- Expected user-input errors no longer create Sentry issues (false alerts). The Sentry filter matched **exact** error strings, so variably-worded validation messages slipped through — e.g. `add_member`'s "User '@x' not found" didn't match the literal `"User not found"` in the allowlist, and lowercase "has no id" didn't match "User has no ID". `is_actionable_error` now matches user-error **phrases case-insensitively** (`not found`, `not accessible`, `unknown access level`, `has no id`, `refusing to delete`, `nothing to update`, …), so validation errors from the member/project lifecycle tools stay out of Sentry while real errors (5xx, HTTP, JSON) still page. See ADR 026.

## [0.34.0] - 2026-07-01

### Added
- `add_group_member` — add a member to a **group** (`POST /groups/:id/members`), granting access to **all projects in the group** (vs `add_member` which is project-scoped). `group_id` accepts a full path (e.g. `my-org/devops`) or numeric id; `user` (username or id) and `access_level` (role name or number) are resolved the same way as `add_member`, plus optional `expires_at`. Write-guarded.

See ADR 025. 99 tools total.

## [0.33.0] - 2026-07-01

### Added
- `add_member` — add a member to a project (`POST /projects/:id/members`). `user` accepts a **username** (leading `@` optional) or numeric id — resolved automatically, so no user-id lookup — and `access_level` accepts a **role name** (guest/reporter/developer/maintainer/owner) or number. Optional `expires_at` (YYYY-MM-DD). Write-guarded.

See ADR 024. 98 tools total.

## [0.32.0] - 2026-07-01

### Added
- `transfer_project` — move a project to a different namespace/group (`PUT /projects/:id/transfer`). `namespace` accepts a **full group path** (e.g. `my-org/devops`) or a numeric id; it's resolved and validated before the move, so you never need to look up a subgroup's numeric id. Non-destructive.
- `delete_project` — delete a project (`DELETE /projects/:id`), **guarded** by a required `confirm_full_path` that must exactly match the project's `path_with_namespace`, so a mistyped id can't delete the wrong project.
- `create_project` now accepts a `namespace` param (full path or id), resolved/validated — preventing the "landed one namespace too high" mistake that a bare numeric `namespace_id` invites. `namespace_id` is still honored for back-compat.

Both new tools are write-guarded. See ADR 023. 97 tools total.

## [0.31.0] - 2026-06-30

### Added
- `get_pipeline` now shows each job's **numeric id** (`(job <id>)`) and the GitLab **`failure_reason`** for failed jobs, so you can go straight from a pipeline to `get_job_log` without scraping the id out-of-band.

### Changed
- `get_job_log` strips **ANSI escape codes** and carriage returns from the trace before tailing it — readable, token-efficient logs instead of `\x1b[0K\x1b[32;1m…` noise. The job header also surfaces `failure_reason`.

See ADR 022. 95 tools total.

## [0.30.0] - 2026-06-29

### Fixed
- `get_job_log` was completely broken — it fetched the CI job **trace** with `client.get::<String>()`, which tries to JSON-parse the body, but the trace endpoint returns **plain text**, so every call failed with `JSON parse error: expected value at line 1 column 1`. Added `client.get_text()` (raw body, 429-retry) and switched the trace fetch to it; empty traces now return a clear note.
- Compact mode (`GITLAB_COMPACT=1`) no longer corrupts file contents. `strip_markdown` is now **code-fence-aware**: content inside ```` ``` ````/`~~~` fences (file reads via `get_file_content`, job logs, diffs) is passed through byte-for-byte, while prose in reports/dashboards is still stripped for token savings. Previously it removed `#`/`**` from *all* output, e.g. turning a commented `# RUN apt-get …` Dockerfile line into an apparent active instruction and flattening markdown headings.

See ADR 021. 95 tools total.

## [0.29.0] - 2026-06-29

### Added
- `update_merge_request` — edit an open MR's title, description, labels, or target branch (`PUT /merge_requests/:iid`). Only the fields you pass are changed; a no-op (all fields empty) is refused rather than issuing an empty update. Closes the MR lifecycle gap: create → **update** → merge/close.
- `create_branch` — create a branch from any source ref (branch/tag/SHA, default `main`). Makes branch lifecycle symmetric with `delete_branch`, and pairs with the now-stackable `update_file` for scripted multi-file branches.

Both are write-guarded (blocked in read-only mode). See ADR 020.

95 tools total.

## [0.28.0] - 2026-06-29

### Fixed
- `update_file` can now stack multiple files onto one feature branch. It only sends `start_branch` when creating the branch (GitLab rejected a second commit to an existing branch with "branch already exists"), and checks create-vs-update against the target branch rather than the source — so a README rewrite plus several ADR files land on one branch for a single MR.

93 tools total.

## [0.27.0] - 2026-06-26

### Added
- `--version` / `-V` flag — prints the bare version and exits without starting the server or requiring config.
- `Makefile` + `scripts/sync-mcp-label.py` — `make install` (build + sync) re-keys the gl-mcp entry in the MCP config to `gl-mcp v<version>` so Claude Code's `/mcp` dialog shows the running version (the dialog labels by config key, not the reported server name). Idempotent, keeps a `.bak`. Mirrors slk-mcp's fleet pattern.

### Fixed
- Corrected the advertised tool count to the actual **93** (`Cargo.toml`/`CLAUDE.md` had drifted to "98").
- `list_group_projects` now paginates (via `get_all_pages`) instead of a single request — groups with more than 100 projects were silently truncated (GitLab caps `per_page` at 100) despite "list all projects". `per_page` is honored as a max-results cap (default raised 50 → 200, hard ceiling 2000); the header flags truncation.

93 tools total.

## [0.26.0] - 2026-06-15

### Changed
- Build profiles tuned for a frequently-rebuilt tool: release uses `lto = "thin"` (faster link, binary 9.8→10 MB) and dev/test uses `debug = "line-tables-only"` (readable backtraces, ~24% smaller `target/debug`). No runtime behavior change.

98 tools total.

## [0.25.0] - 2026-06-15

### Changed
- `audit_spec_drift` / `generate_spec_audit_report` / `sweep_spec_audit` / `generate_sweep_report` `routes_file` now accepts a single file, a comma-separated list, **or a directory** (expanded recursively to every code file under it — e.g. `routes/api` audits a Laravel backend's whole route surface in one pass). Non-source files are skipped, fetches run concurrently (capped at 60), and each undocumented endpoint still links to its own source file.

98 tools total.

## [0.24.0] - 2026-06-15

### Added
- `generate_sweep_report` — clickable HTML cross-team spec-drift report: summary cards (teams, stale versions, drift, undocumented, secrets), a By-Team table linking to per-team detail, a needs-attention list, and collapsible per-team sections (version, drift, stale-doc, undocumented endpoints with GitLab links, masked secrets). Audits all teams concurrently; failures become an error row.

98 tools total.

## [0.23.0] - 2026-06-15

### Fixed
- `audit_spec_drift` / `sweep_spec_audit` reverse-drift search-harvest now seeds single-quote route literals (`'/login'`) and call-style forms (`Route::get('/...')`), not just double-quote — so PHP/Laravel, Ruby, and Python repos are no longer silently missed when no `routes_file` is given.

97 tools total.

## [0.22.0] - 2026-06-15

### Added
- `sweep_spec_audit` — audit several specs against their repos concurrently (e.g. iOS/Android/Windows/Mac app-spec articles) and roll up into one cross-platform table: per-platform version/cleanup-debt/drift/stale-doc/undocumented/secrets, a needs-attention list, and totals. Platforms run in parallel (capped); a per-platform failure yields an error row instead of sinking the sweep. Search-harvested reverse-drift is marked `~` (namespace-gated lower bound) vs precise routes_file counts.

### Fixed
- Metadata-map snapshots are keyed by an optional discriminator so multiple specs audited against the same project+ref (e.g. Windows and macOS specs both targeting one desktop repo in a sweep) no longer clobber each other's "changes since last audit" history.

97 tools total.

## [0.21.0] - 2026-06-15

### Added
- `audit_spec_drift` — cross-reference a documented spec (e.g. a knowledge-base app-spec article, passed as markdown) against a project's code. Route drift: cleanup-debt (flagged for removal but still in code), stale-doc (flagged and already gone), drift (listed active but missing), needs-review (path too generic to match). Version drift: spec version vs latest git tag. gl-mcp stays GitLab-only — the caller supplies the spec text.
- `audit_spec_drift` security check — detects secret-shaped strings in the spec (base64 keys/tokens, UUIDs, credential emails) and code-searches each to flag doc-only leaks vs secrets also hardcoded in the repo. Reports masked previews only, never the raw value.
- `audit_spec_drift` local metadata map — persists a snapshot of each run to `~/.gl-mcp/spec_maps/` and shows a "Changes since last audit" diff (routes drifted/fixed, version verdict moved, secrets appeared/resolved, shadow endpoints appeared/resolved) on the next run for the same project+ref.
- `generate_spec_audit_report` — clickable HTML spec-drift report (dark theme, Export PDF): summary cards linking to sections, version banner, route-drift sections, undocumented-endpoints table with GitLab file links, masked security findings, and changes since the last audit. Shares the scan with `audit_spec_drift` via `compute_audit`.
- `audit_spec_drift` reverse drift — undocumented endpoints (in code, not in the spec). Pass `routes_file` (the file that defines the routes) for a precise inventory incl. new namespaces; otherwise harvested by search within documented namespaces. Matched by last-two-segments key, tolerant of prefix differences. Handles fragment-assembled routes: paths split across `+`-joined literals (`"/v3" + "/user"`) are stitched, and interpolated middle segments (`"/users/\(id)/posts"`) normalize cleanly.

### Fixed
- `audit_spec_drift` version compare now parses prefixed tags (`release-4.9.10`, `app-v2.3.0`) and compares numerically — previously only a leading `v` was stripped, so prefixed tags returned "could not compare".
- `audit_spec_drift` security check no longer mistakes a long slash-delimited route path for a base64 secret (the base64 class includes `/`); a candidate now needs `=`/`+` or no `/` to count.

96 tools total.

## [0.20.0] - 2026-06-12

### Added
- AI adoption reports name the people behind the usage — "Who" column (commit authors + AI tool parsed from the Co-Authored-By trailer) in Invisible usage, linked sample commit as evidence, top author named in usage-w/o-config and squash-hidden flags, author subline in the Adopting table. Zero extra API calls: extracted from commit data the scan already fetches.
- One-shot CLI mode: `gl-mcp --adoption-report GROUP [--days N] [--gl-instance NAME]` prints the AI-adoption HTML report to stdout and exits. Same engine as the `generate_ai_adoption_report` MCP tool — lets cron/CI consumers (e.g. a scheduled email-report workflow) reuse the exact scan without speaking MCP or duplicating the heuristics.

## [0.19.0] - 2026-06-11

### Added
- Fully clickable HTML adoption report — every repo, branch, and config marker links to its GitLab page (CLAUDE.md blob, `.claude` trees, ADR directory, branch trees, commit history, merged-MR filter)
- Aggregate numbers link to their evidence: summary cards, funnel counts, and By-Team cells jump to section anchors; `+N task commits` links to path-scoped commit history; anchors auto-expand collapsed sections via hashchange handler

94 tools total.

## [0.18.0] - 2026-06-11

### Added
- `generate_ai_adoption_report` — HTML adoption scorecard: summary cards, level funnel, per-team trajectories, in-flight pipeline, quality flags, collapsible methodology, Export PDF
- "Invisible usage" section in both report formats — repos with AI-trailed commits but zero config, sorted heaviest first with squash-hidden attribution status
- Dormant repo visibility: per-team Dormant column, collapsible archive-candidates list (oldest first), `dormant_days` parameter (default 180)

### Fixed
- Skills in the directory format (`skills/<name>/SKILL.md`) were counted as 0 — each subdirectory now counts as one skill

94 tools total.

## [0.17.0] - 2026-06-10

### Added
- `get_ai_adoption` — per-team Claude Code adoption scorecard: levels L0–L3, trajectory (↑→↓), quality flags (stale config, setup unused, no attribution, squash-hidden usage), in-flight branch radar, MR-description usage detection (survives squash), ADR cadence, config staleness, `.tasks`/`.claude` activity tracking
- Version shown in MCP server name — `/mcp` displays "gl-mcp v0.17.0"
- Mutation-resistant test suite for `mr_project_path` (11 input shapes)

### Fixed
- `list_branches` returned 400 on GitLab 17+ (invalid `sort`/`order_by` params); now uses `sort=updated_desc`
- Adoption branch radar sorts branches by recent activity — alphabetical default buried real hits below the 100-branch cutoff
- Browser user-agent / agency branch names no longer false-positive as AI work

93 tools total.

## [0.16.0] - 2026-05-19

### Added
- `list_commits` now accepts `all_branches: bool` parameter — maps to GitLab's `?all=true` query. Useful for catching feature-branch work that hasn't merged to default branch. Mutually exclusive with `branch` (branch wins if both set).
- `list_merge_requests` now accepts `include_descriptions: bool` parameter — when true with `summary_only`, includes MR description bodies (useful for parsing ticket IDs).

## [0.15.0] - 2026-05-12

### Added
- Cargo features `sentry` and `http` (both default on) — slim builds via `--no-default-features` are 7.1 MB vs 9.8 MB default
- `simple_tool!` macro collapses 86 of 92 tool body boilerplate
- `mr_project_path` helper using `url::Url` parsing — replaces fragile `references["full"]` split

### Changed
- `save_team` now properly respects `GITLAB_READ_ONLY` mode
- `analyze_project` reuses `compute_file_metrics` (removed 120 lines of duplication)
- `get_code_hotspots` and `get_group_activity` now fetch concurrently (10× latency improvement)
- Sentry events filtered: 4xx user errors (404, 401, 403) skipped, only 5xx and network errors captured

### Fixed
- Critical: `save_team` was missing `write_guard!` — read-only mode is now enforced
- `get_code_hotspots` no longer times out on busy repos (was sequential N HTTP calls)
- Commit message validation extracted to shared helper — no more drift between lint.rs and reports.rs

## [0.14.0] - 2026-05-04

### Added
- `create_project` — create new GitLab project with namespace/visibility/branch options (write)
- `set_ci_variable` / `update_ci_variable` / `delete_ci_variable` — full CRUD for CI/CD variables (write)
- `create_deploy_token` — create deploy token with custom scopes (write)
- `list_deploy_tokens` — list existing deploy tokens (metadata only)
- `summary_only` parameter on 7 more analytics tools: get_mr_discussions, get_project_events, get_reviewer_velocity, get_review_load, get_mr_size_trend, get_team_timezone, get_code_hotspots
- Sentry noise filter: skip 4xx user errors (404, 401, 403), keep 5xx and network errors
- 2 new unit tests for `is_actionable_error` filter

92 tools total.

## [0.13.0] - 2026-04-25

### Added
- `check_branch_protection` — view protected branch settings
- `update_branch_protection` — create/update protected branch rules (write)
- `get_commit_refs` — list branches/tags containing a commit
- `revert_commit` — create revert commit on target branch (write)
- `get_reviewer_velocity` — per-reviewer first-response time, sorted fastest first
- `get_review_load` — review distribution, bus factor warning when top reviewer >70%
- `get_mr_size_trend` — weekly MR size trends (files, LOC) with verdict
- `get_team_timezone` — UTC peak hour analysis with timezone heuristic and weekend %

86 tools total.

## [0.12.0] - 2026-04-17

### Added
- `search_users` — find users by name, username, or email
- `get_group_members` — all group members including inherited
- `merge_mr` — merge MR with squash/remove_branch options (write)
- `rebase_mr` — trigger MR rebase (write)
- `close_mr` — close a merge request (write)
- `get_mr_discussions` — threaded MR discussions with resolved status
- `get_project_events` — project activity feed with action filter
- `list_labels` — project labels with colors and issue counts
- `create_label` — create label with color/description (write)
- `get_milestones` — project milestones with state filter
- `get_ci_variables` — CI/CD variable keys and metadata (never values)
- `get_code_hotspots` — most frequently changed files across recent commits
- Windows binary in release workflow
- Redesigned README with badges, collapsible setup, highlights

### Fixed
- `data_dir()` falls back to USERPROFILE on Windows

## [0.11.0] - 2026-04-10

### Added
- Auto-observations in dev reports: self-merging, branch typos, test coverage %, weekend/off-hours work, ticket reference rate, no-reviewer flag
- `compare_developers` cross-project support (comma-separated project_ids)
- `generate_dev_report` multi-instance auto-discovery
- `summary_only` for compare_developers, get_mr_dashboard, get_mr_review_depth, get_mr_timeline, analyze_project
- `get_user_activity` auto-discovers all configured instances

### Fixed
- `generate_dev_report` pagination: fetches all commits via get_all_pages (was first 20 only)

## [0.10.0] - 2026-04-07

### Added
- `compare_developers` — side-by-side dev comparison with LOC, files, MR sizes, review matrix
- `generate_team_report` — full HTML team performance report with auto-detected process issues
- `generate_project_report` — full HTML project quality report with grade distribution, commit quality, binary detection
- `analyze_project` — batch file quality analysis with aggregate A–F scores
- `analyze_file` — single file quality metrics: line count, functions, nesting, complexity grade
- `get_project_stats` — repo size, file counts by type, binary file detection
- `validate_project_commits` — bulk commit message validation (conventional commits, ticket refs)
- `validate_mr_changes` — lint full MR unified diff (catches issues in squashed MRs)
- `delete_branch` — delete branch after merge (write tool)
- `get_mr_pipelines` — list all pipelines for a specific MR
- `get_user` — user info lookup by username or ID
- Group-scoped issue search via `group_id` parameter in `search_issues`
- 11 new lint rules: deep nesting, magic numbers, long lines, empty catch, too many params, nested ternary
- Print CSS + "Export PDF" button on all HTML reports
- TTL-based response cache (60s) for user/project lookups
- HTTP 429 rate limit retry with Retry-After header (up to 3 attempts)
- Generic `get_all_pages()` pagination helper
- HTTP/SSE transport for n8n and web clients (`--transport http --port 8000`)
- Docker support: Dockerfile with HTTP default, docker-compose.yml, .dockerignore
- 18 new unit tests (31 total)
- Extracted `params.rs` from `server.rs` for maintainability

### Fixed
- Lint regex pre-compiled once via LazyLock (was recompiling per line per rule)
- UTF-8 safe string truncation (was panicking on Cyrillic)
- Mutex poison recovery instead of panicking
- Concurrent HTTP for project name resolution and team activity
- NaN-safe float sorting in MR turnaround stats
- Token redacted from Debug output on GitLabInstance
- Broader Sentry token scrubbing pattern

## [0.9.0] - 2026-04-04

### Added
- HTTP/SSE transport for n8n and web clients (`--transport http --port 8000`)
- Docker support: Dockerfile with HTTP default, docker-compose.yml, .dockerignore
- `delete_branch` – delete a branch after merge (write tool)
- `get_mr_pipelines` – list all pipelines for a specific MR
- `get_user` – user info lookup by username or ID
- Group-scoped issue search via `group_id` parameter in `search_issues`
- TTL-based response cache (60s) for user/project lookups
- HTTP 429 rate limit retry with Retry-After header (up to 3 attempts)
- Generic `get_all_pages()` pagination helper
- 18 new unit tests (31 total)
- Extracted `params.rs` from `server.rs` (1400 → 717 + 697 lines)

### Fixed
- Lint regex pre-compiled once via LazyLock (was recompiling per line per rule)
- UTF-8 safe string truncation (was panicking on Cyrillic)
- Mutex poison recovery instead of panicking
- Concurrent HTTP for project name resolution and team activity
- NaN-safe float sorting in MR turnaround stats
- Token redacted from Debug output on GitLabInstance
- Broader Sentry token scrubbing pattern

## [0.8.0] - 2026-04-04

### Added
- `create_merge_request` - smart MR creation with auto-title from branch name, auto-description from commits, duplicate detection, reviewer/assignee resolution
- Sentry error tracking (optional, via `SENTRY_DSN` env var) with tool call breadcrumbs and PII scrubbing
- `summary_only` parameter for `list_merge_requests` and `list_commits` (~3-5x smaller responses)
- Global response size warning (>15KB) in `tool_call!` macro — all 54 tools now auto-warn
- GitHub Copilot, Cursor, and Windsurf setup instructions in README
- GitHub Actions release workflow — pre-built binaries for macOS (ARM + Intel) and Linux on tag push
- Pre-built binary install instructions in README

### Changed
- `GitLabClient::new` returns `Result` instead of panicking on invalid tokens
- Reports capped at 50 commits / 10 projects to prevent unbounded responses

### Fixed
- Regex in `create_merge_request` title parser now compiled once via `LazyLock`

### Removed
- Dead code: `extract_safe_params`, `hash_params`, `SAFE_PARAMS`, `deserialize_opt_u64`, `default_client`, `language_to_rule_file`
- `sha2` dependency (no longer needed)

## [0.7.0] - 2026-04-01

### Added
- `get_mr_categories` - classify MRs by branch convention (feature/hotfix/bugfix/chore/docs/test/ci)
- `get_mr_timeline` - decompose merge time into queue vs review phases
- `get_cross_instance_dashboard` - aggregate MR stats across multiple GitLab instances

## [0.6.0] - 2026-04-01

### Added
- `get_mr_review_depth` - comments/discussions per MR, zero-review detection
- `get_org_mr_dashboard` - cross-group MR aggregation with reviewer load
- `get_deploy_frequency` - DORA deployment frequency metric by environment and deployer
- `get_stale_branches` - merged-but-not-deleted and inactive branch detection
- `merged_by` tracking in `get_mr_turnaround` - shows who merges MRs

## [0.5.0] - 2026-04-01

### Added
- `get_mr_turnaround` - avg/median merge time, per-author breakdown, slowest MRs
- `get_mr_dashboard` - compact group overview with reviewer bottlenecks and stale MRs
- `list_environments` - deployment tracking with last deploy SHA/branch/status
- `get_contributors` - all-time contributor stats per person (commits, LOC)
- `get_approval_rules` - project-level MR approval configuration

## [0.4.0] - 2026-04-01

### Added
- `get_group_activity` - auto-discover group members and aggregate activity
- Pipeline status (`[CI: success/failed]`) in MR list output
- Reviewers shown in MR list output
- `opened_before` param for finding stale MRs
- `group_id` param for cross-group MR queries
- Cross-instance team support (`instance` field on TeamMember)
- `save_team` / `list_teams` - team config stored in `~/.gl-mcp/teams.json`
- `get_team_activity` - multiple users in one call

### Changed
- Lint engine: reduced noise with file skip list and violation cap (3 per rule per file)

## [0.3.0] - 2026-03-31

### Added
- Rule-based commit validation - regex matching on diffs, zero LLM tokens
- `validate_commit`, `validate_mr`, `list_rules` tools
- Rules for PHP (14), Kotlin (9), Swift (13), Go (8), TypeScript (8), Ansible (7), global (5)
- Commented-out code detection rules
- `update_file` - create/update files with branch protection and auto-MR

## [0.2.0] - 2026-03-31

### Added
- `search_code` - search code across project with regex
- `get_languages` - project language breakdown with visual bars
- `get_tree` - repository directory listing
- `compare_branches` - compare two refs with commit and file lists
- `list_tags` - tags/releases with commit info
- `get_mr_approvals` - MR approval status
- `get_user_activity` - developer daily activity across all projects
- `get_commit_diff` `summary_only` param (~10x token savings)
- `GITLAB_COMPACT` mode - strip markdown from all responses
- Smart diff filtering: skip lockfiles, group by language, truncate
- Language detection for 25+ languages/frameworks
- Client-side Cyrillic author name matching
- Merge commit detection (>20 commits in single push)

### Changed
- All compiler warnings fixed

## [0.1.0] - 2026-03-31

### Added
- Initial release: 16 core tools
- Projects: `list_projects`, `get_project`, `list_members`, `list_branches`
- Issues: `search_issues`, `get_issue`, `create_issue`, `update_issue`, `add_note`
- Merge requests: `list_merge_requests`, `get_merge_request`
- Pipelines: `list_pipelines`, `get_pipeline`, `get_job_log`, `retry_pipeline`, `cancel_pipeline`
- Commits: `list_commits`, `get_commit_diff`, `get_mr_changes`, `get_file_content`
- Multi-instance support with domain auto-detection
- Read-only mode (`GITLAB_READ_ONLY`)
- Tool filtering (`DISABLED_TOOLS`)
- Analytics logging to `~/.gl-mcp/analytics.log`
- CI/CD workflow for Linux and macOS builds
- Docker multi-stage build
