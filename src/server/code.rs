//! MCP tool registrations: Repository, Lint, AI Adoption, Spec Drift Audit (ADR 085).

#[allow(unused_imports)]
use super::*;

#[tool_router(router = code_router, vis = "pub(super)")]
impl GlMcpServer {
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
        description = "Scan a GitLab group — or a single project, or a GitHub repository link (needs GITHUB_TOKEN for private repos) — for AI-assisted development adoption: CLAUDE.md, .claude/agents, skills, MCP configs, other assistants (Copilot/Cursor/Aider/Junie/Gemini/Cline), agent-memory, ADR practice, and Co-Authored-By AI commits. Returns an industry benchmark (maturity tier, config coverage, suggestions) plus per-team scorecard with adoption levels (L0-L3) and quality flags."
    )]
    async fn get_ai_adoption(
        &self,
        Parameters(p): Parameters<GetAiAdoptionParams>,
    ) -> Result<CallToolResult, McpError> {
        let client = adoption_client(&self.resolver, &p.instance, &p.group_path)?;
        tool_call!(
            self,
            "get_ai_adoption",
            tools::adoption::get_ai_adoption(
                client,
                &p.group_path,
                p.days.unwrap_or(30),
                p.dormant_days.unwrap_or(tools::adoption::DORMANT_DAYS),
                p.summary_only.unwrap_or(false),
                p.author.as_deref(),
            )
            .await,
            shrink_hints_for(&p)
        )
    }

    #[tool(
        description = "Generate an HTML AI adoption report for a GitLab group (or a single project, or a GitHub repository link): industry benchmark, level funnel, per-team scorecard, trajectories, in-flight pipeline, quality flags, recommendations. Dark theme with Export PDF. Save to file and open in browser."
    )]
    async fn generate_ai_adoption_report(
        &self,
        Parameters(p): Parameters<GenerateAiAdoptionReportParams>,
    ) -> Result<CallToolResult, McpError> {
        let client = adoption_client(&self.resolver, &p.instance, &p.group_path)?;
        tool_call!(
            self,
            "generate_ai_adoption_report",
            tools::adoption::generate_ai_adoption_report(
                client,
                &p.group_path,
                p.days.unwrap_or(30),
                p.dormant_days.unwrap_or(tools::adoption::DORMANT_DAYS),
                p.author.as_deref(),
            )
            .await,
            shrink_hints_for(&p)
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
