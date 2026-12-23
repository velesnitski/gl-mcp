//! MCP tool registrations: Pipelines, Branches (ADR 085).

#[allow(unused_imports)]
use super::*;

#[tool_router(router = ci_router, vis = "pub(super)")]
impl GlMcpServer {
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
        description = "Why a failed job could not connect to a server (SSH/Ansible), and what fixes it. Compares which runners reached which servers in this project's recent job logs, then recommends a runner tag, a retry, or the access to ask for. Says 'untested' instead of guessing. Read-only."
    )]
    async fn diagnose_job(
        &self,
        Parameters(p): Parameters<DiagnoseJobParams>,
    ) -> Result<CallToolResult, McpError> {
        simple_tool!(self, p, "diagnose_job", &p.project_id, |client| {
            tools::pipelines::diagnose_job(client, &p.project_id, p.job_id).await
        })
    }

    #[tool(
        description = "Fix a failed job whose runner cannot connect to a server: repeats the diagnose_job analysis and, only when job logs prove another runner tag works, opens a merge request setting that job's tags in .gitlab-ci.yml. Never merges."
    )]
    async fn fix_job_runner(
        &self,
        Parameters(p): Parameters<FixJobRunnerParams>,
    ) -> Result<CallToolResult, McpError> {
        write_guard!(self, "fix_job_runner");
        simple_tool!(self, p, "fix_job_runner", &p.project_id, |client| {
            tools::pipelines::fix_job_runner(
                client,
                &p.project_id,
                p.job_id,
                p.allow_untested.unwrap_or(false),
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
}
