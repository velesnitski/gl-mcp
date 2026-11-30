//! MCP tool registrations: Projects (ADR 085).

#[allow(unused_imports)]
use super::*;

#[tool_router(router = projects_router, vis = "pub(super)")]
impl GlMcpServer {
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
}
