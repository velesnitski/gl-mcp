//! MCP tool registrations: Issues, Labels & Milestones, Merge Requests, MR Actions (ADR 085).

#[allow(unused_imports)]
use super::*;

#[tool_router(router = issues_mrs_router, vis = "pub(super)")]
impl GlMcpServer {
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
}
