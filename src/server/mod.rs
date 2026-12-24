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
use crate::github;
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
    ///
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

    /// Every tool, from the per-area routers (one file per area, ADR 085).
    pub(crate) fn tool_router() -> rmcp::handler::server::tool::ToolRouter<Self> {
        Self::projects_router()
            + Self::issues_mrs_router()
            + Self::ci_router()
            + Self::commits_router()
            + Self::code_router()
    }
}

// ─── ServerHandler ───

// The router must be the instance's pruned one: since rmcp 3.x the macro defaults to a
// fresh `Self::tool_router()`, which would bring back every tool that read-only mode,
// GITLAB_TOOLSET or DISABLED_TOOLS removed.
#[tool_handler(router = self.tool_router)]
impl ServerHandler for GlMcpServer {
    /// Every tool call. A GitHub target (ADR 096) is allowed only for tools tested
    /// there, and whatever made its data incomplete is put on top of the answer.
    async fn call_tool(
        &self,
        mut request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, McpError> {
        use rmcp::handler::server::tool::ToolCallContext;
        let taken = self
            .config
            .instances
            .iter()
            .any(|i| i.name == github::INSTANCE);
        let github = !taken && request.arguments.as_ref().is_some_and(github::is_target);
        if !github {
            let call = ToolCallContext::new(self, request, context);
            return self.tool_router.call(call).await;
        }
        if !github::TOOLS.contains(&request.name.as_ref()) {
            let msg = format!(
                "`{}` does not support GitHub. Tools that do: {}.",
                request.name,
                github::TOOLS.join(", ")
            );
            return Ok(CallToolResult::error(vec![Content::text(msg)]).into());
        }
        if let Some(args) = request.arguments.as_mut() {
            args.insert("instance".into(), github::INSTANCE.into());
        }
        let call = ToolCallContext::new(self, request, context);
        let (response, notes) = github::with_notes(self.tool_router.call(call)).await;
        let mut response = response?;
        if let rmcp::model::CallToolResponse::Complete(result) = &mut response
            && !notes.is_empty()
            && result.is_error != Some(true)
        {
            let warning = format!("⚠️ GitHub data is incomplete: {}.", notes.join("; "));
            result.content.insert(0, Content::text(warning));
        }
        Ok(response)
    }

    fn get_info(&self) -> ServerConfig {
        // Set both `name` (programmatic ID) and `title` (display name) so
        // `/mcp` in Claude Code shows e.g. "gl-mcp v0.16.0".
        let version = env!("CARGO_PKG_VERSION");
        let display = format!("gl-mcp v{version}");
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_protocol_version(ProtocolVersion::V_2025_06_18)
            .with_server_info(Implementation::new(display.clone(), version).with_title(display))
            .with_instructions(
                "GitLab MCP server — projects, issues, merge requests, CI/CD pipelines, commits, and code review. Many read tools also take a GitHub repository: pass its link as project_id.",
            )
    }
}

mod ci;
mod code;
mod commits;
mod issues_mrs;
mod projects;

#[cfg(test)]
mod github_tests;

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
