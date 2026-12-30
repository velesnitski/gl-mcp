//! MCP tool registrations: Commits & Diffs (ADR 085).

#[allow(unused_imports)]
use super::*;

#[tool_router(router = commits_router, vis = "pub(super)")]
impl GlMcpServer {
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
        description = "Audit pinned dependencies for known vulnerabilities across one project or a whole group: reads lockfiles over the API (Cargo, npm/yarn/pnpm/bun, Composer, Go, Poetry/Pipfile/requirements, Bundler, Gradle) and matches every pinned public package against OSV.dev (GitHub, RustSec, Go, PyPA advisories). Reads go.mod (not go.sum), Swift Package.resolved and Gradle version catalogs too. One row per vulnerable package: worst severity, merged advisories, the version that fixes them all, runtime vs dev, where it is pinned, plus what could not be audited. Also checks infrastructure for end of life (endoflife.date): base images in Dockerfiles, compose/CI/Kubernetes YAML and Helm values, platform versions in Terraform (Kubernetes, managed databases), Terraform providers (OSV), and the GitLab instance and its runners. Internal packages (GitLab-hosted, git, path) are never sent out; only public product names go to endoflife.date."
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
            // An error means the user is not on this instance: skipped silently.
            if let Ok(text) = tools::commits::get_user_activity(client, &p.username, hours).await
                && !text.contains("No activity.")
            {
                all_outputs.push(format!("### Instance: {name}\n\n{text}"));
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
}
