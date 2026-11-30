//! MCP server handler — wires GitLab tools to rmcp.
//!
//! Parameter structs are in `src/params.rs`.

use rmcp::{
    ErrorData as McpError, ServerHandler,
    handler::server::wrapper::Parameters,
    model::{
        CallToolResult, ContentBlock as Content, Implementation, ProtocolVersion,
        ServerCapabilities, ServerConfig,
    },
    tool, tool_handler, tool_router,
};

use crate::client::GitLabClient;
use crate::config::Config;
use crate::logging::ToolTimer;
use crate::params::*;
use crate::resolver::Resolver;
use crate::teams::Teams;
use crate::tools;

/// The MCP server.
#[derive(Clone)]
pub struct GlMcpServer {
    resolver: std::sync::Arc<Resolver>,
    config: std::sync::Arc<Config>,
    /// Async mutex: `save_team` holds it across the file write so concurrent saves
    /// land in order, and a tokio mutex may be held across `.await`.
    teams: std::sync::Arc<tokio::sync::Mutex<Teams>>,
    tool_router: rmcp::handler::server::tool::ToolRouter<Self>,
}

// ─── Helpers ───

/// Parse human-readable period into hours.
pub(crate) fn parse_period(period: &str) -> u32 {
    let p = period.trim().to_lowercase();
    match p.as_str() {
        "today" => {
            let now = chrono::Utc::now();
            let midnight = now.date_naive().and_time(chrono::NaiveTime::MIN);
            let diff = now.naive_utc() - midnight;
            diff.num_hours().max(1) as u32
        }
        "yesterday" => {
            let now = chrono::Utc::now();
            let yesterday_midnight = (now - chrono::Duration::days(1))
                .date_naive()
                .and_time(chrono::NaiveTime::MIN);
            let diff = now.naive_utc() - yesterday_midnight;
            diff.num_hours().max(1) as u32
        }
        "week" => {
            let now = chrono::Utc::now();
            use chrono::Datelike;
            let weekday = now.weekday().num_days_from_monday();
            let monday = now - chrono::Duration::days(weekday as i64);
            let monday_midnight = monday.date_naive().and_time(chrono::NaiveTime::MIN);
            let diff = now.naive_utc() - monday_midnight;
            diff.num_hours().max(1) as u32
        }
        _ if p.ends_with('d') => p.trim_end_matches('d').parse::<u32>().unwrap_or(1) * 24,
        _ if p.ends_with('h') => p.trim_end_matches('h').parse::<u32>().unwrap_or(24),
        _ => p.parse::<u32>().unwrap_or(24),
    }
}

fn resolve_client<'a>(
    resolver: &'a Resolver,
    instance: &Option<String>,
    id: &str,
) -> std::result::Result<&'a GitLabClient, McpError> {
    resolver
        .resolve(instance.as_deref().unwrap_or(""), id)
        .map_err(|e| McpError::internal_error(e.to_string(), None))
}

/// Strip markdown formatting from prose to save tokens in compact mode.
///
/// Content inside fenced code blocks (``` or ~~~) is left **byte-for-byte
/// untouched** — file contents, job logs, and diffs are returned through such
/// fences, and stripping `#`/`**` there would corrupt the data (e.g. turn a
/// commented `# RUN ...` into an apparent active instruction, or flatten a
/// markdown file's headings).
pub(crate) fn strip_markdown(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            out.push(line.to_string());
            continue;
        }
        if in_fence {
            // Never alter fenced content (file reads, logs, diffs).
            out.push(line.to_string());
            continue;
        }
        // Prose: strip bold/underline emphasis and ATX heading markers.
        let mut l = line.replace("**", "").replace("__", "");
        if let Some(s) = l.strip_prefix("### ") {
            l = s.to_string();
        } else if let Some(s) = l.strip_prefix("## ") {
            l = s.to_string();
        } else if let Some(s) = l.strip_prefix("# ") {
            l = s.to_string();
        }
        // Collapse consecutive blank lines in prose only.
        if l.is_empty() && out.last().map(|p| p.is_empty()).unwrap_or(false) {
            continue;
        }
        out.push(l);
    }
    out.join("\n")
}

/// Guard: block write tools in read-only mode.
macro_rules! write_guard {
    ($self:expr, $name:literal) => {
        if $self.config.read_only && crate::tools::WRITE_TOOLS.contains(&$name) {
            return Ok(CallToolResult::error(vec![Content::text(format!(
                "Tool '{}' is disabled in read-only mode (GITLAB_READ_ONLY=1)",
                $name
            ))]));
        }
        if !crate::tools::is_tool_enabled($name, false, &$self.config.disabled_tools) {
            return Ok(CallToolResult::error(vec![Content::text(format!(
                "Tool '{}' is disabled via DISABLED_TOOLS",
                $name
            ))]));
        }
    };
}

const RESPONSE_SIZE_WARN: usize = 15000;

/// Parameters that genuinely make a response smaller, most effective first.
///
/// Paired with the phrasing shown to the caller. Order is the advice order.
const SHRINK_LEVERS: &[(&str, &str)] = &[
    ("summary_only", "`summary_only=true`"),
    ("pattern", "`pattern` to return only matching lines"),
    ("start_line", "`start_line`/`end_line` to read one window"),
    ("tail", "a smaller `tail`"),
    ("max_logs", "a smaller `max_logs`"),
    ("per_page", "a smaller `per_page`"),
    ("max_results", "a smaller `max_results`"),
    ("days", "a shorter `days` window"),
];

/// Which shrink levers a tool actually has, read from its own parameter schema.
///
/// Derived rather than listed on purpose. The warning this feeds used to recommend
/// `summary_only` on every oversized response, including the ~87 of 106 tools that
/// have no such parameter — the server describing itself inaccurately, which is the
/// defect class ADR 049 and ADR 053 were both about. Any hand-kept table beside the
/// param structs drifts straight back into it; the schema cannot, because it is the
/// same thing the tool advertises to the caller.
///
/// Only reached when a response is already oversized, so the schema build is off the
/// hot path.
pub(crate) fn shrink_hints_for<T: schemars::JsonSchema>(_probe: &T) -> String {
    let schema = schemars::schema_for!(T);
    let Ok(value) = serde_json::to_value(&schema) else {
        return String::new();
    };
    let Some(props) = value.get("properties").and_then(|p| p.as_object()) else {
        return String::new();
    };
    let hints: Vec<&str> = SHRINK_LEVERS
        .iter()
        .filter(|(name, _)| props.contains_key(*name))
        .map(|(_, phrasing)| *phrasing)
        .collect();
    hints.join(", or ")
}

/// Tool call wrapper: handles compact mode, size warnings, analytics logging.
macro_rules! tool_call {
    // No params in scope: warn without naming parameters we cannot verify exist.
    ($self:expr, $name:literal, $body:expr) => {
        tool_call!($self, $name, $body, String::new())
    };
    ($self:expr, $name:literal, $body:expr, $hints:expr) => {{
        let timer = ToolTimer::start($name, None);
        match $body {
            Ok(text) => {
                timer.finish("ok", text.len(), None);
                let mut output = if $self.config.compact { strip_markdown(&text) } else { text };
                if output.len() > RESPONSE_SIZE_WARN {
                    let kb = output.len() / 1024;
                    // Evaluated only here, so the schema build never runs on the
                    // common path.
                    let hints: String = $hints;
                    let advice = if hints.is_empty() {
                        "This tool has no parameter that narrows its output — fetch a narrower target instead.".to_string()
                    } else {
                        format!("To return less, use {hints}.")
                    };
                    output = format!(
                        "*Warning: Large response ({kb}KB). {advice}*\n\n{output}"
                    );
                }
                Ok(CallToolResult::success(vec![Content::text(output)]))
            }
            Err(e) => {
                let msg = e.short_message();
                // Typed classification: user-input errors report as "user_error",
                // which the Sentry layer never captures (only "error" is) — no
                // message-wording heuristics involved.
                let status = if e.is_user_error() { "user_error" } else { "error" };
                timer.finish(status, 0, Some(msg.clone()));
                Ok(CallToolResult::error(vec![Content::text(msg)]))
            }
        }
    }};
}

/// Collapses the standard tool body: resolve client + dispatch via `tool_call!`.
///
/// Usage:
/// ```ignore
/// simple_tool!(self, p, "tool_name", &p.project_id, |client|
///     tools::projects::get_project(client, &p.project_id).await
/// )
/// ```
///
/// - `$id` is the identifier passed to `resolve_client` (used to auto-detect instance
///   from URLs that contain a project/group path). Pass `""` when no identifier applies.
/// - `$client` is the binding for the resolved `&GitLabClient` inside the body.
macro_rules! simple_tool {
    ($self:expr, $p:expr, $name:literal, $id:expr, |$client:ident| $body:expr) => {{
        let $client = resolve_client(&$self.resolver, &$p.instance, $id)?;
        tool_call!($self, $name, $body, shrink_hints_for(&$p))
    }};
}

// ─── Tool registration ───

#[tool_router]
impl GlMcpServer {
    pub fn new(config: Config) -> Self {
        let resolver = std::sync::Arc::new(Resolver::new(&config));
        let teams = Teams::load();
        let team_count = teams.list().len();
        if team_count > 0 {
            eprintln!("Loaded {} teams from teams.json", team_count);
        }
        let tool_router = Self::build_router(&config);
        Self {
            resolver,
            config: std::sync::Arc::new(config),
            teams: std::sync::Arc::new(tokio::sync::Mutex::new(teams)),
            tool_router,
        }
    }

    /// Build the tool router, pruned to what this configuration exposes.
    ///
    /// Pruning at construction (rather than gating at call time) means the
    /// removed tools are absent from `tools/list` itself — the schema tokens
    /// are actually saved, and the model never sees tools it cannot call.
    /// Three filters share the mechanism:
    /// - GITLAB_TOOLSET ("core" or an explicit list) — profile allowlist
    /// - DISABLED_TOOLS — per-tool denylist
    /// - GITLAB_READ_ONLY — hides WRITE_TOOLS
    /// The call-time guards (`write_guard!`) remain as defense in depth.
    fn build_router(config: &Config) -> rmcp::handler::server::tool::ToolRouter<Self> {
        let mut router = Self::tool_router();
        let allowlist = tools::toolset_allowlist(&config.toolset);

        if let Some(ref allowed) = allowlist {
            // Warn about allowlist entries that match no tool — catches typos
            // and stale names when tools get renamed.
            for name in allowed {
                if !router.has_route(name) {
                    eprintln!("gl-mcp: GITLAB_TOOLSET names unknown tool '{name}' (ignored)");
                }
            }
        }

        let all_names: Vec<String> = router
            .list_all()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        let total = all_names.len();
        for name in &all_names {
            let in_toolset = allowlist
                .as_ref()
                .map(|allowed| allowed.iter().any(|a| a == name))
                .unwrap_or(true);
            if !in_toolset
                || !tools::is_tool_enabled(name, config.read_only, &config.disabled_tools)
            {
                router.remove_route(name);
            }
        }

        let exposed = router.list_all().len();
        if exposed < total {
            eprintln!(
                "gl-mcp: toolset '{}' — exposing {exposed}/{total} tools (read_only={}, {} disabled)",
                config.toolset,
                config.read_only,
                config.disabled_tools.len()
            );
        }
        router
    }

    // ─── Projects ───

    #[tool(description = "List GitLab projects accessible to the authenticated user")]
    async fn list_projects(
        &self,
        Parameters(p): Parameters<ListProjectsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_projects", "", |client| {
            tools::projects::list_projects(
                client,
                p.search.as_deref().unwrap_or(""),
                p.per_page.unwrap_or(20),
            )
            .await
        })
    }

    #[tool(description = "Get detailed info about a GitLab project")]
    async fn get_project(
        &self,
        Parameters(p): Parameters<GetProjectParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_project", &p.project_id, |client| {
            tools::projects::get_project(client, &p.project_id).await
        })
    }

    #[tool(description = "List members of a GitLab project")]
    async fn list_members(
        &self,
        Parameters(p): Parameters<ListMembersParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_members", "", |client| {
            tools::projects::list_members(client, &p.project_id).await
        })
    }

    #[tool(description = "List all projects in a GitLab group (including subgroups)")]
    async fn list_group_projects(
        &self,
        Parameters(p): Parameters<ListGroupProjectsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_group_projects", "", |client| {
            tools::commits::list_group_projects(client, &p.group_path, p.per_page.unwrap_or(200))
                .await
        })
    }

    #[tool(
        description = "Create a new GitLab project. Optionally place in a group via namespace_id. Returns project URL, ID, and default branch."
    )]
    async fn create_project(
        &self,
        Parameters(p): Parameters<CreateProjectParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "create_project");
        simple_tool!(self, p, "create_project", "", |client| {
            tools::projects::create_project(
                client,
                &p.name,
                p.path.as_deref().unwrap_or(""),
                p.namespace_id,
                p.namespace.as_deref().unwrap_or(""),
                p.visibility.as_deref().unwrap_or("private"),
                p.default_branch.as_deref().unwrap_or("main"),
                p.description.as_deref().unwrap_or(""),
                p.initialize_with_readme.unwrap_or(true),
            )
            .await
        })
    }

    #[tool(
        description = "Transfer a project to a different namespace/group. `namespace` accepts a full group path like 'my-org/devops' or a numeric group id (resolved & validated). Non-destructive move — no data loss."
    )]
    async fn transfer_project(
        &self,
        Parameters(p): Parameters<TransferProjectParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "transfer_project");
        simple_tool!(self, p, "transfer_project", &p.project_id, |client| {
            tools::projects::transfer_project(client, &p.project_id, &p.namespace).await
        })
    }

    #[tool(
        description = "Delete a project (IRREVERSIBLE). Requires confirm_full_path to exactly match the project's path_with_namespace as a safety check against deleting the wrong project."
    )]
    async fn delete_project(
        &self,
        Parameters(p): Parameters<DeleteProjectParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "delete_project");
        simple_tool!(self, p, "delete_project", &p.project_id, |client| {
            tools::projects::delete_project(client, &p.project_id, &p.confirm_full_path).await
        })
    }

    #[tool(
        description = "Add a member to a project. `user` is a username (leading '@' optional) or numeric id; `access_level` is a role name (guest/reporter/developer/maintainer/owner) or number. Optional expires_at (YYYY-MM-DD)."
    )]
    async fn add_member(
        &self,
        Parameters(p): Parameters<AddMemberParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "add_member");
        simple_tool!(self, p, "add_member", &p.project_id, |client| {
            tools::projects::add_member(
                client,
                &p.project_id,
                &p.user,
                &p.access_level,
                p.expires_at.as_deref().unwrap_or(""),
            )
            .await
        })
    }

    #[tool(
        description = "Add a member to a GROUP (grants access to all projects in the group). `group_id` is a numeric id or full path (e.g. 'my-org/devops'); `user`/`access_level`/`expires_at` as in add_member."
    )]
    async fn add_group_member(
        &self,
        Parameters(p): Parameters<AddGroupMemberParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "add_group_member");
        simple_tool!(self, p, "add_group_member", "", |client| {
            tools::projects::add_group_member(
                client,
                &p.group_id,
                &p.user,
                &p.access_level,
                p.expires_at.as_deref().unwrap_or(""),
            )
            .await
        })
    }

    #[tool(
        description = "Create a project access token — the only gl-mcp credential that can carry write_repository, which a push from CI requires (deploy tokens cannot). By default the value is NOT returned: pass store_as_ci_variable to have it written straight into a masked CI/CD variable with only metadata coming back, or reveal_token:true to receive it in the response (which places a live credential in this transcript). If the variable write fails the token is revoked rather than left orphaned."
    )]
    async fn create_project_access_token(
        &self,
        Parameters(p): Parameters<CreateProjectAccessTokenParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "create_project_access_token");
        let raw_scopes: Vec<String> = p
            .scopes
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let scopes: Vec<&str> = raw_scopes.iter().map(|s| s.as_str()).collect();
        simple_tool!(
            self,
            p,
            "create_project_access_token",
            &p.project_id,
            |client| tools::projects::create_project_access_token(
                client,
                &p.project_id,
                &p.name,
                &scopes,
                p.expires_at.as_deref().unwrap_or(""),
                p.access_level.unwrap_or(30),
                p.store_as_ci_variable.as_deref().unwrap_or(""),
                p.reveal_token.unwrap_or(false),
                p.variable_protected.unwrap_or(false),
            )
            .await
        )
    }

    #[tool(
        description = "Create a pipeline schedule. The ref is validated first: GitLab accepts a schedule pointing at a nonexistent branch or tag and then silently never fires it, so an unresolvable ref is refused instead of reported as success."
    )]
    async fn create_pipeline_schedule(
        &self,
        Parameters(p): Parameters<CreatePipelineScheduleParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "create_pipeline_schedule");
        simple_tool!(
            self,
            p,
            "create_pipeline_schedule",
            &p.project_id,
            |client| tools::pipelines::create_pipeline_schedule(
                client,
                &p.project_id,
                &p.description,
                &p.ref_name,
                &p.cron,
                p.cron_timezone.as_deref().unwrap_or(""),
                p.active.unwrap_or(true),
            )
            .await
        )
    }

    #[tool(
        description = "Start a pipeline on a branch or tag, optionally with pipeline variables (e.g. the switch a job's `rules` test for). A pipeline GitLab refuses to create — invalid configuration, or rules that leave no job — is explained instead of reported as a bare 400."
    )]
    async fn create_pipeline(
        &self,
        Parameters(p): Parameters<CreatePipelineParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "create_pipeline");
        simple_tool!(self, p, "create_pipeline", &p.project_id, |client| {
            tools::pipelines::create_pipeline(
                client,
                &p.project_id,
                &p.ref_name,
                p.variables.as_ref(),
            )
            .await
        })
    }

    #[tool(
        description = "Run a pipeline schedule immediately, so a new schedule can be proven once instead of waiting an interval to find out it was misconfigured."
    )]
    async fn play_pipeline_schedule(
        &self,
        Parameters(p): Parameters<PlayPipelineScheduleParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "play_pipeline_schedule");
        simple_tool!(self, p, "play_pipeline_schedule", &p.project_id, |client| {
            tools::pipelines::play_pipeline_schedule(client, &p.project_id, p.schedule_id).await
        })
    }

    #[tool(
        description = "List a project's pipeline schedules with ref, cron, next run and owner. Flags schedules that will not run despite showing a next-run time: a schedule runs as its owner, so a blocked/deactivated or missing owner silently stops it."
    )]
    async fn list_pipeline_schedules(
        &self,
        Parameters(p): Parameters<ProjectOnlyParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(
            self,
            p,
            "list_pipeline_schedules",
            &p.project_id,
            |client| tools::pipelines::list_pipeline_schedules(client, &p.project_id).await
        )
    }

    #[tool(
        description = "Update a pipeline schedule (description, ref, cron, timezone, active). A new ref or cron is validated exactly as on creation — an unresolvable ref is refused instead of saved to never fire."
    )]
    async fn update_pipeline_schedule(
        &self,
        Parameters(p): Parameters<UpdatePipelineScheduleParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "update_pipeline_schedule");
        simple_tool!(
            self,
            p,
            "update_pipeline_schedule",
            &p.project_id,
            |client| tools::pipelines::update_pipeline_schedule(
                client,
                &p.project_id,
                p.schedule_id,
                p.description.as_deref(),
                p.ref_name.as_deref(),
                p.cron.as_deref(),
                p.cron_timezone.as_deref(),
                p.active,
            )
            .await
        )
    }

    #[tool(description = "Delete a pipeline schedule.")]
    async fn delete_pipeline_schedule(
        &self,
        Parameters(p): Parameters<PlayPipelineScheduleParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "delete_pipeline_schedule");
        simple_tool!(
            self,
            p,
            "delete_pipeline_schedule",
            &p.project_id,
            |client| tools::pipelines::delete_pipeline_schedule(
                client,
                &p.project_id,
                p.schedule_id
            )
            .await
        )
    }

    #[tool(
        description = "Create or update a variable on a pipeline schedule (upsert by key). The value is never echoed back."
    )]
    async fn set_pipeline_schedule_variable(
        &self,
        Parameters(p): Parameters<SetPipelineScheduleVariableParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "set_pipeline_schedule_variable");
        simple_tool!(
            self,
            p,
            "set_pipeline_schedule_variable",
            &p.project_id,
            |client| tools::pipelines::set_pipeline_schedule_variable(
                client,
                &p.project_id,
                p.schedule_id,
                &p.key,
                &p.value,
                p.variable_type.as_deref().unwrap_or(""),
            )
            .await
        )
    }

    #[tool(description = "Delete a variable from a pipeline schedule.")]
    async fn delete_pipeline_schedule_variable(
        &self,
        Parameters(p): Parameters<DeletePipelineScheduleVariableParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "delete_pipeline_schedule_variable");
        simple_tool!(
            self,
            p,
            "delete_pipeline_schedule_variable",
            &p.project_id,
            |client| tools::pipelines::delete_pipeline_schedule_variable(
                client,
                &p.project_id,
                p.schedule_id,
                &p.key
            )
            .await
        )
    }

    #[tool(
        description = "List a project's access tokens: name, role, scopes, expiry (tokens expiring within 7 days flagged), last use, state. Metadata only — GitLab never returns a token value after creation."
    )]
    async fn list_project_access_tokens(
        &self,
        Parameters(p): Parameters<ProjectOnlyParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(
            self,
            p,
            "list_project_access_tokens",
            &p.project_id,
            |client| tools::projects::list_project_access_tokens(client, &p.project_id).await
        )
    }

    #[tool(
        description = "Revoke a project access token. Irreversible, so confirm_name must exactly equal the token's name; an id typo cannot revoke a neighbouring token."
    )]
    async fn revoke_project_access_token(
        &self,
        Parameters(p): Parameters<RevokeProjectAccessTokenParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "revoke_project_access_token");
        simple_tool!(
            self,
            p,
            "revoke_project_access_token",
            &p.project_id,
            |client| tools::projects::revoke_project_access_token(
                client,
                &p.project_id,
                p.token_id,
                &p.confirm_name
            )
            .await
        )
    }

    #[tool(
        description = "Inventory of every runner on the instance (admin token; otherwise the token's own runners): version per runner machine and how far it is behind the instance's GitLab (an older major is unsupported), platform, last contact, tags, scope; optionally jobs over the last 30 days. Oldest versions first."
    )]
    async fn list_runners(
        &self,
        Parameters(p): Parameters<ListRunnersParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_runners", "", |client| {
            tools::projects::list_runners(
                client,
                p.status.as_deref(),
                p.include_activity.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Lint a project's CI configuration: the .gitlab-ci.yml on a branch/tag/SHA (default: the default branch), or YAML passed in before committing it. Errors name the offending keys."
    )]
    async fn lint_ci_config(
        &self,
        Parameters(p): Parameters<LintCiConfigParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "lint_ci_config", &p.project_id, |client| {
            tools::pipelines::lint_ci_config(
                client,
                &p.project_id,
                p.ref_name.as_deref(),
                p.content.as_deref(),
            )
            .await
        })
    }

    #[tool(
        description = "List the runners that can take a project's jobs, and say whether anything can actually run a given job. A job no runner can accept sits `pending (0s)` — output identical to a job in a busy queue — so the verdict distinguishes: no runners attached, all offline, no tag match, or genuinely queued."
    )]
    async fn list_project_runners(
        &self,
        Parameters(p): Parameters<ListProjectRunnersParams>,
    ) -> Result<CallToolResult, McpError> {
        let tags: Vec<String> = p
            .job_tags
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        simple_tool!(self, p, "list_project_runners", &p.project_id, |client| {
            tools::projects::list_project_runners(client, &p.project_id, &tags).await
        })
    }

    #[tool(
        description = "Update project settings — CI runner toggles (shared_runners_enabled, group_runners_enabled), default branch, visibility, merge method, description. Without this a project created through this server cannot be made able to run a pipeline."
    )]
    async fn update_project(
        &self,
        Parameters(p): Parameters<UpdateProjectParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "update_project");
        simple_tool!(self, p, "update_project", &p.project_id, |client| {
            tools::projects::update_project(
                client,
                &p.project_id,
                p.shared_runners_enabled,
                p.group_runners_enabled,
                p.default_branch.as_deref().unwrap_or(""),
                p.visibility.as_deref().unwrap_or(""),
                p.merge_method.as_deref().unwrap_or(""),
                p.description.as_deref().unwrap_or(""),
            )
            .await
        })
    }

    #[tool(
        description = "Create a deploy token for a project. Note deploy tokens have NO write_repository scope — use create_project_access_token when a push is needed. Same delivery contract: pass store_as_ci_variable to write the value into a masked CI/CD variable and get back only metadata, or reveal_token:true to receive it in the response (placing a live credential in this transcript). Scopes: read_repository, read_registry, write_registry, read_package_registry, write_package_registry."
    )]
    async fn create_deploy_token(
        &self,
        Parameters(p): Parameters<CreateDeployTokenParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "create_deploy_token");
        let raw_scopes: Vec<String> = p
            .scopes
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let scopes: Vec<&str> = raw_scopes.iter().map(|s| s.as_str()).collect();
        simple_tool!(self, p, "create_deploy_token", &p.project_id, |client| {
            tools::projects::create_deploy_token(
                client,
                &p.project_id,
                &p.name,
                &scopes,
                p.expires_at.as_deref().unwrap_or(""),
                p.username.as_deref().unwrap_or(""),
                p.store_as_ci_variable.as_deref().unwrap_or(""),
                p.reveal_token.unwrap_or(false),
                p.variable_protected.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "List deploy tokens for a project. Token values are never returned by GitLab — only metadata (name, username, scopes, expiration, revoked status)."
    )]
    async fn list_deploy_tokens(
        &self,
        Parameters(p): Parameters<ListDeployTokensParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_deploy_tokens", &p.project_id, |client| {
            tools::projects::list_deploy_tokens(client, &p.project_id).await
        })
    }

    // ─── Issues ───

    #[tool(
        description = "Search GitLab issues across all projects, within a specific project, or within a group"
    )]
    async fn search_issues(
        &self,
        Parameters(p): Parameters<SearchIssuesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "search_issues", "", |client| {
            tools::issues::search_issues(
                client,
                p.project_id.as_deref().unwrap_or(""),
                p.group_id.as_deref().unwrap_or(""),
                p.search.as_deref().unwrap_or(""),
                p.state.as_deref().unwrap_or("opened"),
                p.labels.as_deref().unwrap_or(""),
                p.assignee.as_deref().unwrap_or(""),
                p.per_page.unwrap_or(20),
            )
            .await
        })
    }

    #[tool(description = "Get full details of a GitLab issue including description and comments")]
    async fn get_issue(
        &self,
        Parameters(p): Parameters<GetIssueParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_issue", "", |client| tools::issues::get_issue(
            client,
            &p.project_id,
            p.issue_iid,
            p.include_notes.unwrap_or(true)
        )
        .await)
    }

    #[tool(description = "Create a new issue in a GitLab project")]
    async fn create_issue(
        &self,
        Parameters(p): Parameters<CreateIssueParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "create_issue");
        simple_tool!(self, p, "create_issue", "", |client| {
            tools::issues::create_issue(
                client,
                &p.project_id,
                &p.title,
                p.description.as_deref().unwrap_or(""),
                p.labels.as_deref().unwrap_or(""),
                p.assignee.as_deref().unwrap_or(""),
                None,
            )
            .await
        })
    }

    #[tool(description = "Update a GitLab issue: title, description, state, labels, assignee")]
    async fn update_issue(
        &self,
        Parameters(p): Parameters<UpdateIssueParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "update_issue");
        simple_tool!(self, p, "update_issue", "", |client| {
            tools::issues::update_issue(
                client,
                &p.project_id,
                p.issue_iid,
                p.title.as_deref(),
                p.description.as_deref(),
                p.state_event.as_deref(),
                p.labels.as_deref(),
                p.assignee.as_deref(),
            )
            .await
        })
    }

    #[tool(description = "Add a comment (note) to an issue or merge request")]
    async fn add_note(
        &self,
        Parameters(p): Parameters<AddNoteParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "add_note");
        let note_type = p.note_type.as_deref().unwrap_or("issue");
        simple_tool!(self, p, "add_note", "", |client| tools::issues::add_note(
            client,
            &p.project_id,
            p.iid,
            note_type,
            &p.body
        )
        .await)
    }

    // ─── Labels & Milestones ───

    #[tool(description = "List project labels with color, description, and open issue count")]
    async fn list_labels(
        &self,
        Parameters(p): Parameters<ListLabelsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_labels", &p.project_id, |client| {
            tools::issues::list_labels(client, &p.project_id).await
        })
    }

    #[tool(description = "Create a new label in a project")]
    async fn create_label(
        &self,
        Parameters(p): Parameters<CreateLabelParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "create_label");
        simple_tool!(self, p, "create_label", &p.project_id, |client| {
            tools::issues::create_label(
                client,
                &p.project_id,
                &p.name,
                &p.color,
                p.description.as_deref().unwrap_or(""),
            )
            .await
        })
    }

    #[tool(description = "Get project milestones with due dates and state")]
    async fn get_milestones(
        &self,
        Parameters(p): Parameters<GetMilestonesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_milestones", &p.project_id, |client| {
            tools::issues::get_milestones(
                client,
                &p.project_id,
                p.state.as_deref().unwrap_or("all"),
                p.per_page.unwrap_or(20),
            )
            .await
        })
    }

    // ─── Merge Requests ───

    #[tool(
        description = "List merge requests. Filter by project, group, state, author, scope, created_after, opened_before."
    )]
    async fn list_merge_requests(
        &self,
        Parameters(p): Parameters<ListMergeRequestsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_merge_requests", "", |client| {
            tools::merge_requests::list_merge_requests(
                client,
                p.project_id.as_deref().unwrap_or(""),
                p.state.as_deref().unwrap_or("opened"),
                p.author.as_deref().unwrap_or(""),
                p.scope.as_deref().unwrap_or("all"),
                p.created_after.as_deref().unwrap_or(""),
                p.opened_before.as_deref().unwrap_or(""),
                p.group_id.as_deref().unwrap_or(""),
                p.per_page.unwrap_or(20),
                p.summary_only.unwrap_or(false),
                p.include_descriptions.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Create a merge request with smart defaults. Auto-generates title from branch name (e.g., 'feature/PROJ-123-add-auth' → 'PROJ-123: Add auth'), auto-fills description from commit list, validates source branch exists, checks for duplicate MRs. Returns MR URL + diff stats."
    )]
    async fn create_merge_request(
        &self,
        Parameters(p): Parameters<CreateMergeRequestParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "create_merge_request");
        simple_tool!(self, p, "create_merge_request", &p.project_id, |client| {
            tools::merge_requests::create_merge_request(
                client,
                &p.project_id,
                &p.source_branch,
                p.target_branch.as_deref().unwrap_or(""),
                p.title.as_deref().unwrap_or(""),
                p.description.as_deref().unwrap_or(""),
                p.labels.as_deref().unwrap_or(""),
                p.assignee.as_deref().unwrap_or(""),
                p.reviewers.as_deref().unwrap_or(""),
                p.squash.unwrap_or(true),
                p.remove_source_branch.unwrap_or(true),
                p.draft.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Get full details of a merge request including pipeline status and comments"
    )]
    async fn get_merge_request(
        &self,
        Parameters(p): Parameters<GetMergeRequestParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_merge_request", "", |client| {
            tools::merge_requests::get_merge_request(
                client,
                &p.project_id,
                p.mr_iid,
                p.include_notes.unwrap_or(true),
            )
            .await
        })
    }

    #[tool(
        description = "Get MR review turnaround stats: avg/median time to merge, slowest MRs, per-author breakdown."
    )]
    async fn get_mr_turnaround(
        &self,
        Parameters(p): Parameters<GetMrTurnaroundParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_mr_turnaround", "", |client| {
            tools::merge_requests::get_mr_turnaround(
                client,
                p.project_id.as_deref().unwrap_or(""),
                p.group_id.as_deref().unwrap_or(""),
                p.days.unwrap_or(7),
            )
            .await
        })
    }

    #[tool(
        description = "Compact MR dashboard for a group: open count, avg age, reviewer bottlenecks, stale MRs."
    )]
    async fn get_mr_dashboard(
        &self,
        Parameters(p): Parameters<GetMrDashboardParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_mr_dashboard", "", |client| {
            tools::merge_requests::get_mr_dashboard(
                client,
                &p.group_id,
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Get MR review depth: how many comments/discussions per MR before merge. Shows zero-review MRs."
    )]
    async fn get_mr_review_depth(
        &self,
        Parameters(p): Parameters<GetMrReviewDepthParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_mr_review_depth", "", |client| {
            tools::merge_requests::get_mr_review_depth(
                client,
                p.project_id.as_deref().unwrap_or(""),
                p.group_id.as_deref().unwrap_or(""),
                p.days.unwrap_or(7),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Cross-group MR dashboard: aggregate open MRs, reviewer load, stale counts across multiple groups."
    )]
    async fn get_org_mr_dashboard(
        &self,
        Parameters(p): Parameters<GetOrgMrDashboardParams>,
    ) -> Result<CallToolResult, McpError> {
        let groups_raw: Vec<String> = p
            .groups
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let groups: Vec<&str> = groups_raw.iter().map(|s| s.as_str()).collect();
        simple_tool!(self, p, "get_org_mr_dashboard", "", |client| {
            tools::merge_requests::get_org_mr_dashboard(client, &groups).await
        })
    }

    #[tool(
        description = "Classify MRs by category (feature, hotfix, bugfix, chore) based on branch naming conventions."
    )]
    async fn get_mr_categories(
        &self,
        Parameters(p): Parameters<GetMrCategoriesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_mr_categories", "", |client| {
            tools::merge_requests::get_mr_categories(
                client,
                p.project_id.as_deref().unwrap_or(""),
                p.group_id.as_deref().unwrap_or(""),
                p.state.as_deref().unwrap_or(""),
                p.days.unwrap_or(7),
            )
            .await
        })
    }

    #[tool(
        description = "Decompose MR merge time into queue time (waiting for review) and review time. Shows which MRs sat longest."
    )]
    async fn get_mr_timeline(
        &self,
        Parameters(p): Parameters<GetMrTimelineParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_mr_timeline", "", |client| {
            tools::merge_requests::get_mr_timeline(
                client,
                p.project_id.as_deref().unwrap_or(""),
                p.group_id.as_deref().unwrap_or(""),
                p.days.unwrap_or(7),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Reviewer velocity: avg/median time from MR opened to first reviewer activity (notes), per reviewer. Sort by fastest first."
    )]
    async fn get_reviewer_velocity(
        &self,
        Parameters(p): Parameters<GetReviewerVelocityParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_reviewer_velocity", "", |client| {
            tools::merge_requests::get_reviewer_velocity(
                client,
                p.project_id.as_deref().unwrap_or(""),
                p.group_id.as_deref().unwrap_or(""),
                p.days.unwrap_or(14),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Code review load distribution: who reviews most/least, % share, bus factor, imbalance recommendations."
    )]
    async fn get_review_load(
        &self,
        Parameters(p): Parameters<GetReviewLoadParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_review_load", "", |client| {
            tools::merge_requests::get_review_load(
                client,
                p.project_id.as_deref().unwrap_or(""),
                p.group_id.as_deref().unwrap_or(""),
                p.days.unwrap_or(14),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "MR size trend: weekly buckets of avg files-changed and avg LOC, with arrow trend (↑↓→) and verdict."
    )]
    async fn get_mr_size_trend(
        &self,
        Parameters(p): Parameters<GetMrSizeTrendParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_mr_size_trend", "", |client| {
            tools::merge_requests::get_mr_size_trend(
                client,
                p.project_id.as_deref().unwrap_or(""),
                p.group_id.as_deref().unwrap_or(""),
                p.days.unwrap_or(30),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Cross-instance MR dashboard: aggregate MR stats across multiple GitLab instances and groups."
    )]
    async fn get_cross_instance_dashboard(
        &self,
        Parameters(p): Parameters<GetCrossInstanceDashboardParams>,
    ) -> Result<CallToolResult, McpError> {
        // Parse targets: "instance:group,instance:group" or just "group,group" with default instance
        let default_instance = p.instance.as_deref().unwrap_or("");
        let mut by_instance: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();

        for target in p
            .targets
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            if let Some((inst, group)) = target.split_once(':') {
                by_instance
                    .entry(inst.to_string())
                    .or_default()
                    .push(group.to_string());
            } else {
                by_instance
                    .entry(default_instance.to_string())
                    .or_default()
                    .push(target.to_string());
            }
        }

        let mut all_output: Vec<String> = Vec::new();
        let mut failed_instances = 0usize;

        for (inst, groups) in &by_instance {
            let inst_opt = if inst.is_empty() {
                None
            } else {
                Some(inst.as_str())
            };
            let client = self
                .resolver
                .resolve(inst_opt.unwrap_or(""), "")
                .map_err(|e| McpError::internal_error(e.to_string(), None))?;
            let group_refs: Vec<&str> = groups.iter().map(|s| s.as_str()).collect();

            match tools::merge_requests::get_org_mr_dashboard(client, &group_refs).await {
                Ok(text) => {
                    let header = if by_instance.len() > 1 {
                        format!(
                            "## Instance: {}\n\n",
                            if inst.is_empty() { "default" } else { inst }
                        )
                    } else {
                        String::new()
                    };
                    all_output.push(format!("{header}{text}"));
                }
                Err(e) => {
                    failed_instances += 1;
                    all_output.push(format!(
                        "**Error on instance {inst}:** {}",
                        e.short_message()
                    ));
                }
            }
        }

        // Every instance failing is an error, not a dashboard made of error lines.
        if failed_instances > 0 && failed_instances == by_instance.len() {
            return Ok(CallToolResult::error(vec![Content::text(
                all_output.join("\n\n"),
            )]));
        }

        let output = all_output.join("\n\n---\n\n");
        let output = if self.config.compact {
            strip_markdown(&output)
        } else {
            output
        };
        Ok(CallToolResult::success(vec![Content::text(output)]))
    }

    // ─── MR Actions ───

    #[tool(
        description = "Merge a merge request. Optionally squash commits, remove source branch, set custom merge commit message."
    )]
    async fn merge_mr(
        &self,
        Parameters(p): Parameters<MergeMrParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "merge_mr");
        simple_tool!(self, p, "merge_mr", &p.project_id, |client| {
            tools::merge_requests::merge_mr(
                client,
                &p.project_id,
                p.mr_iid,
                p.squash,
                p.should_remove_source_branch,
                p.merge_commit_message.as_deref(),
            )
            .await
        })
    }

    #[tool(description = "Rebase a merge request onto the target branch")]
    async fn rebase_mr(
        &self,
        Parameters(p): Parameters<RebaseMrParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "rebase_mr");
        simple_tool!(self, p, "rebase_mr", &p.project_id, |client| {
            tools::merge_requests::rebase_mr(client, &p.project_id, p.mr_iid).await
        })
    }

    #[tool(description = "Close a merge request without merging")]
    async fn close_mr(
        &self,
        Parameters(p): Parameters<CloseMrParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "close_mr");
        simple_tool!(self, p, "close_mr", &p.project_id, |client| {
            tools::merge_requests::close_mr(client, &p.project_id, p.mr_iid).await
        })
    }

    #[tool(
        description = "Update a merge request's title, description, labels, target branch, or assignee. Only the fields you pass are changed. Assignee takes a username or id (or 'none' to unassign) and errors on an unknown username."
    )]
    async fn update_merge_request(
        &self,
        Parameters(p): Parameters<UpdateMergeRequestParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "update_merge_request");
        simple_tool!(self, p, "update_merge_request", &p.project_id, |client| {
            tools::merge_requests::update_merge_request(
                client,
                &p.project_id,
                p.mr_iid,
                p.title.as_deref().unwrap_or(""),
                p.description.as_deref().unwrap_or(""),
                p.labels.as_deref().unwrap_or(""),
                p.target_branch.as_deref().unwrap_or(""),
                p.assignee.as_deref().unwrap_or(""),
            )
            .await
        })
    }

    #[tool(
        description = "Get MR discussions: threaded review comments with resolved/unresolved status"
    )]
    async fn get_mr_discussions(
        &self,
        Parameters(p): Parameters<GetMrDiscussionsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_mr_discussions", &p.project_id, |client| {
            tools::merge_requests::get_mr_discussions(
                client,
                &p.project_id,
                p.mr_iid,
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    // ─── Pipelines ───

    #[tool(
        description = "List CI/CD pipelines for a project, optionally filtered by status, ref, or trigger source (source=pipeline excludes/selects child pipelines, which otherwise inflate counts)."
    )]
    async fn list_pipelines(
        &self,
        Parameters(p): Parameters<ListPipelinesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_pipelines", "", |client| {
            tools::pipelines::list_pipelines(
                client,
                &p.project_id,
                p.status.as_deref().unwrap_or(""),
                p.ref_name.as_deref().unwrap_or(""),
                p.source.as_deref().unwrap_or(""),
                p.per_page.unwrap_or(20),
            )
            .await
        })
    }

    #[tool(
        description = "Get pipeline details including all jobs grouped by stage; when a job is pending, says whether any runner can take it (queued vs never-starting), plus trigger variables (secret-ish values redacted) — for trigger/API pipelines these link a CI run to the business object it was acting on."
    )]
    async fn get_pipeline(
        &self,
        Parameters(p): Parameters<GetPipelineParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_pipeline", "", |client| {
            tools::pipelines::get_pipeline(client, &p.project_id, p.pipeline_id).await
        })
    }

    #[tool(
        description = "Analyze pipeline health for a project or whole group: separates automated/operator runs (trigger, api, schedule, web — the production signal) from development CI (push/MR noise), reports success rate and median duration, then clusters recent automated failures by root cause from their job logs and triages each as transient (safe to retry) or config/state (retrying will fail identically)."
    )]
    async fn analyze_pipeline_failures(
        &self,
        Parameters(p): Parameters<AnalyzePipelineFailuresParams>,
    ) -> Result<CallToolResult, McpError> {
        let project = p.project_id.clone().unwrap_or_default();
        let group = p.group_path.clone().unwrap_or_default();
        if project.is_empty() && group.is_empty() {
            return Ok(CallToolResult::error(vec![Content::text(
                "analyze_pipeline_failures needs either project_id (one repo) or group_path (whole group).".to_string(),
            )]));
        }
        let scope = if group.is_empty() {
            project.clone()
        } else {
            group.clone()
        };
        simple_tool!(self, p, "analyze_pipeline_failures", &scope, |client| {
            tools::pipelines::analyze_pipeline_failures(
                client,
                &project,
                &group,
                p.days.unwrap_or(30),
                p.max_logs.unwrap_or(20) as usize,
            )
            .await
        })
    }

    #[tool(
        description = "Get CI job log output. Returns the last N lines (tail), or — with `pattern` — only the lines matching a regex, searched across the whole log. Credential material (PEM blocks, secret-ish assignments, long base64 bodies) is redacted, since CI scripts under `set -x` echo secrets into the trace. Critical for debugging failed jobs."
    )]
    async fn get_job_log(
        &self,
        Parameters(p): Parameters<GetJobLogParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_job_log", "", |client| {
            tools::pipelines::get_job_log(
                client,
                &p.project_id,
                p.job_id,
                p.tail.unwrap_or(100),
                p.pattern.as_deref().unwrap_or(""),
            )
            .await
        })
    }

    #[tool(
        description = "List pipelines for a merge request, showing status, ref, SHA, and creation time"
    )]
    async fn get_mr_pipelines(
        &self,
        Parameters(p): Parameters<GetMrPipelinesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_mr_pipelines", &p.project_id, |client| {
            tools::pipelines::get_mr_pipelines(client, &p.project_id, p.mr_iid).await
        })
    }

    #[tool(description = "Retry a failed pipeline")]
    async fn retry_pipeline(
        &self,
        Parameters(p): Parameters<RetryPipelineParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "retry_pipeline");
        simple_tool!(self, p, "retry_pipeline", "", |client| {
            tools::pipelines::retry_pipeline(client, &p.project_id, p.pipeline_id).await
        })
    }

    #[tool(description = "Cancel a running pipeline")]
    async fn cancel_pipeline(
        &self,
        Parameters(p): Parameters<CancelPipelineParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "cancel_pipeline");
        simple_tool!(self, p, "cancel_pipeline", "", |client| {
            tools::pipelines::cancel_pipeline(client, &p.project_id, p.pipeline_id).await
        })
    }

    #[tool(
        description = "Get CI/CD variable keys and metadata for a project. Never exposes values for security."
    )]
    async fn get_ci_variables(
        &self,
        Parameters(p): Parameters<GetCiVariablesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_ci_variables", &p.project_id, |client| {
            tools::pipelines::get_ci_variables(client, &p.project_id).await
        })
    }

    #[tool(
        description = "Create a CI/CD variable for a project. Confirmation never includes the value. Mark sensitive values masked=true and protected=true."
    )]
    async fn set_ci_variable(
        &self,
        Parameters(p): Parameters<SetCiVariableParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "set_ci_variable");
        simple_tool!(self, p, "set_ci_variable", &p.project_id, |client| {
            tools::pipelines::set_ci_variable(
                client,
                &p.project_id,
                &p.key,
                &p.value,
                p.protected.unwrap_or(false),
                p.masked.unwrap_or(false),
                p.environment_scope.as_deref().unwrap_or("*"),
                p.variable_type.as_deref().unwrap_or("env_var"),
            )
            .await
        })
    }

    #[tool(
        description = "Update an existing CI/CD variable's value and flags. Confirmation never includes the value."
    )]
    async fn update_ci_variable(
        &self,
        Parameters(p): Parameters<UpdateCiVariableParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "update_ci_variable");
        simple_tool!(self, p, "update_ci_variable", &p.project_id, |client| {
            tools::pipelines::update_ci_variable(
                client,
                &p.project_id,
                &p.key,
                &p.value,
                p.protected,
                p.masked,
                p.environment_scope.as_deref(),
                p.variable_type.as_deref(),
            )
            .await
        })
    }

    #[tool(description = "Delete a CI/CD variable from a project.")]
    async fn delete_ci_variable(
        &self,
        Parameters(p): Parameters<DeleteCiVariableParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "delete_ci_variable");
        simple_tool!(self, p, "delete_ci_variable", &p.project_id, |client| {
            tools::pipelines::delete_ci_variable(client, &p.project_id, &p.key).await
        })
    }

    // ─── Branches ───

    #[tool(description = "List branches for a project, optionally filtered by name")]
    async fn list_branches(
        &self,
        Parameters(p): Parameters<ListBranchesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_branches", "", |client| {
            tools::projects::list_branches(
                client,
                &p.project_id,
                p.search.as_deref().unwrap_or(""),
                p.per_page.unwrap_or(20),
            )
            .await
        })
    }

    #[tool(
        description = "Find stale branches: merged but not deleted, or inactive for N days. Helps with repo hygiene."
    )]
    async fn get_stale_branches(
        &self,
        Parameters(p): Parameters<GetStaleBranchesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_stale_branches", &p.project_id, |client| {
            tools::projects::get_stale_branches(
                client,
                &p.project_id,
                p.inactive_days.unwrap_or(30),
            )
            .await
        })
    }

    #[tool(description = "Delete a branch from a project")]
    async fn delete_branch(
        &self,
        Parameters(p): Parameters<DeleteBranchParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "delete_branch");
        simple_tool!(self, p, "delete_branch", &p.project_id, |client| {
            tools::projects::delete_branch(client, &p.project_id, &p.branch).await
        })
    }

    #[tool(description = "Create a branch from a source ref (branch/tag/SHA; default: main)")]
    async fn create_branch(
        &self,
        Parameters(p): Parameters<CreateBranchParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "create_branch");
        simple_tool!(self, p, "create_branch", &p.project_id, |client| {
            tools::projects::create_branch(
                client,
                &p.project_id,
                &p.branch,
                p.ref_name.as_deref().unwrap_or(""),
            )
            .await
        })
    }

    #[tool(
        description = "Check protection status of a branch: push/merge access levels, force push, code owner approval requirements."
    )]
    async fn check_branch_protection(
        &self,
        Parameters(p): Parameters<CheckBranchProtectionParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(
            self,
            p,
            "check_branch_protection",
            &p.project_id,
            |client| tools::projects::check_branch_protection(client, &p.project_id, &p.branch)
                .await
        )
    }

    #[tool(
        description = "Update branch protection settings (delete + recreate). Access levels: 0=None, 30=Developer, 40=Maintainer, 60=Admin."
    )]
    async fn update_branch_protection(
        &self,
        Parameters(p): Parameters<UpdateBranchProtectionParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "update_branch_protection");
        simple_tool!(
            self,
            p,
            "update_branch_protection",
            &p.project_id,
            |client| tools::projects::update_branch_protection(
                client,
                &p.project_id,
                &p.branch,
                p.push_access_level.unwrap_or(40),
                p.merge_access_level.unwrap_or(40),
                p.allow_force_push.unwrap_or(false),
                p.code_owner_approval_required.unwrap_or(false),
            )
            .await
        )
    }

    #[tool(
        description = "Look up a GitLab user by username or numeric ID. Returns profile info, state, and admin status."
    )]
    async fn get_user(
        &self,
        Parameters(p): Parameters<GetUserParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_user", "", |client| tools::projects::get_user(
            client,
            p.username.as_deref().unwrap_or(""),
            p.user_id
        )
        .await)
    }

    #[tool(description = "Search GitLab users by name, username, or email")]
    async fn search_users(
        &self,
        Parameters(p): Parameters<SearchUsersParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "search_users", "", |client| {
            tools::projects::search_users(client, &p.query, p.per_page.unwrap_or(20)).await
        })
    }

    #[tool(description = "Get all members of a GitLab group (including inherited members)")]
    async fn get_group_members(
        &self,
        Parameters(p): Parameters<GetGroupMembersParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_group_members", "", |client| {
            tools::projects::get_group_members(client, &p.group_id, p.per_page.unwrap_or(100)).await
        })
    }

    #[tool(
        description = "Get recent project events (activity feed): pushes, merges, comments, etc."
    )]
    async fn get_project_events(
        &self,
        Parameters(p): Parameters<GetProjectEventsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_project_events", &p.project_id, |client| {
            tools::projects::get_project_events(
                client,
                &p.project_id,
                p.action.as_deref().unwrap_or(""),
                p.per_page.unwrap_or(20),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    // ─── Commits & Diffs ───

    #[tool(
        description = "List commits for a project, optionally filtered by branch, author, and date range. Use all_branches=true to scan feature branches (useful for catching WIP that hasn't merged to default)."
    )]
    async fn list_commits(
        &self,
        Parameters(p): Parameters<ListCommitsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_commits", "", |client| {
            tools::commits::list_commits(
                client,
                &p.project_id,
                p.branch.as_deref().unwrap_or(""),
                p.all_branches.unwrap_or(false),
                p.author.as_deref().unwrap_or(""),
                p.since.as_deref().unwrap_or(""),
                p.until.as_deref().unwrap_or(""),
                p.per_page.unwrap_or(20),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Get commit diff with smart filtering. Use summary_only=true first, then file= to drill in."
    )]
    async fn get_commit_diff(
        &self,
        Parameters(p): Parameters<GetCommitDiffParams>,
    ) -> Result<CallToolResult, McpError> {
        let compact = p.compact.unwrap_or(self.config.compact);
        simple_tool!(self, p, "get_commit_diff", "", |client| {
            tools::commits::get_commit_diff(
                client,
                &p.project_id,
                &p.sha,
                p.max_lines_per_file.unwrap_or(200),
                p.skip_generated.unwrap_or(true),
                p.summary_only.unwrap_or(false),
                p.file.as_deref().unwrap_or(""),
                compact,
            )
            .await
        })
    }

    #[tool(
        description = "Get all MR changes as unified diff. Use summary_only=true first, then file= for specific files."
    )]
    async fn get_mr_changes(
        &self,
        Parameters(p): Parameters<GetMrChangesParams>,
    ) -> Result<CallToolResult, McpError> {
        let compact = p.compact.unwrap_or(self.config.compact);
        simple_tool!(self, p, "get_mr_changes", "", |client| {
            tools::commits::get_mr_changes(
                client,
                &p.project_id,
                p.mr_iid,
                p.max_lines_per_file.unwrap_or(200),
                p.skip_generated.unwrap_or(true),
                p.summary_only.unwrap_or(false),
                p.file.as_deref().unwrap_or(""),
                compact,
            )
            .await
        })
    }

    #[tool(
        description = "Identify code hotspots: top 20 most frequently changed files in recent commits. Helps find unstable/risky code areas."
    )]
    async fn get_code_hotspots(
        &self,
        Parameters(p): Parameters<GetCodeHotspotsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_code_hotspots", &p.project_id, |client| {
            tools::commits::get_code_hotspots(
                client,
                &p.project_id,
                p.days.unwrap_or(30),
                p.branch.as_deref().unwrap_or(""),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Audit pinned dependencies for known vulnerabilities across one project or a whole group: reads lockfiles over the API (Cargo, npm/yarn/pnpm, Composer, Go, Poetry/Pipfile/requirements, Bundler, Gradle) and matches every pinned public package against OSV.dev (GitHub, RustSec, Go, PyPA advisories). Reads go.mod (not go.sum), Swift Package.resolved and Gradle version catalogs too. One row per vulnerable package: worst severity, merged advisories, the version that fixes them all, runtime vs dev, where it is pinned, plus what could not be audited. Also checks infrastructure for end of life (endoflife.date): base images in Dockerfiles, compose/CI/Kubernetes YAML and Helm values, platform versions in Terraform (Kubernetes, managed databases), Terraform providers (OSV), and the GitLab instance and its runners. Internal packages (GitLab-hosted, git, path) are never sent out; only public product names go to endoflife.date."
    )]
    async fn audit_dependencies(
        &self,
        Parameters(p): Parameters<AuditDependenciesParams>,
    ) -> Result<CallToolResult, McpError> {
        let project = p.project_id.clone().unwrap_or_default();
        let group = p.group_path.clone().unwrap_or_default();
        simple_tool!(self, p, "audit_dependencies", &project, |client| {
            tools::dependencies::audit_dependencies(
                client,
                &project,
                &group,
                p.max_projects.unwrap_or(30),
                p.summary_only.unwrap_or(false),
                p.min_severity.as_deref(),
            )
            .await
        })
    }

    #[tool(
        description = "Look up one vulnerability advisory by id (CVE, GHSA, RUSTSEC, GO, PYSEC): severity, aliases, affected packages with fixed versions, details and references, from OSV.dev."
    )]
    async fn get_vulnerability(
        &self,
        Parameters(p): Parameters<GetVulnerabilityParams>,
    ) -> Result<CallToolResult, McpError> {
        tool_call!(
            self,
            "get_vulnerability",
            tools::dependencies::get_vulnerability(&p.id).await
        )
    }

    #[tool(
        description = "Who last changed each line of a file, and in which commit (date, author, subject) — over the API, no clone needed. Pass start_line/end_line for a window; output is capped at 300 lines."
    )]
    async fn get_blame(
        &self,
        Parameters(p): Parameters<GetBlameParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_blame", &p.project_id, |client| {
            tools::commits::get_blame(
                client,
                &p.project_id,
                &p.file_path,
                p.ref_name.as_deref().unwrap_or(""),
                p.start_line,
                p.end_line,
            )
            .await
        })
    }

    #[tool(
        description = "Common ancestor of two or more refs (branches, tags, SHAs) — where they diverged. Pair with compare_branches to see what changed on each side."
    )]
    async fn get_merge_base(
        &self,
        Parameters(p): Parameters<GetMergeBaseParams>,
    ) -> Result<CallToolResult, McpError> {
        let refs: Vec<String> = p
            .refs
            .split(',')
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .collect();
        simple_tool!(self, p, "get_merge_base", &p.project_id, |client| {
            tools::commits::get_merge_base(client, &p.project_id, &refs).await
        })
    }

    #[tool(
        description = "List all branches and tags that contain a given commit SHA. Useful for tracing where a fix landed."
    )]
    async fn get_commit_refs(
        &self,
        Parameters(p): Parameters<GetCommitRefsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_commit_refs", &p.project_id, |client| {
            tools::commits::get_commit_refs(client, &p.project_id, &p.sha).await
        })
    }

    #[tool(description = "Revert a commit by creating a new revert commit on the target branch.")]
    async fn revert_commit(
        &self,
        Parameters(p): Parameters<RevertCommitParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "revert_commit");
        simple_tool!(self, p, "revert_commit", &p.project_id, |client| {
            tools::commits::revert_commit(client, &p.project_id, &p.sha, &p.branch).await
        })
    }

    #[tool(
        description = "Analyze team timezone distribution: peak working hours (UTC), likely timezone, weekend work percentage per developer."
    )]
    async fn get_team_timezone(
        &self,
        Parameters(p): Parameters<GetTeamTimezoneParams>,
    ) -> Result<CallToolResult, McpError> {
        let raw_usernames: Vec<String> = p
            .usernames
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let usernames: Vec<&str> = raw_usernames.iter().map(|s| s.as_str()).collect();
        simple_tool!(self, p, "get_team_timezone", "", |client| {
            tools::commits::get_team_timezone(
                client,
                &usernames,
                p.days.unwrap_or(14),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(description = "Get file content at a specific branch, tag, or commit SHA")]
    async fn get_file_content(
        &self,
        Parameters(p): Parameters<GetFileContentParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_file_content", "", |client| {
            tools::commits::get_file_content(
                client,
                &p.project_id,
                &p.file_path,
                p.ref_name.as_deref().unwrap_or("HEAD"),
                p.start_line,
                p.end_line,
                p.pattern.as_deref().unwrap_or(""),
            )
            .await
        })
    }

    #[tool(
        description = "Get developer daily activity across all projects: commits, MRs, grouped by day and project. Use period='today', 'yesterday', 'week', '3d', or hours. Queries all configured instances when no instance specified."
    )]
    async fn get_user_activity(
        &self,
        Parameters(p): Parameters<GetUserActivityParams>,
    ) -> Result<CallToolResult, McpError> {
        let hours = parse_period(p.period.as_deref().unwrap_or("24"));

        // If instance specified or only 1 configured, use single client
        if p.instance.is_some() || self.resolver.instance_count() <= 1 {
            let client = resolve_client(&self.resolver, &p.instance, "")?;
            return tool_call!(
                self,
                "get_user_activity",
                tools::commits::get_user_activity(client, &p.username, hours).await
            );
        }

        // Multi-instance: query all and merge results
        let timer = crate::logging::ToolTimer::start("get_user_activity", None);
        let mut all_outputs: Vec<String> = Vec::new();
        for (name, client) in self.resolver.all_clients() {
            match tools::commits::get_user_activity(client, &p.username, hours).await {
                Ok(text) => {
                    if !text.contains("No activity.") {
                        all_outputs.push(format!("### Instance: {name}\n\n{text}"));
                    }
                }
                Err(_) => {} // user not found on this instance — skip silently
            }
        }
        let result = if all_outputs.is_empty() {
            format!(
                "@{} — no activity across {} instances.",
                p.username,
                self.resolver.instance_count()
            )
        } else {
            all_outputs.join("\n\n---\n\n")
        };
        timer.finish("ok", result.len(), None);
        let output = if self.config.compact {
            strip_markdown(&result)
        } else {
            result
        };
        Ok(CallToolResult::success(vec![Content::text(output)]))
    }

    #[tool(
        description = "Get team activity. Pass team key from teams.json (e.g., 'devops') or comma-separated usernames."
    )]
    async fn get_team_activity(
        &self,
        Parameters(p): Parameters<GetTeamActivityParams>,
    ) -> Result<CallToolResult, McpError> {
        let hours = parse_period(p.period.as_deref().unwrap_or("24"));

        // Resolve: team key from teams.json OR raw usernames
        let raw_usernames: Vec<String> = {
            let teams = self.teams.lock().await;
            if let Some(team) = teams.get(&p.team) {
                team.members.iter().map(|m| m.username.clone()).collect()
            } else {
                p.team
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            }
        };
        let usernames: Vec<&str> = raw_usernames.iter().map(|s| s.as_str()).collect();

        simple_tool!(self, p, "get_team_activity", "", |client| {
            tools::commits::get_team_activity(client, &usernames, hours).await
        })
    }

    #[tool(
        description = "Audit README coverage/quality across a group (with subgroups): flags repos with a missing, small/stub, or Russian/Cyrillic README. Returns a compact table with counts — scanning happens server-side."
    )]
    async fn audit_readmes(
        &self,
        Parameters(p): Parameters<AuditReadmesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "audit_readmes", "", |client| {
            tools::docs::audit_readmes(
                client,
                &p.group_path,
                p.small_bytes.unwrap_or(300),
                p.cyrillic_pct.unwrap_or(20),
                p.include_ok.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Get activity for all members of a GitLab group. Auto-discovers members, no config needed."
    )]
    async fn get_group_activity(
        &self,
        Parameters(p): Parameters<GetGroupActivityParams>,
    ) -> Result<CallToolResult, McpError> {
        let hours = parse_period(p.period.as_deref().unwrap_or("24"));
        simple_tool!(self, p, "get_group_activity", "", |client| {
            tools::commits::get_group_activity(
                client,
                &p.group_path,
                hours,
                p.include_commit_messages.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(description = "List configured teams from ~/.gl-mcp/teams.json")]
    async fn list_teams(
        &self,
        Parameters(_p): Parameters<ListTeamsParams>,
    ) -> Result<CallToolResult, McpError> {
        let teams = self.teams.lock().await;
        let list = teams.list();
        if list.is_empty() {
            return Ok(CallToolResult::success(vec![Content::text(
                "No teams configured. Use save_team to add teams, or create ~/.gl-mcp/teams.json manually.",
            )]));
        }
        let mut lines = vec![format!("**Teams: {}**\n", list.len())];
        for (key, team) in &list {
            let members: Vec<&str> = team.members.iter().map(|m| m.username.as_str()).collect();
            let projects: String = if team.projects.is_empty() {
                "–".into()
            } else {
                team.projects.join(", ")
            };
            lines.push(format!(
                "- **{}** ({}): {} | projects: {}",
                key,
                team.name,
                members.join(", "),
                projects
            ));
        }
        Ok(CallToolResult::success(vec![Content::text(
            lines.join("\n"),
        )]))
    }

    #[tool(description = "Save a team to ~/.gl-mcp/teams.json (not committed to repo)")]
    async fn save_team(
        &self,
        Parameters(p): Parameters<SaveTeamParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "save_team");
        let instances_list: Vec<&str> = p
            .instances
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim())
            .collect();

        let members: Vec<crate::teams::TeamMember> = p
            .usernames
            .split(',')
            .enumerate()
            .map(|(i, s)| {
                let username = s.trim().to_string();
                let instance = instances_list.get(i).and_then(|s| {
                    if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    }
                });
                crate::teams::TeamMember {
                    username,
                    name: String::new(),
                    instance,
                }
            })
            .filter(|m| !m.username.is_empty())
            .collect();

        let projects: Vec<String> = p
            .projects
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let team = crate::teams::Team {
            name: p.name.clone(),
            members,
            projects,
        };

        let mut teams = self.teams.lock().await;
        teams.set(p.key.clone(), team);
        teams.save().await.map_err(|e| {
            McpError::internal_error(format!("Failed to save teams.json: {e}"), None)
        })?;

        let count = teams.list().len();
        Ok(CallToolResult::success(vec![Content::text(format!(
            "Saved team '{}' ({}). Total teams: {count}. File: ~/.gl-mcp/teams.json",
            p.key, p.name
        ))]))
    }

    #[tool(
        description = "Generate a complete HTML daily report for a developer. Returns full HTML with dark theme, commits, diffs, open MRs, and quality notes. Save to file and open in browser. Queries all configured instances when no instance specified."
    )]
    async fn generate_dev_report(
        &self,
        Parameters(p): Parameters<GenerateDevReportParams>,
    ) -> Result<CallToolResult, McpError> {
        let hours = parse_period(p.period.as_deref().unwrap_or("today"));

        // If instance specified or only 1 configured, use single client
        if p.instance.is_some() || self.resolver.instance_count() <= 1 {
            let client = resolve_client(&self.resolver, &p.instance, "")?;
            return tool_call!(
                self,
                "generate_dev_report",
                tools::reports::generate_dev_report(
                    client,
                    &p.username,
                    hours,
                    p.project.as_deref().unwrap_or("")
                )
                .await
            );
        }

        // Multi-instance: try each instance, return first with activity
        let timer = crate::logging::ToolTimer::start("generate_dev_report", None);
        let mut best_report: Option<String> = None;
        let mut last_error: Option<String> = None;

        for (_name, client) in self.resolver.all_clients() {
            match tools::reports::generate_dev_report(
                client,
                &p.username,
                hours,
                p.project.as_deref().unwrap_or(""),
            )
            .await
            {
                Ok(html) => {
                    // Check if this report has actual commits (non-empty)
                    let has_commits = html.contains("class=\"commit\"");
                    if has_commits {
                        // Found a report with activity — use it
                        timer.finish("ok", html.len(), None);
                        let output = if self.config.compact {
                            strip_markdown(&html)
                        } else {
                            html
                        };
                        return Ok(CallToolResult::success(vec![Content::text(output)]));
                    }
                    // No commits but valid report — keep as fallback
                    if best_report.is_none() {
                        best_report = Some(html);
                    }
                }
                Err(e) => {
                    last_error = Some(e.short_message());
                }
            }
        }

        // Return best fallback report or error
        if let Some(html) = best_report {
            timer.finish("ok", html.len(), None);
            let output = if self.config.compact {
                strip_markdown(&html)
            } else {
                html
            };
            Ok(CallToolResult::success(vec![Content::text(output)]))
        } else {
            let msg = last_error.unwrap_or_else(|| {
                format!(
                    "No data for @{} across {} instances",
                    p.username,
                    self.resolver.instance_count()
                )
            });
            timer.finish("error", 0, Some(msg.clone()));
            Ok(CallToolResult::error(vec![Content::text(msg)]))
        }
    }

    #[tool(
        description = "Generate a complete HTML team performance report with developer comparison, review matrix, MR sizes, turnaround stats, and auto-detected process issues. Save to file and open in browser."
    )]
    async fn generate_team_report(
        &self,
        Parameters(p): Parameters<GenerateTeamReportParams>,
    ) -> Result<CallToolResult, McpError> {
        let raw_usernames: Vec<String> = p
            .usernames
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let usernames: Vec<&str> = raw_usernames.iter().map(|s| s.as_str()).collect();
        simple_tool!(self, p, "generate_team_report", &p.project_id, |client| {
            tools::reports::generate_team_report(
                client,
                &p.project_id,
                &usernames,
                p.days.unwrap_or(14),
            )
            .await
        })
    }

    #[tool(
        description = "Generate a complete HTML project quality report with file scores, grade distribution, language breakdown, commit quality, binary detection, and recommendations. Save to file and open in browser."
    )]
    async fn generate_project_report(
        &self,
        Parameters(p): Parameters<GenerateProjectReportParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(
            self,
            p,
            "generate_project_report",
            &p.project_id,
            |client| tools::reports::generate_project_report(
                client,
                &p.project_id,
                p.ref_name.as_deref().unwrap_or(""),
                p.max_files.unwrap_or(50)
            )
            .await
        )
    }

    #[tool(
        description = "Compare developers side-by-side in a project: MRs opened/merged/reviewed, approvals, avg merge time, comments, commits."
    )]
    async fn compare_developers(
        &self,
        Parameters(p): Parameters<CompareDevelopersParams>,
    ) -> Result<CallToolResult, McpError> {
        let raw_usernames: Vec<String> = p
            .usernames
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let usernames: Vec<&str> = raw_usernames.iter().map(|s| s.as_str()).collect();
        simple_tool!(self, p, "compare_developers", &p.project_id, |client| {
            tools::commits::compare_developers(
                client,
                &p.project_id,
                &usernames,
                p.days.unwrap_or(14),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    // ─── Repository ───

    #[tool(
        description = "Search code in one project, or across every non-archived project in a group via group_path — for org-wide sweeps (renames, leaked strings). Returns matching file paths, line numbers, and code snippets."
    )]
    async fn search_code(
        &self,
        Parameters(p): Parameters<SearchCodeParams>,
    ) -> Result<CallToolResult, McpError> {
        let project = p.project_id.clone().unwrap_or_default();
        let group = p.group_path.clone().unwrap_or_default();
        if project.is_empty() && group.is_empty() {
            return Ok(CallToolResult::error(vec![Content::text(
                "search_code needs either project_id (one repo) or group_path (sweep the whole group).".to_string(),
            )]));
        }
        // Scope drives instance resolution + analytics: the group when sweeping.
        let scope = if group.is_empty() {
            project.clone()
        } else {
            group.clone()
        };
        simple_tool!(self, p, "search_code", &scope, |client| {
            tools::repository::search_code(
                client,
                &project,
                &group,
                &p.query,
                p.ref_name.as_deref().unwrap_or(""),
                p.per_page.unwrap_or(20),
                p.offset.unwrap_or(0),
                p.full_sweep.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(description = "Get project language breakdown (e.g., PHP 80%, Go 15%).")]
    async fn get_languages(
        &self,
        Parameters(p): Parameters<GetLanguagesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_languages", &p.project_id, |client| {
            tools::repository::get_languages(client, &p.project_id).await
        })
    }

    #[tool(
        description = "Audit CI configuration for exposure across a project or group: credentials written into CI files (the root file and its local includes — passwords, tokens, auth headers, URL credentials, known key formats; commented-out ones too), secret-shaped CI variables GitLab would not redact from a job log, CI_DEBUG_TRACE left on, floating image tags that change the build environment with no diff, and unpinned remote downloads executed inside CI. Reports names, locations and value lengths only — values are never returned."
    )]
    async fn audit_ci_security(
        &self,
        Parameters(p): Parameters<AuditCiSecurityParams>,
    ) -> Result<CallToolResult, McpError> {
        let project = p.project_id.clone().unwrap_or_default();
        let group = p.group_path.clone().unwrap_or_default();
        let id = if group.is_empty() {
            project.clone()
        } else {
            group.clone()
        };
        let client = resolve_client(&self.resolver, &p.instance, &id)?;
        tool_call!(
            self,
            "audit_ci_security",
            tools::security::audit_ci_security(
                client,
                &project,
                &group,
                p.max_projects.unwrap_or(60)
            )
            .await,
            shrink_hints_for(&p)
        )
    }

    #[tool(description = "Get repository directory listing. Use recursive=true for full tree.")]
    async fn get_tree(
        &self,
        Parameters(p): Parameters<GetTreeParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_tree", &p.project_id, |client| {
            tools::repository::get_tree(
                client,
                &p.project_id,
                p.path.as_deref().unwrap_or(""),
                p.ref_name.as_deref().unwrap_or(""),
                p.recursive.unwrap_or(false),
                p.per_page.unwrap_or(100),
            )
            .await
        })
    }

    #[tool(
        description = "Compare two branches/tags/SHAs. Shows commits and changed files between them."
    )]
    async fn compare_branches(
        &self,
        Parameters(p): Parameters<CompareBranchesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "compare_branches", &p.project_id, |client| {
            tools::repository::compare_branches(client, &p.project_id, &p.from, &p.to).await
        })
    }

    #[tool(description = "List tags (releases) for a project.")]
    async fn list_tags(
        &self,
        Parameters(p): Parameters<ListTagsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_tags", &p.project_id, |client| {
            tools::repository::list_tags(
                client,
                &p.project_id,
                p.search.as_deref().unwrap_or(""),
                p.per_page.unwrap_or(20),
            )
            .await
        })
    }

    #[tool(description = "Get merge request approval status: who approved, how many remaining.")]
    async fn get_mr_approvals(
        &self,
        Parameters(p): Parameters<GetMrApprovalsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_mr_approvals", "", |client| {
            tools::repository::get_mr_approvals(client, &p.project_id, p.mr_iid).await
        })
    }

    #[tool(
        description = "Commit several files (create, update or delete) in ONE commit on a feature branch — never a protected branch — optionally opening an MR. Create vs update is decided per file. When .gitlab-ci.yml is among them, the new branch's CI configuration is linted and the verdict returned."
    )]
    async fn commit_files(
        &self,
        Parameters(p): Parameters<CommitFilesParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "commit_files");
        let files: Vec<(String, Option<String>, bool)> = p
            .files
            .iter()
            .map(|f| {
                (
                    f.file_path.clone(),
                    f.content.clone(),
                    f.delete.unwrap_or(false),
                )
            })
            .collect();
        simple_tool!(self, p, "commit_files", &p.project_id, |client| {
            tools::repository::commit_files(
                client,
                &p.project_id,
                &p.branch,
                &p.commit_message,
                &files,
                p.source_branch.as_deref().unwrap_or(""),
                p.create_mr.unwrap_or(true),
            )
            .await
        })
    }

    #[tool(
        description = "Create or update a file in a GitLab repo. Always commits to a new branch (never main), optionally creates MR. Use for README fixes, translations, config updates."
    )]
    async fn update_file(
        &self,
        Parameters(p): Parameters<UpdateFileParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "update_file");
        simple_tool!(self, p, "update_file", &p.project_id, |client| {
            tools::repository::update_file(
                client,
                &p.project_id,
                &p.file_path,
                &p.content,
                &p.branch,
                &p.commit_message,
                p.source_branch.as_deref().unwrap_or(""),
                p.create_mr.unwrap_or(true),
            )
            .await
        })
    }

    #[tool(
        description = "List project environments with last deployment info (SHA, branch, status, deployer)."
    )]
    async fn list_environments(
        &self,
        Parameters(p): Parameters<ListEnvironmentsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "list_environments", &p.project_id, |client| {
            tools::repository::list_environments(client, &p.project_id, p.per_page.unwrap_or(20))
                .await
        })
    }

    #[tool(
        description = "Get all-time contributor stats: commits, additions, deletions per person."
    )]
    async fn get_contributors(
        &self,
        Parameters(p): Parameters<GetContributorsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_contributors", &p.project_id, |client| {
            tools::repository::get_contributors(client, &p.project_id).await
        })
    }

    #[tool(description = "Get project-level MR approval rules: who must approve, required count.")]
    async fn get_approval_rules(
        &self,
        Parameters(p): Parameters<GetApprovalRulesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_approval_rules", &p.project_id, |client| {
            tools::repository::get_approval_rules(client, &p.project_id).await
        })
    }

    #[tool(
        description = "Get deployment frequency (DORA metric): deploys per day, by environment and deployer."
    )]
    async fn get_deploy_frequency(
        &self,
        Parameters(p): Parameters<GetDeployFrequencyParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_deploy_frequency", &p.project_id, |client| {
            tools::repository::get_deploy_frequency(
                client,
                &p.project_id,
                p.environment.as_deref().unwrap_or(""),
                p.days.unwrap_or(30),
            )
            .await
        })
    }

    // ─── Lint ───

    #[tool(
        description = "Validate a commit against coding rules (regex-based, zero LLM tokens). Returns only violations grouped by severity."
    )]
    async fn validate_commit(
        &self,
        Parameters(p): Parameters<ValidateCommitParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "validate_commit", &p.project_id, |client| {
            tools::lint::validate_commit(client, &p.project_id, &p.sha).await
        })
    }

    #[tool(
        description = "Validate all commits in a merge request against coding rules. Returns only violations."
    )]
    async fn validate_mr(
        &self,
        Parameters(p): Parameters<ValidateMrParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "validate_mr", &p.project_id, |client| {
            tools::lint::validate_mr(client, &p.project_id, p.mr_iid).await
        })
    }

    #[tool(
        description = "Validate MR using the full unified diff (not individual commits). Catches issues in squashed MRs where commit diffs are minimal. Checks all added lines against Swift, PHP, Kotlin, Go, TypeScript, and global rules."
    )]
    async fn validate_mr_changes(
        &self,
        Parameters(p): Parameters<ValidateMrChangesParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "validate_mr_changes", &p.project_id, |client| {
            tools::lint::validate_mr_changes(client, &p.project_id, p.mr_iid).await
        })
    }

    #[tool(
        description = "Analyze a file's code quality: line count, function count, nesting depth, complexity score, imports, lint violations. Returns metrics with A-F grade."
    )]
    async fn analyze_file(
        &self,
        Parameters(p): Parameters<AnalyzeFileParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "analyze_file", &p.project_id, |client| {
            tools::lint::analyze_file(
                client,
                &p.project_id,
                &p.file_path,
                p.ref_name.as_deref().unwrap_or(""),
            )
            .await
        })
    }

    #[tool(description = "List available coding rules, optionally filtered by language.")]
    async fn list_rules(
        &self,
        Parameters(p): Parameters<ListRulesParams>,
    ) -> Result<CallToolResult, McpError> {
        tool_call!(
            self,
            "list_rules",
            Ok::<String, crate::error::Error>(tools::lint::list_rules(
                p.language.as_deref().unwrap_or("")
            ))
        )
    }

    #[tool(
        description = "Analyze code quality of all source files in a project. Returns per-file scores (A-F), aggregate summary, top issues, and recommendations. Fetches files concurrently."
    )]
    async fn analyze_project(
        &self,
        Parameters(p): Parameters<AnalyzeProjectParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "analyze_project", &p.project_id, |client| {
            tools::lint::analyze_project(
                client,
                &p.project_id,
                p.ref_name.as_deref().unwrap_or(""),
                p.max_files.unwrap_or(50),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Get project statistics: repo size, file counts by type, language breakdown, binary files list."
    )]
    async fn get_project_stats(
        &self,
        Parameters(p): Parameters<GetProjectStatsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_project_stats", &p.project_id, |client| {
            tools::repository::get_project_stats(client, &p.project_id).await
        })
    }

    #[tool(
        description = "Validate recent commits against message conventions (conventional commits, ticket refs, length) and code rules. Skips merge commits."
    )]
    async fn validate_project_commits(
        &self,
        Parameters(p): Parameters<ValidateProjectCommitsParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(
            self,
            p,
            "validate_project_commits",
            &p.project_id,
            |client| tools::lint::validate_project_commits(
                client,
                &p.project_id,
                p.days.unwrap_or(14),
                p.branch.as_deref().unwrap_or("")
            )
            .await
        )
    }

    // ─── AI Adoption ───

    #[tool(
        description = "Scan a GitLab group — or a single project — for AI-assisted development adoption: CLAUDE.md, .claude/agents, skills, MCP configs, other assistants (Copilot/Cursor/Aider/Junie/Gemini/Cline), agent-memory, ADR practice, and Co-Authored-By AI commits. Returns an industry benchmark (maturity tier, config coverage, suggestions) plus per-team scorecard with adoption levels (L0-L3) and quality flags."
    )]
    async fn get_ai_adoption(
        &self,
        Parameters(p): Parameters<GetAiAdoptionParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "get_ai_adoption", &p.group_path, |client| {
            tools::adoption::get_ai_adoption(
                client,
                &p.group_path,
                p.days.unwrap_or(30),
                p.dormant_days.unwrap_or(tools::adoption::DORMANT_DAYS),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Generate an HTML AI adoption report for a GitLab group (or a single project): industry benchmark, level funnel, per-team scorecard, trajectories, in-flight pipeline, quality flags, recommendations. Dark theme with Export PDF. Save to file and open in browser."
    )]
    async fn generate_ai_adoption_report(
        &self,
        Parameters(p): Parameters<GenerateAiAdoptionReportParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(
            self,
            p,
            "generate_ai_adoption_report",
            &p.group_path,
            |client| tools::adoption::generate_ai_adoption_report(
                client,
                &p.group_path,
                p.days.unwrap_or(30),
                p.dormant_days.unwrap_or(tools::adoption::DORMANT_DAYS)
            )
            .await
        )
    }

    // ─── Spec Drift Audit ───

    #[tool(
        description = "Audit a documented spec (e.g. a knowledge-base app-spec article, passed as markdown via `spec`) against a project's code. Reports route drift (cleanup-debt: flagged for removal but still in code; stale-doc: flagged and gone; drift: listed active but missing), reverse drift (undocumented endpoints in code — most precise with `routes_file`), version drift (spec vs latest git tag), and a security check (secrets in the spec, masked, cross-referenced against code). Persists a local map and shows changes since the last audit."
    )]
    async fn audit_spec_drift(
        &self,
        Parameters(p): Parameters<AuditSpecDriftParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "audit_spec_drift", &p.project_id, |client| {
            tools::spec::audit_spec_drift(
                client,
                &p.project_id,
                &p.spec,
                p.ref_name.as_deref().unwrap_or(""),
                p.routes_file.as_deref().unwrap_or(""),
                p.summary_only.unwrap_or(false),
            )
            .await
        })
    }

    #[tool(
        description = "Generate a clickable HTML spec-drift report for a project: version banner, route-drift sections (cleanup-debt/drift/stale-doc), undocumented endpoints, security findings (masked), and changes since the last audit. Dark theme with Export PDF and GitLab file links. Save to file and open in browser."
    )]
    async fn generate_spec_audit_report(
        &self,
        Parameters(p): Parameters<GenerateSpecAuditReportParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(
            self,
            p,
            "generate_spec_audit_report",
            &p.project_id,
            |client| tools::spec::generate_spec_audit_report(
                client,
                &p.project_id,
                &p.spec,
                p.ref_name.as_deref().unwrap_or(""),
                p.routes_file.as_deref().unwrap_or("")
            )
            .await
        )
    }

    #[tool(
        description = "Audit several specs against their repos concurrently (e.g. iOS/Android/Windows/Mac app-spec articles) and roll up into one cross-platform table: per-platform version/cleanup-debt/drift/stale-doc/undocumented/secrets, a needs-attention list, and totals. Each platform audits independently; one failure doesn't sink the rest."
    )]
    async fn sweep_spec_audit(
        &self,
        Parameters(p): Parameters<SweepSpecAuditParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = p
            .targets
            .first()
            .map(|t| t.project_id.clone())
            .unwrap_or_default();
        simple_tool!(self, p, "sweep_spec_audit", &id, |client| {
            let targets: Vec<tools::spec::SweepTarget> = p
                .targets
                .iter()
                .map(|t| tools::spec::SweepTarget {
                    label: t.label.clone().unwrap_or_else(|| t.project_id.clone()),
                    project_id: t.project_id.clone(),
                    spec: t.spec.clone(),
                    ref_name: t.ref_name.clone().unwrap_or_default(),
                    routes_file: t.routes_file.clone().unwrap_or_default(),
                })
                .collect();
            tools::spec::sweep_spec_audit(client, &targets, p.summary_only.unwrap_or(false)).await
        })
    }

    #[tool(
        description = "Generate a clickable HTML cross-team spec-drift report: summary cards (teams, stale versions, drift, undocumented, secrets), a By-Team table linking to per-team detail, a needs-attention list, and collapsible per-team sections (version, drift, stale-doc, undocumented endpoints with GitLab links, masked secrets). Audits all targets concurrently. Save to file and open in browser."
    )]
    async fn generate_sweep_report(
        &self,
        Parameters(p): Parameters<GenerateSweepReportParams>,
    ) -> Result<CallToolResult, McpError> {
        let id = p
            .targets
            .first()
            .map(|t| t.project_id.clone())
            .unwrap_or_default();
        simple_tool!(self, p, "generate_sweep_report", &id, |client| {
            let targets: Vec<tools::spec::SweepTarget> = p
                .targets
                .iter()
                .map(|t| tools::spec::SweepTarget {
                    label: t.label.clone().unwrap_or_else(|| t.project_id.clone()),
                    project_id: t.project_id.clone(),
                    spec: t.spec.clone(),
                    ref_name: t.ref_name.clone().unwrap_or_default(),
                    routes_file: t.routes_file.clone().unwrap_or_default(),
                })
                .collect();
            tools::spec::generate_sweep_report(client, &targets).await
        })
    }
}

// ─── ServerHandler ───

// The router must be the instance's pruned one: since rmcp 3.x the macro defaults to a
// fresh `Self::tool_router()`, which would bring back every tool that read-only mode,
// GITLAB_TOOLSET or DISABLED_TOOLS removed.
#[tool_handler(router = self.tool_router)]
impl ServerHandler for GlMcpServer {
    fn get_info(&self) -> ServerConfig {
        // Set both `name` (programmatic ID) and `title` (display name) so
        // `/mcp` in Claude Code shows e.g. "gl-mcp v0.16.0".
        let version = env!("CARGO_PKG_VERSION");
        let display = format!("gl-mcp v{version}");
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_protocol_version(ProtocolVersion::V_2025_06_18)
            .with_server_info(Implementation::new(display.clone(), version).with_title(display))
            .with_instructions(
                "GitLab MCP server — projects, issues, merge requests, CI/CD pipelines, commits, and code review.",
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(toolset: &str, read_only: bool, disabled: &[&str]) -> Config {
        Config {
            instances: vec![crate::config::GitLabInstance {
                name: "default".into(),
                url: "https://gitlab.example.com".into(),
                token: "x".into(),
            }],
            read_only,
            disabled_tools: disabled.iter().map(|s| s.to_string()).collect(),
            compact: false,
            toolset: toolset.into(),
        }
    }

    #[test]
    fn core_toolset_names_all_exist() {
        // Every CORE_TOOLS entry must name a real registered tool — catches
        // stale entries when tools are renamed or removed.
        let router = GlMcpServer::tool_router();
        for name in tools::CORE_TOOLS {
            assert!(
                router.has_route(name),
                "CORE_TOOLS names unknown tool '{name}'"
            );
        }
    }

    #[test]
    fn build_router_prunes_by_toolset_and_flags() {
        let full = GlMcpServer::build_router(&test_config("full", false, &[]))
            .list_all()
            .len();
        assert!(
            full >= 99,
            "full toolset should expose everything (got {full})"
        );

        // core → exactly the CORE_TOOLS entries (all of which exist, per test above)
        let core = GlMcpServer::build_router(&test_config("core", false, &[]))
            .list_all()
            .len();
        assert_eq!(core, tools::CORE_TOOLS.len());

        // read-only prunes write tools from the listing itself
        let ro = GlMcpServer::build_router(&test_config("full", true, &[]))
            .list_all()
            .len();
        assert_eq!(ro, full - tools::WRITE_TOOLS.len());

        // DISABLED_TOOLS prunes from the listing (not just call time)
        let disabled = GlMcpServer::build_router(&test_config("full", false, &["get_job_log"]))
            .list_all()
            .len();
        assert_eq!(disabled, full - 1);

        // explicit custom list
        let custom =
            GlMcpServer::build_router(&test_config("get_project,list_projects", false, &[]))
                .list_all()
                .len();
        assert_eq!(custom, 2);
    }

    #[test]
    fn toolset_allowlist_resolution() {
        assert!(tools::toolset_allowlist("full").is_none());
        assert!(tools::toolset_allowlist("").is_none());
        assert_eq!(
            tools::toolset_allowlist("core").unwrap().len(),
            tools::CORE_TOOLS.len()
        );
        let custom = tools::toolset_allowlist("Get-Project, list_projects").unwrap();
        assert_eq!(
            custom,
            vec!["get_project".to_string(), "list_projects".to_string()]
        );
    }

    #[test]
    fn test_parse_period_hours() {
        assert_eq!(parse_period("24"), 24);
        assert_eq!(parse_period("48"), 48);
    }

    #[test]
    fn test_parse_period_days() {
        assert_eq!(parse_period("3d"), 72);
        assert_eq!(parse_period("7d"), 168);
    }

    #[test]
    fn test_parse_period_hour_suffix() {
        assert_eq!(parse_period("12h"), 12);
    }

    #[test]
    fn test_parse_period_defaults() {
        assert_eq!(parse_period("invalid"), 24);
        assert_eq!(parse_period(""), 24);
    }

    #[test]
    fn test_strip_markdown() {
        assert_eq!(strip_markdown("**bold**"), "bold");
        assert_eq!(strip_markdown("### Header"), "Header");
        assert_eq!(strip_markdown("## H2"), "H2");
        assert_eq!(strip_markdown("# H1"), "H1");
        assert_eq!(strip_markdown("plain text"), "plain text");
    }

    #[test]
    fn test_strip_markdown_preserves_code_fences() {
        // `#` comments and `**` inside a fence (file reads, logs, diffs) must survive.
        let dockerfile = "```docker\n# RUN apt-get update\nRUN apk add curl\n```";
        assert_eq!(strip_markdown(dockerfile), dockerfile);

        // A markdown file's headings inside a fence are not flattened.
        let md = "```markdown\n# Project X\n## License\n```";
        assert_eq!(strip_markdown(md), md);

        // Prose around a fence is still stripped; the fence is preserved.
        let mixed = "# Title\n```\n# keep me\n```\n**bye**";
        assert_eq!(strip_markdown(mixed), "Title\n```\n# keep me\n```\nbye");
    }
}

#[cfg(test)]
mod shrink_hint_tests {
    use super::shrink_hints_for;
    use crate::params::{GetFileContentParams, ListCommitsParams};

    #[test]
    fn a_tool_is_never_told_to_use_a_parameter_it_lacks() {
        // The bug: every oversized response advised `summary_only=true`, including
        // on tools that have no such parameter — most of them.
        let probe = GetFileContentParams {
            project_id: String::new(),
            file_path: String::new(),
            start_line: None,
            end_line: None,
            pattern: None,
            ref_name: None,
            instance: None,
        };
        let hints = shrink_hints_for(&probe);
        assert!(
            !hints.contains("summary_only"),
            "get_file_content has no summary_only: {hints}"
        );
        // It should name the levers it does have.
        assert!(hints.contains("pattern"), "{hints}");
        assert!(hints.contains("start_line"), "{hints}");
    }

    #[test]
    fn a_tool_that_has_summary_only_is_told_about_it_first() {
        let probe = ListCommitsParams {
            project_id: String::new(),
            branch: None,
            all_branches: None,
            author: None,
            since: None,
            until: None,
            per_page: None,
            summary_only: None,
            instance: None,
        };
        let hints = shrink_hints_for(&probe);
        assert!(hints.contains("summary_only"), "{hints}");
        // Most effective lever leads.
        assert!(
            hints.find("summary_only") < hints.find("per_page"),
            "ordering should put the strongest lever first: {hints}"
        );
    }
}
