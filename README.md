# gl-mcp

[![CI](https://github.com/velesnitski/gl-mcp/actions/workflows/ci.yml/badge.svg)](https://github.com/velesnitski/gl-mcp/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/velesnitski/gl-mcp?color=green)](https://github.com/velesnitski/gl-mcp/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![MCP](https://img.shields.io/badge/MCP-compatible-purple)](https://modelcontextprotocol.io)
[![Rust](https://img.shields.io/badge/Rust-1.80+-orange.svg)](https://www.rust-lang.org)

**GitLab MCP server with 124 tools** for projects, issues, merge requests, CI/CD, code review, team analytics, and code quality analysis.

Single Rust binary. Zero runtime dependencies. Works with Claude Code, GitHub Copilot, Cursor, Windsurf, n8n, and any MCP-compatible client.

---

## Highlights

- **124 tools** across 9 categories — from basic CRUD to advanced analytics
- **Code quality analysis** — file-level scoring (A–F), project-wide reports, 81 lint rules for Swift/PHP/Go/Kotlin/TypeScript/Ansible
- **Team performance reports** — developer comparison, review matrix, MR turnaround, auto-detected process issues
- **HTML reports** — dark-theme reports with Export PDF button for dev activity, team performance, and project quality
- **Token optimization** — `summary_only` mode (~5–10x smaller responses), smart diff filtering, compact mode
- **Multi-instance** — query multiple GitLab instances, auto-resolve by domain
- **Response caching** — 60s TTL cache for repeated lookups, rate limit retry with backoff
- **Docker + n8n** — HTTP/SSE transport, ready-to-use docker-compose

---

## Quick Start

### Install

Download a pre-built binary from [GitHub Releases](https://github.com/velesnitski/gl-mcp/releases/latest):

| Platform | Download |
|----------|----------|
| macOS (Apple Silicon) | [`gl-mcp-aarch64-macos`](https://github.com/velesnitski/gl-mcp/releases/latest/download/gl-mcp-aarch64-macos) |
| macOS (Intel) | [`gl-mcp-x86_64-macos`](https://github.com/velesnitski/gl-mcp/releases/latest/download/gl-mcp-x86_64-macos) |
| Linux (x86_64) | [`gl-mcp-x86_64-linux`](https://github.com/velesnitski/gl-mcp/releases/latest/download/gl-mcp-x86_64-linux) |
| Windows (x86_64) | [`gl-mcp-x86_64-windows.exe`](https://github.com/velesnitski/gl-mcp/releases/latest/download/gl-mcp-x86_64-windows.exe) |

Or build from source:

```bash
cargo build --release
```

### Configure

<details>
<summary><strong>Claude Code</strong></summary>

Add to `.mcp.json` in your project root:

```json
{
  "mcpServers": {
    "gitlab": {
      "command": "/path/to/gl-mcp",
      "env": {
        "GITLAB_URL": "https://gitlab.example.com",
        "GITLAB_TOKEN": "glpat-your-token-here"
      }
    }
  }
}
```
</details>

<details>
<summary><strong>GitHub Copilot (VS Code)</strong></summary>

Add to `.vscode/mcp.json`:

```json
{
  "servers": {
    "gitlab": {
      "type": "stdio",
      "command": "/path/to/gl-mcp",
      "env": {
        "GITLAB_URL": "https://gitlab.example.com",
        "GITLAB_TOKEN": "glpat-your-token-here"
      }
    }
  }
}
```
</details>

<details>
<summary><strong>Docker / n8n</strong></summary>

```bash
docker compose up -d
```

Or run directly:

```bash
docker build -t gl-mcp .
docker run -p 127.0.0.1:8000:8000 \
  -e GITLAB_URL=https://gitlab.example.com \
  -e GITLAB_TOKEN \
  -e GL_MCP_HTTP_TOKEN \
  gl-mcp
```

`-e NAME` without a value passes the variable from your shell, so no secret is typed
into the command. The container listens off loopback, so `GL_MCP_HTTP_TOKEN` is
required: without it the server refuses to start.

In n8n, add an MCP Client node pointing to `http://localhost:8000/mcp`, with the header
`Authorization: Bearer <GL_MCP_HTTP_TOKEN>`.

</details>

<details>
<summary><strong>Cursor / Windsurf / Other</strong></summary>

gl-mcp uses stdio transport by default — point your client's MCP config to the binary and set `GITLAB_URL` + `GITLAB_TOKEN`.

For HTTP transport: `gl-mcp --transport http --port 8000` (loopback only; see Transport Options to expose it)

</details>

---

## Tools (124)

### Projects & Users
| Tool | Description |
|------|-------------|
| `list_projects` | List accessible projects |
| `get_project` | Project details (stars, forks, topics) |
| `get_project_stats` | Repo size, file counts, language breakdown, binary detection |
| `get_project_events` | Project activity feed with action filter |
| `get_user` | User info by username or ID |
| `search_users` | Find users by name, username, or email |
| `list_members` | Project members with access levels |
| `get_group_members` | All group members including inherited |
| `list_group_projects` | All projects in a group (with subgroups) |
| `list_branches` | List branches, filtered by name |
| `get_stale_branches` | Find merged-but-not-deleted and inactive branches |
| `create_branch` | Create a branch from any ref (default: main) |
| `delete_branch` | Delete a branch (e.g., after merge) |
| `check_branch_protection` | View protected branch settings |
| `update_branch_protection` | Create or update protected branch rules |
| `create_project` | Create a project; namespace by group path or id |
| `transfer_project` | Move a project to another namespace (path or id, validated) |
| `delete_project` | Delete a project — guarded by exact-path confirmation |
| `add_member` | Add a project member by username + role name |
| `add_group_member` | Add a group member (grants all projects in the group) |
| `create_deploy_token` | Create a deploy token; value stored in a masked CI variable or revealed on request |
| `create_project_access_token` | Create a project access token (the only credential that can push from CI); same delivery contract |
| `list_project_access_tokens` | Access tokens with role, scopes, expiry (≤7 days flagged), last use — metadata only |
| `revoke_project_access_token` | Revoke a token — guarded by its exact name |
| `update_project` | CI runner toggles, default branch, visibility, merge method, description |
| `list_deploy_tokens` | List deploy tokens (metadata only) |

### Issues
| Tool | Description |
|------|-------------|
| `search_issues` | Search across projects or groups, filter by state/labels/assignee |
| `get_issue` | Full details with description and comments |
| `create_issue` | Create issue with labels and assignee |
| `update_issue` | Update title, description, state, labels, assignee |
| `add_note` | Add comment to issue or MR |
| `list_labels` | Project labels with colors and issue counts |
| `create_label` | Create label with color and description |
| `get_milestones` | Project milestones with state filter |

### Merge Requests
| Tool | Description |
|------|-------------|
| `list_merge_requests` | List MRs with pipeline status, reviewers; filter by group/state/author/date |
| `create_merge_request` | Smart MR creation: auto-title from branch, auto-description from commits |
| `get_merge_request` | Full MR details with pipeline status and comments |
| `merge_mr` | Merge MR with squash and remove-branch options |
| `rebase_mr` | Trigger MR rebase |
| `close_mr` | Close a merge request without merging |
| `update_merge_request` | Edit an MR's title/description/labels/target branch |
| `get_mr_discussions` | Threaded MR discussions with resolved status |
| `get_mr_turnaround` | Avg/median merge time, per-author and per-merger breakdown |
| `get_mr_dashboard` | Compact group dashboard: open count, avg age, reviewer bottlenecks |
| `get_mr_review_depth` | Comments/discussions per MR, zero-review detection |
| `get_mr_categories` | Classify MRs by branch convention (feature/hotfix/bugfix/chore) |
| `get_mr_timeline` | Decompose merge time into queue vs review phases |
| `get_org_mr_dashboard` | Cross-group MR aggregation with reviewer load |
| `get_cross_instance_dashboard` | Aggregate MR stats across multiple GitLab instances |
| `get_reviewer_velocity` | Per-reviewer first-response time, sorted fastest first |
| `get_review_load` | Review distribution with bus factor warning |
| `get_mr_size_trend` | Weekly MR size trends (files, LOC) with verdict |

### CI/CD Pipelines
| Tool | Description |
|------|-------------|
| `list_pipelines` | List pipelines, filter by status/ref |
| `get_pipeline` | Pipeline details with jobs grouped by stage; pending jobs get a runner check (queued vs never-starting) |
| `get_job_log` | Job log output (tail N lines) |
| `diagnose_job` | Why a failed job could not connect to a server, which runners can, and what fixes it |
| `fix_job_runner` | Open a merge request pinning the job to a runner tag its logs prove; never merges |
| `get_mr_pipelines` | List all pipelines for a specific MR |
| `retry_pipeline` | Retry a failed pipeline |
| `cancel_pipeline` | Cancel a running pipeline |
| `get_ci_variables` | List CI/CD variable keys and metadata (never values) |
| `set_ci_variable` | Create a CI/CD variable (masked/protected flags) |
| `update_ci_variable` | Update a CI/CD variable |
| `delete_ci_variable` | Delete a CI/CD variable |
| `analyze_pipeline_failures` | Pipeline health for a project or group, separating operator/scheduled runs from development CI |
| `list_project_runners` | Runners that can take a project's jobs; tells "no runner can run this" apart from a busy queue |
| `create_pipeline_schedule` | Create a schedule; the ref is validated first (GitLab silently never fires one on a missing ref) |
| `list_runners` | Instance-wide runner inventory: versions vs instance, state, platform, last contact, scope |
| `create_pipeline` | Start a pipeline on a ref with variables; explains a pipeline GitLab refuses to create |
| `lint_ci_config` | CI Lint for a ref, or for YAML before committing it |
| `play_pipeline_schedule` | Run a schedule now, to prove it once instead of waiting an interval |
| `list_pipeline_schedules` | Schedules with next run and owner; flags ones that will never run (blocked or missing owner) |
| `update_pipeline_schedule` | Change description, ref, cron, timezone, active — new ref/cron validated as on creation |
| `delete_pipeline_schedule` | Delete a schedule |
| `set_pipeline_schedule_variable` | Create or update a schedule variable (value never echoed) |
| `delete_pipeline_schedule_variable` | Delete a schedule variable |
| `audit_ci_security` | CI exposure audit: credentials written into CI files (root + local includes, commented-out ones too), unredactable secret-shaped variables, debug tracing, floating images, unpinned remote scripts — names, locations and lengths only, never values |
| `audit_dependencies` | Known vulnerabilities in pinned dependencies across a project or group: lockfiles (incl. `go.mod`, Swift `Package.resolved`, Gradle catalogs) read over the API, matched against OSV.dev; one row per package with worst severity, merged advisories, the version that fixes them all, runtime vs dev, and what could not be audited. `min_severity`, `summary_only` |
| `get_vulnerability` | One advisory by id (CVE, GHSA, RUSTSEC, GO, PYSEC): severity, affected packages, fixed versions, references |

### Commits & Code Review
| Tool | Description |
|------|-------------|
| `list_commits` | Commits by branch/author/date, grouped by author |
| `get_commit_diff` | Commit diff with smart filtering and language grouping |
| `get_commit_refs` | List branches/tags containing a commit |
| `get_blame` | Who last changed each line and in which commit — a line window over the API, no clone |
| `get_merge_base` | Common ancestor of two or more refs: where they diverged |
| `revert_commit` | Create revert commit on target branch |
| `get_mr_changes` | MR unified diff with smart filtering |
| `get_file_content` | File content at any branch/tag/SHA |
| `compare_developers` | Side-by-side: LOC, MRs, reviews, merge time, review matrix |
| `get_user_activity` | Developer daily activity across all projects and instances |
| `get_team_activity` | Multiple users in one call (from teams.json or comma-separated) |
| `get_group_activity` | Auto-discover group members and aggregate activity |
| `get_team_timezone` | UTC peak hour analysis with timezone heuristic and weekend % |
| `get_code_hotspots` | Most frequently changed files across recent commits |

### Repository
| Tool | Description |
|------|-------------|
| `search_code` | Search code with regex, returns file paths and snippets |
| `get_languages` | Project language breakdown with visual bars |
| `get_tree` | Repository directory listing (recursive optional) |
| `compare_branches` | Compare two refs with commit and file lists |
| `list_tags` | Tags/releases with commit info |
| `get_mr_approvals` | MR approval status: who approved, how many remaining |
| `get_approval_rules` | Project-level approval rules configuration |
| `get_contributors` | All-time contributor stats (commits, LOC per person) |
| `list_environments` | Environments with last deployment info |
| `get_deploy_frequency` | DORA metric: deploys per day by environment and deployer |
| `update_file` | Create/update file with branch protection and auto-MR |
| `commit_files` | Several files in one commit on a feature branch, optional MR; lints `.gitlab-ci.yml` changes |

### Code Quality & Lint
| Tool | Description |
|------|-------------|
| `analyze_file` | File metrics: lines, functions, nesting depth, complexity grade (A–F) |
| `analyze_project` | Batch quality analysis: per-file scores, grade distribution, top issues |
| `validate_commit` | Regex-based commit validation against 41 coding rules |
| `validate_mr` | Validate all commits in an MR |
| `validate_mr_changes` | Validate full MR unified diff (catches squashed MR issues) |
| `validate_project_commits` | Bulk commit message validation: conventional format, ticket refs |
| `list_rules` | Show available rules by language |

### Teams & HTML Reports
| Tool | Description |
|------|-------------|
| `list_teams` | Show configured teams from `~/.gl-mcp/teams.json` |
| `save_team` | Create/update team config |
| `generate_dev_report` | HTML developer report with auto-observations and Export PDF |
| `generate_team_report` | HTML team comparison with review matrix, MR sizes, process issues |
| `generate_project_report` | HTML project quality report with grade distribution, commit quality |

### AI Adoption & Spec Audit
| Tool | Description |
|------|-------------|
| `get_ai_adoption` | Org-wide AI-tooling adoption scan: active vs configured per team; also one GitHub repo by link, optional `author` |
| `generate_ai_adoption_report` | HTML adoption report (AI-Active/Configured axes, evidence links) |
| `audit_spec_drift` | Audit a documented spec against the repo (routes, versions, security) |
| `generate_spec_audit_report` | HTML spec-drift report for a project |
| `sweep_spec_audit` | Audit several specs concurrently |
| `generate_sweep_report` | HTML cross-team spec-drift sweep report |
| `audit_readmes` | Scan a group (with subgroups) for missing / small / Russian-Cyrillic READMEs |

### GitHub repositories

Many read tools also work on a GitHub repository. Pass its link as `project_id`:

```
list_merge_requests(project_id="https://github.com/owner/repo", state="merged")
audit_dependencies(project_id="https://github.com/owner/repo")
```

Covered: files, commits, branches, tags, pull requests, issues, commit and code checks,
the dependency audit and the AI adoption scan. It is read-only and takes one repository
per call. Other tools refuse a GitHub link, and an answer built on incomplete data says
so first.

---

## Token Optimization

Diffs can be large. Three levels of compression:

```
# 1. Summary only (~10x smaller) — scan first
get_commit_diff(sha="abc123", summary_only=true)

# 2. Single file — drill into what matters
get_commit_diff(sha="abc123", file="AuthController.php")

# 3. Global compact mode — strip all markdown
GITLAB_COMPACT=1
```

`summary_only` is available on: `list_merge_requests`, `list_commits`, `get_commit_diff`, `get_mr_changes`, `compare_developers`, `get_mr_dashboard`, `get_mr_review_depth`, `get_mr_timeline`, `analyze_project`, `audit_dependencies`.

### Smart Filtering

Automatically skips lockfiles and generated code:
- `package-lock.json`, `yarn.lock`, `composer.lock`, `go.sum`, `Cargo.lock`
- `vendor/`, `node_modules/`, `dist/`, `build/`
- `.min.js`, `.min.css`, `.map`, `.pb.go`

Language detection for 25+ languages including PHP, Go, Kotlin, Swift, TypeScript, Rust, Python, and more.

---

## Configuration

### Environment Variables

| Variable | Required | Description |
|----------|----------|-------------|
| `GITLAB_URL` | Yes | GitLab instance URL |
| `GITLAB_TOKEN` | Yes | Personal access token (`api` or `read_api` scope) |
| `GITLAB_COMPACT` | No | Strip markdown formatting (`1`/`true`/`yes`) |
| `GITLAB_READ_ONLY` | No | Disable write tools (`1`/`true`/`yes`) |
| `DISABLED_TOOLS` | No | Comma-separated tools to disable |
| `GITLAB_TOOLSET` | No | `full` (default), `core` (~30 everyday dev tools), or an explicit comma-separated tool list. Pruned tools are absent from `tools/list` itself, cutting the schema payload ~70% in `core` — useful for MCP clients that load all tool schemas up front |
| `SENTRY_DSN` | No | Sentry DSN for error tracking |
| `GITLAB_ALLOW_HTTP` | No | Allow non-HTTPS URLs |
| `GL_MCP_HTTP_TOKEN` | HTTP off loopback | Bearer token clients must send; required when `--host` is not loopback |
| `GL_MCP_ALLOWED_HOSTS` | No | HTTP off loopback: comma-separated `Host` values to accept |
| `OSV_API_URL` | No | OSV mirror for dependency audits (default: public api.osv.dev) |
| `GITHUB_TOKEN` | No | Read-only token for private GitHub repositories; public ones work without it, at a low hourly limit |
| `WPVULN_API_URL` | No | WPVulnerability mirror for WordPress components in dependency audits (default: public www.wpvulnerability.net) |
| `ENDOFLIFE_API_URL` | No | endoflife.date mirror for infrastructure end-of-life checks (default: public endoflife.date) |

### Multi-Instance

```json
{
  "env": {
    "GITLAB_INSTANCES": "main,staging",
    "GITLAB_MAIN_URL": "https://gitlab.example.com",
    "GITLAB_MAIN_TOKEN": "glpat-xxx",
    "GITLAB_STAGING_URL": "https://staging.gitlab.example.com",
    "GITLAB_STAGING_TOKEN": "glpat-yyy"
  }
}
```

Pass `instance="staging"` to any tool. URLs auto-resolve to the correct instance. `get_user_activity` queries all instances when none specified.

### Transport Options

| Flag | Description |
|------|-------------|
| *(default)* | stdio — for Claude Code, Copilot, Cursor |
| `--transport http` | HTTP/SSE — for n8n, web clients, Docker |
| `--port 8000` | Port for HTTP transport (default: 8000) |
| `--host 127.0.0.1` | Address to bind (default: loopback). Any other address requires `GL_MCP_HTTP_TOKEN` |

Every tool runs with the server's GitLab token, write tools included, so the HTTP
listener is guarded:
- On loopback (the default), only loopback `Host` headers are accepted, which blocks
  DNS rebinding from a browser.
- Off loopback, `GL_MCP_HTTP_TOKEN` is mandatory. Clients send
  `Authorization: Bearer <token>`, and without the variable the server refuses to
  start. `GL_MCP_ALLOWED_HOSTS` (comma-separated) can also restrict the accepted
  `Host` values.

### One-shot CLI reports (cron/CI)

### Headless: any tool from the command line

For cron jobs, CI steps and bots: call one tool and exit, without an MCP client.

```bash
gl-mcp tools                                   # every tool, one per line (--json: full schemas)
gl-mcp run list_pipelines project_id=g/p status=failed per_page=5
gl-mcp run get_pipeline project_id=g/p pipeline_id=1234 --json
echo '{"project_id":"g/p","ref_name":"main"}' | gl-mcp run lint_ci_config --args -
```

- `key=value` pairs are typed by the tool's schema (integers, booleans, JSON for
  arrays and objects); an unknown key or a missing required one is refused, with the
  valid keys listed.
- `--json` prints one object: `{"tool", "args", "ok", "text"}`. `--timeout` (default
  `5m`) bounds the call.
- Exit codes: `0` success, `1` the tool reported an error, `2` usage or configuration
  error, `3` findings at or above `--fail-on` (below). Logs go to stderr; stdout holds
  only the result.
- `--fail-on critical|high|medium|low` (with `audit_dependencies` only) makes a
  scheduled job fail on a finding: exit `3` when any vulnerable package's worst
  advisory is at or above that severity, `0` when none is. The report is printed
  either way; under `--json` the record adds `"fail_on"` and `"at_or_above"` (the
  count). Unrated advisories never trip it; `min_severity` only filters the table,
  not the count. `summary_only=true` is refused (it has no per-severity counts), and
  a report the count cannot be read from fails closed with `1`.

  ```bash
  gl-mcp run audit_dependencies group_path=acme --fail-on high || exit $?
  ```
- The same gating as a session applies: with `GITLAB_READ_ONLY=1` write tools do not
  exist, and `DISABLED_TOOLS` / `GITLAB_TOOLSET` prune the list.

The call goes through the real server and MCP protocol in-process, so a tool is
available headless the day it is added. Same interface as the Slack MCP server's
headless mode.

### Report flags

Same engines as the MCP tools, printed to stdout for scheduled email jobs:

```bash
gl-mcp --adoption-report GROUP|GITHUB_URL [--days 30] [--gl-instance NAME] > ai.html
gl-mcp --dependency-audit GROUP [--previous last.json] [--snapshot-out now.json] \
       [--full-out full.html] [--max-projects 200] [--gl-instance NAME] > body.html
```

`--dependency-audit` writes a weekly email: what is new and fixed since the previous
snapshot, repositories ranked by exposure, and coverage gaps. The body leaves out the
full finding list (Gmail clips bodies over ~102 KB); `--full-out` has everything, for
the attachment. The snapshot carries the subject line and is next week's `--previous`.

Besides package advisories and end-of-life infrastructure, the same run reports
**credentials written into CI files** (ADR 077) as a **separate email** (ADR 079):
`--ci-out ci.html` writes it, `--ci-previous` / `--ci-snapshot-out` give it its own
week-over-week memory, and its subject sits in that snapshot. It is meant for the
few people who rotate credentials, not the dependency list, so the dependency email
carries none of it. It covers literal passwords and tokens in
`.gitlab-ci.yml` and the CI YAML under `.gitlab/` or `ci/` — assignments, auth
headers, `--password` flags, `user:password@` URLs and well-known key formats. Values
are never shown: file, line, key and length only. A live one is HIGH and counts as
new and urgent the week it appears; a commented-out one is MEDIUM (it is still in
history). The remedy is rotation first, then a masked, protected CI variable.
Its subject has the same three forms as the dependency one (`baseline`,
`N new live`, `nothing new live`), so a mid-week job can send it only when a new
live one appears.

The same email lists **secret CI/CD variables that are not masked**, set on a project or on a group above it (ADR 080):
stored correctly, outside the repository, but printed in full if a job echoes one.
The check looks at each value without keeping it (references, booleans, paths and
empty values are skipped; multi-line values are key material for a file-type
variable; JSON cannot be masked), groups one value stored in several projects, and
notes which are unprotected and so readable from any branch's pipeline.

They are listed **one row per credential, not per line** (ADR 078): a value copied
into several files or repositories is one rotation, so the email names it once with
every place it is written. Copies are matched within a single run by hashing each
value with a key drawn at random when the process starts and never stored, so no
fingerprint outlives the run or can be compared with anything else. When a line
disappears the email says so and asks for rotation: git history still has the value.

`GROUP` may list several groups (`a,b`), or be `*` for every top-level group the
token can see, with `-name` to exclude one (`'*,-sandbox'`).

### Required Token Scopes

| Scope | Needed for |
|-------|-----------|
| `read_api` | All read tools (minimum) |
| `api` | Write tools (`create_issue`, `create_merge_request`, etc.) |
| `read_user` | `get_user_activity` |
| `read_repository` | `get_file_content`, `get_commit_diff` |

---

## Architecture

- **Single binary** — ~9MB, zero runtime dependencies
- **Frozen config** — env vars parsed once at startup
- **Multi-instance resolver** — domain auto-detection from URLs
- **Response cache** — 60s TTL for user/project lookups, auto-eviction
- **Rate limit retry** — HTTP 429 with Retry-After header, up to 3 attempts
- **Analytics logging** — `~/.gl-mcp/analytics.log` (JSON, safe params only)
- **Sentry integration** — optional error tracking with PII scrubbing

### Stack

| Crate | Purpose |
|-------|---------|
| [rmcp](https://github.com/modelcontextprotocol/rust-sdk) | MCP protocol (stdio + HTTP) |
| [axum](https://github.com/tokio-rs/axum) | HTTP server for n8n/Docker |
| [reqwest](https://crates.io/crates/reqwest) | HTTP client with connection pooling |
| [tokio](https://tokio.rs) | Async runtime |
| [serde](https://serde.rs) / [schemars](https://crates.io/crates/schemars) | JSON + schema generation |

---

## Development

```bash
make test        # cargo test -- --test-threads=1 (env-var tests need one thread)
cargo clippy --all-targets
```

- **Functional core, I/O shell.** Report and analysis tools fetch in a thin async
  function and hand plain data to a pure renderer, so every threshold, score and
  table is tested on values — no mock servers, no network.
- **Golden masters.** Each report renderer's full output is pinned under
  `tests/golden/` (today's date and the crate version are normalised). After an
  intended output change, regenerate with `UPDATE_GOLDEN=1 cargo test --lib` and
  review the snapshot diff like code.
- **Rule-file gate.** Every lint rule file must parse and every pattern must compile
  under the linear-time `regex` crate; a rule that cannot match fails the build
  instead of shipping dead.
- **Errors are typed.** Caller mistakes return `Error::UserInput` and surface as MCP
  tool errors (`isError`), never as success text, and stay out of Sentry.
- **Tested against an outage.** `tests/e2e_protocol.rs` runs the real server
  in-process behind a real MCP client. GitLab points at a closed local port, and
  every tool is called with arguments derived from its own schema. Each must answer
  without panicking or hanging, and none may report success. The same run snapshots
  the public tool surface (`tests/golden/tool_surface.json`).
- **Properties, not just examples.** `src/proptests.rs` checks invariants over
  generated input: escaping, truncation, redaction, scoring.
- **Mutation testing.** `cargo mutants -j 1 --re '<fn names>' -- --lib -- --test-threads=1`
  grades tests on a chosen area. Keep it narrow and single-job: a full run is CPU-heavy.

## Versioning

As of **1.0.0** the tool surface is a [semver](https://semver.org) contract:
tool names, parameters, and output shapes are stable. New tools and new
optional parameters bump the **minor** version; anything that renames a tool,
removes a parameter, or changes semantics bumps the **major** version with a
deprecation note in the changelog. Internal changes (performance, refactors,
dependency updates) bump the **patch** version.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines.

## License

[MIT](LICENSE)
