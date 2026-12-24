# gl-mcp

GitLab MCP server. Rust, single binary, 124 tools.

## Build & Test

```bash
cargo build --release          # binary: target/release/gl-mcp (~9MB)
cargo test -- --test-threads=1 # env var tests must run single-threaded
UPDATE_GOLDEN=1 cargo test --lib  # regenerate tests/golden/ after an intended report change
```

## Architecture

```
src/
├── main.rs          # Entry point: stdio (default) or HTTP transport; `run`/`tools` → headless
├── headless.rs      # Headless mode (ADR 076): `gl-mcp run <tool> key=value…` via in-process MCP
├── lib.rs           # Library crate (for tests)
├── server/          # rmcp tool registration: mod.rs (struct, macros, router), one #[tool_router] file per area
├── params/          # All parameter structs (serde + schemars), one file per group of areas
├── config.rs        # Env var config (GITLAB_URL, GITLAB_TOKEN, etc.)
├── client.rs        # GitLab API HTTP client (reqwest, caching, retry, pagination)
├── github/          # GitHub answered in GitLab's shape behind the client (ADR 096): mod.rs routes, shape.rs mapping
├── resolver.rs      # Multi-instance resolution (domain auto-detect from URLs)
├── logging.rs       # Analytics + Sentry integration
├── error.rs         # Error types
├── http_guard.rs    # HTTP transport policy: loopback default, mandatory bearer token off loopback
├── teams.rs         # teams.json management
└── tools/
    ├── mod.rs           # WRITE_TOOLS list, is_tool_enabled()
    ├── users.rs         # shared user resolution (hard/soft) + access-level parsing
    ├── docs.rs          # audit_readmes: org-wide README coverage/quality scan
    ├── projects/     # list_projects, get_project, create/transfer/delete_project, list_members, list_branches, get_user, create/delete_branch
    ├── issues.rs        # search/get/create/update_issue, add_note (group-scoped search)
    ├── merge_requests/ # list/get/create/update MRs, turnaround, dashboard, review depth, timeline, categories
    ├── pipelines/    # list/get pipelines, get_job_log, retry/cancel, get_mr_pipelines; diagnose.rs: diagnose_job / fix_job_runner (ADR 095)
    ├── commits/      # list_commits, diffs, file_content, user/team/group activity, compare_developers
    ├── repository/   # search_code, tree, languages, tags, branches, environments, deploy_frequency, project_stats
    ├── adoption/     # AI adoption scan of a group, a project or one GitHub repo (ADR 094)
    ├── reports/      # HTML reports: dev, team, project (with auto-observations, print CSS)
    ├── lint/         # validate_commit/mr/mr_changes, analyze_file/project, validate_project_commits
    ├── dependencies/ # audit_dependencies / get_vulnerability: lockfile parsers, advisory merge, upgrade targets, OSV.dev
    ├── ci_exposure/   # literal credentials in CI files (ADR 077): pure detector, never keeps a value
    ├── infra.rs         # infrastructure end of life: image/Terraform parsers, endoflife.date, GitLab self-check
    ├── dep_report/   # weekly dependency-CVE email (--dependency-audit CLI): snapshot, diff, exposure ranking
    ├── encoding.rs      # base64 file payload decoding (base64 crate; malformed = error)
    └── stats.rs         # shared numeric helpers (median)
```

## File size

No Rust file over 1000 lines (ADR 085; enforced by `tests/source_hygiene.rs`).
A large module is a directory: `mod.rs` keeps types, impls and macros; free
functions live in `fetch.rs` (API calls), `logic.rs` (pure) and `render.rs`
(report text), each re-exported so public paths do not change; tests in `tests.rs`.

## Key Patterns

- **`tool_call!` macro** — wraps every tool with analytics logging + compact mode + size warnings
- **`write_guard!` macro** — blocks write tools in read-only mode
- **`summary_only` param** — compact 1-3 line responses for token efficiency
- **Response cache** — 60s TTL for user/project lookups, auto-eviction at 500 entries
- **Rate limit retry** — HTTP 429 retry with Retry-After header, up to 3 attempts
- **`get_all_pages`** — generic pagination helper for multi-page GitLab API responses
- **Multi-instance** — auto-discovers all configured instances for user activity queries

## Env Vars

| Var | Required | Notes |
|-----|----------|-------|
| `GITLAB_URL` | yes | Instance URL |
| `GITLAB_TOKEN` | yes | PAT with `read_api` minimum |
| `GITLAB_COMPACT` | no | `1` strips markdown from all responses |
| `GITLAB_READ_ONLY` | no | `1` blocks write tools |
| `DISABLED_TOOLS` | no | Comma-separated tool names |
| `GITLAB_TOOLSET` | no | `full` (default), `core` (~30 everyday tools), or explicit tool list — prunes tools/list itself |
| `GITLAB_INSTANCES` | no | Multi-instance: comma-separated names |
| `SENTRY_DSN` | no | Sentry error tracking |
| `OSV_API_URL` | no | OSV mirror for dependency audits (default public api.osv.dev) |
| `GITHUB_TOKEN` | no | Private GitHub repositories (ADR 096); never a tool argument |
| `WPVULN_API_URL` | no | WPVulnerability mirror for WordPress components in dependency audits (default public www.wpvulnerability.net) |
| `ENDOFLIFE_API_URL` | no | endoflife.date mirror for infrastructure end-of-life checks (default public endoflife.date/api) |
| `GL_MCP_HTTP_TOKEN` | HTTP off loopback | Bearer token for `--transport http`; mandatory unless `--host` is loopback (default) |
| `GL_MCP_ALLOWED_HOSTS` | no | HTTP off loopback: comma-separated `Host` values to accept |

## Headless mode

`gl-mcp tools [--json]` and `gl-mcp run <tool> [key=value ...] [--args JSON|-] [--json] [--timeout 5m]`
call the real server through an in-process MCP client (ADR 076): no per-tool wiring,
same gating. Exit 0 ok / 1 tool error / 2 usage error / 3 `--fail-on` findings
(`audit_dependencies` only, ADR 090). Tests: `tests/headless.rs`.

## Adding a New Tool

1. Add function in `src/tools/<module>.rs` — returns `Result<String>`; caller mistakes are `Err(Error::user_input(..))`, never `Ok("**Error:** ..")`; keep fetching in the async fn and rendering in a pure fn
2. Add param struct in the matching `src/params/<group>.rs` with `#[derive(Debug, Deserialize, JsonSchema)]`
3. Add `#[tool]` method in the matching `src/server/<area>.rs` using `tool_call!` macro
4. If write tool: add to `WRITE_TOOLS` in `mod.rs` + add `write_guard!` in method
5. If it should work on GitHub: add it to `github::TOOLS` and to the table in `src/server/github_tests.rs`
6. Run `cargo test -- --test-threads=1`

## Branch Workflow

- `main` — protected, releases tagged here
- `dev` — active development
