//! merge_requests: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// List merge requests.
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn list_merge_requests(
    client: &GitLabClient,
    project_id: &str,
    state: &str,
    author: &str,
    scope: &str,
    created_after: &str,
    opened_before: &str,
    group_id: &str,
    per_page: u32,
    summary_only: bool,
    include_descriptions: bool,
) -> Result<String> {
    let per_page_str = per_page.to_string();
    let path = if !group_id.is_empty() {
        format!("/groups/{}/merge_requests", urlencoding::encode(group_id))
    } else if project_id.is_empty() {
        "/merge_requests".to_string()
    } else {
        format!(
            "/projects/{}/merge_requests",
            urlencoding::encode(project_id)
        )
    };

    let mut params: Vec<(&str, &str)> = vec![
        ("per_page", &per_page_str),
        ("order_by", "updated_at"),
        ("sort", "desc"),
    ];
    if !state.is_empty() {
        params.push(("state", state));
    }
    if !author.is_empty() {
        params.push(("author_username", author));
    }
    if !scope.is_empty() {
        params.push(("scope", scope));
    }
    if !created_after.is_empty() {
        params.push(("created_after", created_after));
    }
    if !opened_before.is_empty() {
        params.push(("created_before", opened_before));
    }

    let mrs: Vec<Value> = client.get(&path, &params).await?;

    Ok(render_list_merge_requests(
        summary_only,
        include_descriptions,
        mrs,
    ))
}

/// Create a merge request with smart defaults.
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn create_merge_request(
    client: &GitLabClient,
    project_id: &str,
    source_branch: &str,
    target_branch: &str,
    title: &str,
    description: &str,
    labels: &str,
    assignee: &str,
    reviewers: &str,
    squash: bool,
    remove_source_branch: bool,
    draft: bool,
) -> Result<String> {
    let enc = urlencoding::encode(project_id);

    // 1. Resolve target branch if empty — use project default
    let actual_target = if target_branch.is_empty() {
        let proj: Value = client.get(&format!("/projects/{enc}"), &[]).await?;
        proj["default_branch"]
            .as_str()
            .unwrap_or("main")
            .to_string()
    } else {
        target_branch.to_string()
    };

    // 2. Check source branch exists
    let branches_path = format!(
        "/projects/{enc}/repository/branches/{}",
        urlencoding::encode(source_branch)
    );
    let branch_check: std::result::Result<Value, _> = client.get(&branches_path, &[]).await;
    if branch_check.is_err() {
        return Err(Error::user_input(format!(
            "Source branch `{source_branch}` not found in project `{project_id}`."
        )));
    }

    // 3. Check for existing open MR with same source→target
    let existing: Vec<Value> = client
        .get(
            &format!("/projects/{enc}/merge_requests"),
            &[
                ("source_branch", source_branch),
                ("target_branch", &actual_target),
                ("state", "opened"),
            ],
        )
        .await?;
    if !existing.is_empty() {
        let mr = &existing[0];
        let iid = mr["iid"].as_u64().unwrap_or(0);
        let url = mr["web_url"].as_str().unwrap_or("?");
        return Ok(format!(
            "**MR already exists:** !{iid} ({source_branch} → {actual_target})\n**URL:** {url}"
        ));
    }

    // 4. Auto-generate title from branch if not provided
    let actual_title = if title.is_empty() {
        title_from_branch(source_branch)
    } else {
        title.to_string()
    };

    // 5. Auto-generate description from commits between source and target
    let actual_description = if description.is_empty() {
        let compare: Value = client
            .get(
                &format!("/projects/{enc}/repository/compare"),
                &[("from", actual_target.as_str()), ("to", source_branch)],
            )
            .await
            .unwrap_or(Value::Null);

        let commits = compare["commits"].as_array();
        if let Some(commits) = commits {
            if commits.is_empty() {
                String::new()
            } else {
                let mut lines = vec!["## Commits".to_string(), String::new()];
                for c in commits.iter().rev() {
                    let short = c["short_id"].as_str().unwrap_or("?");
                    let msg = c["title"].as_str().unwrap_or("?");
                    lines.push(format!("- `{short}` {msg}"));
                }
                lines.join("\n")
            }
        } else {
            String::new()
        }
    } else {
        description.to_string()
    };

    // 6. Resolve assignee and reviewer user IDs
    let mut body = serde_json::json!({
        "source_branch": source_branch,
        "target_branch": actual_target,
        "title": if draft { format!("Draft: {actual_title}") } else { actual_title.clone() },
        "squash": squash,
        "remove_source_branch": remove_source_branch,
    });

    if !actual_description.is_empty() {
        body["description"] = Value::String(actual_description);
    }

    if !labels.is_empty() {
        body["labels"] = Value::String(labels.to_string());
    }

    if !assignee.is_empty() {
        // Soft resolution: an unknown (or unreachable) assignee must not block
        // MR creation — the MR is the point, the assignee is an enrichment.
        if let Ok(Some(id)) = super::super::users::lookup_user_id(client, assignee).await {
            body["assignee_id"] = Value::Number(id.into());
        }
    }

    if !reviewers.is_empty() {
        let mut reviewer_ids = Vec::new();
        for username in reviewers
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            if let Ok(Some(id)) = super::super::users::lookup_user_id(client, username).await {
                reviewer_ids.push(Value::Number(id.into()));
            }
        }
        if !reviewer_ids.is_empty() {
            body["reviewer_ids"] = Value::Array(reviewer_ids);
        }
    }

    // 7. Create the MR
    let mr: Value = client
        .post(&format!("/projects/{enc}/merge_requests"), &body)
        .await?;

    let iid = mr["iid"].as_u64().unwrap_or(0);
    let web_url = mr["web_url"].as_str().unwrap_or("?");
    let state = mr["state"].as_str().unwrap_or("?");
    let mr_title = mr["title"].as_str().unwrap_or("?");
    let src = mr["source_branch"].as_str().unwrap_or("?");
    let tgt = mr["target_branch"].as_str().unwrap_or("?");

    // 8. Diff stats. The MR's own /changes is filled in asynchronously and reads
    // as "0 files" right after creation; compare (merge base → source) is
    // computed on request, so it is right the first time.
    let compare: std::result::Result<Value, _> = client
        .get(
            &format!("/projects/{enc}/repository/compare"),
            &[("from", tgt), ("to", src), ("straight", "false")],
        )
        .await;
    let diff_stats = match compare {
        Ok(c) => render_diff_stats(c["diffs"].as_array().map(Vec::as_slice).unwrap_or(&[])),
        Err(_) => "unknown".to_string(),
    };

    Ok(format!(
        "**Created: !{iid}** [{state}] {mr_title}\n\
         **Branch:** {src} → {tgt}\n\
         **Changes:** {diff_stats}\n\
         **URL:** {web_url}"
    ))
}

/// Get a single merge request with details.
pub async fn get_merge_request(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
    include_notes: bool,
) -> Result<String> {
    let path = format!(
        "/projects/{}/merge_requests/{}",
        urlencoding::encode(project_id),
        mr_iid
    );
    let mr: Value = client.get(&path, &[]).await?;

    let title = mr["title"].as_str().unwrap_or("?");
    let state = mr["state"].as_str().unwrap_or("?");
    let desc = mr["description"].as_str().unwrap_or("");
    let author = mr["author"]["username"].as_str().unwrap_or("?");
    let source = mr["source_branch"].as_str().unwrap_or("?");
    let target = mr["target_branch"].as_str().unwrap_or("?");
    let web_url = mr["web_url"].as_str().unwrap_or("");
    let created = mr["created_at"].as_str().unwrap_or("?");
    let updated = mr["updated_at"].as_str().unwrap_or("?");
    let pipeline_status = mr["pipeline"]["status"].as_str().unwrap_or("none");
    let merge_status = mr["detailed_merge_status"].as_str().unwrap_or("?");
    let changes = mr["changes_count"].as_str().unwrap_or("?");

    // GitLab keeps reporting a normal detailed_merge_status (e.g. "mergeable") for
    // merge requests in ARCHIVED projects — but archived projects are read-only, so
    // the merge is rejected. Trusting merge_status alone silently wastes work. Only
    // worth the lookup while the MR is open; cached so repeated calls on the same
    // project don't refetch.
    let archived = if state == "opened" {
        let p: Value = client
            .get_cached(
                &format!("project_archived:{project_id}"),
                &format!("/projects/{}", urlencoding::encode(project_id)),
                &[],
                60,
            )
            .await
            .unwrap_or(Value::Null);
        p["archived"].as_bool().unwrap_or(false)
    } else {
        false
    };

    let merge_status_line = if archived {
        format!(
            "**Merge status:** ⚠️ **BLOCKED — project is ARCHIVED** (read-only). GitLab reports `{merge_status}`, but any merge will be rejected."
        )
    } else {
        format!("**Merge status:** {merge_status}")
    };

    let reviewers: Vec<&str> = mr["reviewers"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v["username"].as_str()).collect())
        .unwrap_or_default();

    let labels: Vec<&str> = mr["labels"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();

    let mut parts = vec![
        format!("# !{mr_iid}: {title}"),
        String::new(),
        format!("**State:** {state}"),
        format!("**Branch:** {source} → {target}"),
        format!("**Author:** @{author}"),
        format!("**Assignee:** {}", assignee_display(&mr)),
        format!("**Pipeline:** {pipeline_status}"),
        merge_status_line,
        format!("**Changes:** {changes} files"),
        format!("**Created:** {created}"),
        format!("**Updated:** {updated}"),
        format!("**URL:** {web_url}"),
    ];

    if !reviewers.is_empty() {
        parts.push(format!(
            "**Reviewers:** {}",
            reviewers
                .iter()
                .map(|r| format!("@{r}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    if !labels.is_empty() {
        parts.push(format!("**Labels:** {}", labels.join(", ")));
    }

    if !desc.is_empty() {
        parts.push(String::new());
        parts.push(format!("## Description\n{desc}"));
    }

    if include_notes {
        let notes_path = format!(
            "/projects/{}/merge_requests/{}/notes",
            urlencoding::encode(project_id),
            mr_iid
        );
        let notes: Vec<Value> = client
            .get(&notes_path, &[("per_page", "50"), ("sort", "asc")])
            .await?;

        let user_notes: Vec<&Value> = notes
            .iter()
            .filter(|n| !n["system"].as_bool().unwrap_or(true))
            .collect();

        if !user_notes.is_empty() {
            parts.push(String::new());
            parts.push(format!("## Comments ({})", user_notes.len()));
            for n in &user_notes {
                let author = n["author"]["username"].as_str().unwrap_or("?");
                let body = n["body"].as_str().unwrap_or("");
                parts.push(format!("**@{author}:** {body}"));
                parts.push(String::new());
            }
        }
    }

    Ok(parts.join("\n"))
}

/// Get MR review turnaround stats for a project or group.
pub async fn get_mr_turnaround(
    client: &GitLabClient,
    project_id: &str,
    group_id: &str,
    days: u32,
) -> Result<String> {
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let path = if !group_id.is_empty() {
        format!("/groups/{}/merge_requests", urlencoding::encode(group_id))
    } else if !project_id.is_empty() {
        format!(
            "/projects/{}/merge_requests",
            urlencoding::encode(project_id)
        )
    } else {
        "/merge_requests".to_string()
    };

    let mrs: Vec<Value> = client
        .get(
            &path,
            &[
                ("state", "merged"),
                ("created_after", &since),
                ("per_page", "50"),
                ("order_by", "updated_at"),
                ("sort", "desc"),
            ],
        )
        .await?;

    Ok(render_get_mr_turnaround(project_id, group_id, days, mrs))
}

/// Compact MR dashboard for a group: open count, avg age, reviewer bottlenecks.
pub async fn get_mr_dashboard(
    client: &GitLabClient,
    group_id: &str,
    summary_only: bool,
) -> Result<String> {
    let path = format!("/groups/{}/merge_requests", urlencoding::encode(group_id));

    let mrs: Vec<Value> = client
        .get(
            &path,
            &[
                ("state", "opened"),
                ("per_page", "100"),
                ("order_by", "created_at"),
                ("sort", "asc"),
            ],
        )
        .await?;

    Ok(render_get_mr_dashboard(
        group_id,
        summary_only,
        mrs,
        chrono::Utc::now(),
    ))
}

/// Get MR review depth: comments/discussions per MR before merge.
pub async fn get_mr_review_depth(
    client: &GitLabClient,
    project_id: &str,
    group_id: &str,
    days: u32,
    summary_only: bool,
) -> Result<String> {
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let path = if !group_id.is_empty() {
        format!("/groups/{}/merge_requests", urlencoding::encode(group_id))
    } else if !project_id.is_empty() {
        format!(
            "/projects/{}/merge_requests",
            urlencoding::encode(project_id)
        )
    } else {
        "/merge_requests".to_string()
    };

    let mrs: Vec<Value> = client
        .get(
            &path,
            &[
                ("state", "merged"),
                ("created_after", &since),
                ("per_page", "30"),
                ("order_by", "updated_at"),
                ("sort", "desc"),
            ],
        )
        .await?;

    if mrs.is_empty() {
        return Ok("No merged MRs found in this period.".to_string());
    }

    struct ReviewInfo {
        iid: u64,
        project: String,
        title: String,
        author: String,
        discussions: u64,
        user_notes: u64,
    }

    let mut infos: Vec<ReviewInfo> = Vec::new();

    for mr in &mrs {
        let Some(project) = mr_project_path(mr) else {
            continue;
        };
        let iid = mr["iid"].as_u64().unwrap_or(0);
        let title = mr["title"].as_str().unwrap_or("?").to_string();
        let author = mr["author"]["username"].as_str().unwrap_or("?").to_string();

        // Fetch discussions count from API
        let proj_path = mr["source_project_id"].as_u64().unwrap_or(0);
        let disc_path = format!("/projects/{}/merge_requests/{}/discussions", proj_path, iid);
        let discussions: Vec<Value> = client
            .get(&disc_path, &[("per_page", "100")])
            .await
            .or_default_logged();
        let non_system = discussions
            .iter()
            .filter(|d| {
                d["notes"]
                    .as_array()
                    .map(|notes| notes.iter().any(|n| !n["system"].as_bool().unwrap_or(true)))
                    .unwrap_or(false)
            })
            .count() as u64;
        // GitHub lists carry no comment count.
        let user_notes = mr["user_notes_count"].as_u64().unwrap_or_else(|| {
            discussions
                .iter()
                .filter_map(|d| d["notes"].as_array())
                .flatten()
                .filter(|n| !n["system"].as_bool().unwrap_or(true))
                .count() as u64
        });

        infos.push(ReviewInfo {
            iid,
            project,
            title,
            author,
            discussions: non_system,
            user_notes,
        });
    }

    let total_notes: u64 = infos.iter().map(|i| i.user_notes).sum();
    let total_discussions: u64 = infos.iter().map(|i| i.discussions).sum();
    let avg_notes = total_notes as f64 / infos.len() as f64;
    let avg_disc = total_discussions as f64 / infos.len() as f64;
    let zero_review = infos.iter().filter(|i| i.user_notes == 0).count();

    if summary_only {
        let scope = if !group_id.is_empty() {
            group_id
        } else {
            project_id
        };
        let zero_pct = zero_review as f64 / infos.len() as f64 * 100.0;
        return Ok(format!(
            "{scope}: {} MRs, avg {:.1} comments/MR, {zero_review} zero-comment ({zero_pct:.0}%)",
            infos.len(),
            avg_notes
        ));
    }

    let scope = if !group_id.is_empty() {
        group_id
    } else {
        project_id
    };
    let mut lines = vec![
        format!(
            "**Review Depth: {scope}** (last {days}d, {} MRs)\n",
            infos.len()
        ),
        "| Metric | Value |".to_string(),
        "|--------|-------|".to_string(),
        format!("| Avg comments/MR | {:.1} |", avg_notes),
        format!("| Avg discussions/MR | {:.1} |", avg_disc),
        format!(
            "| Zero-comment MRs | {} ({:.0}%) |",
            zero_review,
            zero_review as f64 / infos.len() as f64 * 100.0
        ),
    ];

    // Per-author depth
    let mut by_author: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
    for i in &infos {
        let e = by_author.entry(i.author.clone()).or_default();
        e.0 += 1; // MRs
        e.1 += i.user_notes; // comments
        e.2 += i.discussions; // discussions
    }
    lines.push(String::new());
    lines.push("**By author:**".to_string());
    for (author, (mrs_count, notes, disc)) in &by_author {
        let avg = *notes as f64 / *mrs_count as f64;
        lines.push(format!(
            "- @{author}: {mrs_count} MRs, {notes} comments ({avg:.1} avg), {disc} discussions"
        ));
    }

    // Most-discussed MRs
    infos.sort_by_key(|x| std::cmp::Reverse(x.discussions));
    lines.push(String::new());
    lines.push("**Most discussed:**".to_string());
    for i in infos.iter().take(5) {
        lines.push(format!(
            "- {}!{} {} (@{}) — {} discussions, {} comments",
            i.project, i.iid, i.title, i.author, i.discussions, i.user_notes
        ));
    }

    Ok(lines.join("\n"))
}

/// Classify MRs by category (feature, hotfix, bugfix, chore) based on branch names and titles.
pub async fn get_mr_categories(
    client: &GitLabClient,
    project_id: &str,
    group_id: &str,
    state: &str,
    days: u32,
) -> Result<String> {
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let path = if !group_id.is_empty() {
        format!("/groups/{}/merge_requests", urlencoding::encode(group_id))
    } else if !project_id.is_empty() {
        format!(
            "/projects/{}/merge_requests",
            urlencoding::encode(project_id)
        )
    } else {
        "/merge_requests".to_string()
    };

    let state_param = if state.is_empty() { "all" } else { state };
    let mrs: Vec<Value> = client
        .get(
            &path,
            &[
                ("state", state_param),
                ("created_after", &since),
                ("per_page", "100"),
                ("order_by", "created_at"),
                ("sort", "desc"),
            ],
        )
        .await?;

    if mrs.is_empty() {
        return Ok("No MRs found in this period.".to_string());
    }

    fn classify(branch: &str, title: &str) -> &'static str {
        let b = branch.to_lowercase();
        let t = title.to_lowercase();
        if b.starts_with("hotfix/") || b.starts_with("hotfix-") || t.starts_with("hotfix") {
            return "hotfix";
        }
        if b.starts_with("bugfix/") || b.starts_with("fix/") || t.starts_with("fix") {
            return "bugfix";
        }
        if b.starts_with("feature/") || b.starts_with("feat/") || t.starts_with("feat") {
            return "feature";
        }
        if b.starts_with("chore/")
            || b.starts_with("refactor/")
            || t.starts_with("chore")
            || t.starts_with("refactor")
        {
            return "chore";
        }
        if b.starts_with("docs/") || t.starts_with("docs") {
            return "docs";
        }
        if b.starts_with("test/") || t.starts_with("test") {
            return "test";
        }
        if b.starts_with("ci/") || b.starts_with("devops/") {
            return "ci/devops";
        }
        "other"
    }

    let mut by_category: BTreeMap<&str, Vec<(&str, &str, &str)>> = BTreeMap::new(); // category -> [(title, author, state)]
    let mut by_author_cat: BTreeMap<String, BTreeMap<&str, u32>> = BTreeMap::new();

    for mr in &mrs {
        let branch = mr["source_branch"].as_str().unwrap_or("");
        let title = mr["title"].as_str().unwrap_or("?");
        let author = mr["author"]["username"].as_str().unwrap_or("?");
        let mr_state = mr["state"].as_str().unwrap_or("?");
        let cat = classify(branch, title);
        by_category
            .entry(cat)
            .or_default()
            .push((title, author, mr_state));
        *by_author_cat
            .entry(author.to_string())
            .or_default()
            .entry(cat)
            .or_default() += 1;
    }

    let scope = if !group_id.is_empty() {
        group_id
    } else {
        project_id
    };
    let mut lines = vec![
        format!(
            "**MR Categories: {scope}** (last {days}d, {} MRs, state: {state_param})\n",
            mrs.len()
        ),
        "| Category | Count | % |".to_string(),
        "|----------|-------|---|".to_string(),
    ];

    let total = mrs.len() as f64;
    let mut sorted_cats: Vec<_> = by_category.iter().collect();
    sorted_cats.sort_by_key(|x| std::cmp::Reverse(x.1.len()));

    for (cat, items) in &sorted_cats {
        let pct = items.len() as f64 / total * 100.0;
        lines.push(format!("| {} | {} | {:.0}% |", cat, items.len(), pct));
    }

    // Author x Category matrix
    lines.push(String::new());
    lines.push("**By author:**".to_string());
    for (author, cats) in &by_author_cat {
        let parts: Vec<String> = cats
            .iter()
            .map(|(cat, count)| format!("{cat}: {count}"))
            .collect();
        lines.push(format!("- @{author}: {}", parts.join(", ")));
    }

    Ok(lines.join("\n"))
}

/// Decompose MR merge time into queue time (creation → first review) and review time (first review → merge).
pub async fn get_mr_timeline(
    client: &GitLabClient,
    project_id: &str,
    group_id: &str,
    days: u32,
    summary_only: bool,
) -> Result<String> {
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let path = if !group_id.is_empty() {
        format!("/groups/{}/merge_requests", urlencoding::encode(group_id))
    } else if !project_id.is_empty() {
        format!(
            "/projects/{}/merge_requests",
            urlencoding::encode(project_id)
        )
    } else {
        "/merge_requests".to_string()
    };

    let mrs: Vec<Value> = client
        .get(
            &path,
            &[
                ("state", "merged"),
                ("created_after", &since),
                ("per_page", "30"),
                ("order_by", "updated_at"),
                ("sort", "desc"),
            ],
        )
        .await?;

    if mrs.is_empty() {
        return Ok("No merged MRs found in this period.".to_string());
    }

    struct Timeline {
        iid: u64,
        project: String,
        title: String,
        author: String,
        total_hours: f64,
        queue_hours: f64,  // creation → first non-author action
        review_hours: f64, // first non-author action → merge
        had_review: bool,
    }

    let mut timelines: Vec<Timeline> = Vec::new();

    for mr in &mrs {
        let created_str = mr["created_at"].as_str().unwrap_or("");
        let merged_str = mr["merged_at"].as_str().unwrap_or("");
        let created = chrono::DateTime::parse_from_rfc3339(created_str).ok();
        let merged = chrono::DateTime::parse_from_rfc3339(merged_str).ok();
        let (Some(created_dt), Some(merged_dt)) = (created, merged) else {
            continue;
        };

        let Some(project) = mr_project_path(mr) else {
            continue;
        };
        let iid = mr["iid"].as_u64().unwrap_or(0);
        let title = mr["title"].as_str().unwrap_or("?").to_string();
        let author = mr["author"]["username"].as_str().unwrap_or("?").to_string();
        let project_id_num = mr["source_project_id"].as_u64().unwrap_or(0);

        let total_hours = (merged_dt - created_dt).num_minutes() as f64 / 60.0;

        // Fetch notes to find first non-author action
        let notes_path = format!("/projects/{}/merge_requests/{}/notes", project_id_num, iid);
        let notes: Vec<Value> = client
            .get(&notes_path, &[("per_page", "50"), ("sort", "asc")])
            .await
            .or_default_logged();

        let first_review_ts = notes.iter().find_map(|n| {
            let note_author = n["author"]["username"].as_str().unwrap_or("");
            let is_system = n["system"].as_bool().unwrap_or(false);
            // Find first non-author activity (comment or system approval)
            if note_author != author
                || (is_system && n["body"].as_str().unwrap_or("").contains("approved"))
            {
                n["created_at"]
                    .as_str()
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            } else {
                None
            }
        });

        let (queue_hours, review_hours, had_review) = if let Some(review_dt) = first_review_ts {
            let q = (review_dt - created_dt).num_minutes() as f64 / 60.0;
            let r = (merged_dt - review_dt).num_minutes() as f64 / 60.0;
            (q.max(0.0), r.max(0.0), true)
        } else {
            (total_hours, 0.0, false)
        };

        timelines.push(Timeline {
            iid,
            project,
            title,
            author,
            total_hours,
            queue_hours,
            review_hours,
            had_review,
        });
    }

    if timelines.is_empty() {
        return Ok("No MRs with valid timestamps found.".to_string());
    }

    let count = timelines.len();
    let avg_total = timelines.iter().map(|t| t.total_hours).sum::<f64>() / count as f64;
    let avg_queue = timelines.iter().map(|t| t.queue_hours).sum::<f64>() / count as f64;
    let avg_review = timelines
        .iter()
        .filter(|t| t.had_review)
        .map(|t| t.review_hours)
        .sum::<f64>()
        / timelines.iter().filter(|t| t.had_review).count().max(1) as f64;
    let no_review_count = timelines.iter().filter(|t| !t.had_review).count();

    if summary_only {
        let scope = if !group_id.is_empty() {
            group_id
        } else {
            project_id
        };
        let no_review_pct = no_review_count as f64 / count as f64 * 100.0;
        return Ok(format!(
            "{scope}: avg total {:.1}h (queue {:.1}h, review {:.1}h), {no_review_count} no-review ({no_review_pct:.0}%)",
            avg_total, avg_queue, avg_review
        ));
    }

    let scope = if !group_id.is_empty() {
        group_id
    } else {
        project_id
    };
    let mut lines = vec![
        format!("**MR Timeline: {scope}** (last {days}d, {count} MRs)\n"),
        "| Phase | Avg Time |".to_string(),
        "|-------|----------|".to_string(),
        format!("| Total (creation → merge) | {:.1}h |", avg_total),
        format!("| Queue (creation → first review) | {:.1}h |", avg_queue),
        format!("| Review (first review → merge) | {:.1}h |", avg_review),
        format!(
            "| No review activity | {} ({:.0}%) |",
            no_review_count,
            no_review_count as f64 / count as f64 * 100.0
        ),
    ];

    // Longest queue times
    timelines.sort_by(|a, b| b.queue_hours.total_cmp(&a.queue_hours));
    lines.push(String::new());
    lines.push("**Longest queue (waiting for first review):**".to_string());
    for t in timelines.iter().take(5) {
        let queue_str = if t.queue_hours > 24.0 {
            format!("{:.1}d", t.queue_hours / 24.0)
        } else {
            format!("{:.1}h", t.queue_hours)
        };
        let review_note = if t.had_review {
            format!(", review: {:.1}h", t.review_hours)
        } else {
            ", no review".to_string()
        };
        lines.push(format!(
            "- {}!{} {} (@{}) — queue: {queue_str}{review_note}",
            t.project, t.iid, t.title, t.author
        ));
    }

    Ok(lines.join("\n"))
}
