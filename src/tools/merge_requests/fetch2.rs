//! merge_requests: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Cross-group MR dashboard: aggregates multiple groups.
pub async fn get_org_mr_dashboard(client: &GitLabClient, group_ids: &[&str]) -> Result<String> {
    let now = chrono::Utc::now();

    struct GroupStats {
        name: String,
        open: u32,
        drafts: u32,
        stale: u32,
        no_reviewer: u32,
        avg_age_hours: f64,
        reviewers: BTreeMap<String, u32>,
    }

    let mut all_stats: Vec<GroupStats> = Vec::new();
    let mut fan = crate::error::FanOut::default();

    for &group_id in group_ids {
        let path = format!("/groups/{}/merge_requests", urlencoding::encode(group_id));
        let mrs: Vec<Value> = fan
            .take(
                client
                    .get(&path, &[("state", "opened"), ("per_page", "100")])
                    .await,
            )
            .unwrap_or_default();

        let mut gs = GroupStats {
            name: group_id.to_string(),
            open: mrs.len() as u32,
            drafts: 0,
            stale: 0,
            no_reviewer: 0,
            avg_age_hours: 0.0,
            reviewers: BTreeMap::new(),
        };

        let mut total_age = 0.0f64;
        for mr in &mrs {
            let created = mr["created_at"].as_str().unwrap_or("");
            let age = chrono::DateTime::parse_from_rfc3339(created)
                .ok()
                .map(|dt| (now - dt.with_timezone(&chrono::Utc)).num_hours() as f64)
                .unwrap_or(0.0);
            total_age += age;

            if mr["draft"].as_bool().unwrap_or(false) {
                gs.drafts += 1;
            }
            if age > 168.0 {
                gs.stale += 1;
            }

            let reviewers: Vec<String> = mr["reviewers"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v["username"].as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            if reviewers.is_empty() {
                gs.no_reviewer += 1;
            }
            for r in reviewers {
                *gs.reviewers.entry(r).or_default() += 1;
            }
        }
        if gs.open > 0 {
            gs.avg_age_hours = total_age / gs.open as f64;
        }
        all_stats.push(gs);
    }

    let total_open: u32 = all_stats.iter().map(|s| s.open).sum();
    let total_stale: u32 = all_stats.iter().map(|s| s.stale).sum();
    let total_no_rev: u32 = all_stats.iter().map(|s| s.no_reviewer).sum();

    let warning = fan.finish("group lookups")?.unwrap_or_default();

    let mut lines = vec![
        format!(
            "**Org MR Dashboard** ({} groups, {total_open} open)\n",
            all_stats.len()
        ),
        "| Group | Open | Drafts | Stale (>7d) | No reviewer | Avg age |".to_string(),
        "|-------|------|--------|-------------|-------------|---------|".to_string(),
    ];

    for gs in &all_stats {
        lines.push(format!(
            "| {} | {} | {} | {} | {} | {:.0}h ({:.1}d) |",
            gs.name,
            gs.open,
            gs.drafts,
            gs.stale,
            gs.no_reviewer,
            gs.avg_age_hours,
            gs.avg_age_hours / 24.0
        ));
    }

    lines.push(format!(
        "| **Total** | **{total_open}** | | **{total_stale}** | **{total_no_rev}** | |"
    ));

    // Aggregate reviewer load
    let mut all_reviewers: BTreeMap<String, u32> = BTreeMap::new();
    for gs in &all_stats {
        for (r, c) in &gs.reviewers {
            *all_reviewers.entry(r.clone()).or_default() += c;
        }
    }
    if !all_reviewers.is_empty() {
        lines.push(String::new());
        lines.push("**Reviewer load (across all groups):**".to_string());
        let mut sorted: Vec<_> = all_reviewers.iter().collect();
        sorted.sort_by(|a, b| b.1.cmp(a.1));
        for (r, c) in sorted {
            lines.push(format!("- @{r}: {c} MRs"));
        }
    }

    Ok(format!("{warning}{}", lines.join("\n")))
}

/// Merge a merge request.
pub async fn merge_mr(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
    squash: Option<bool>,
    should_remove_source_branch: Option<bool>,
    merge_commit_message: Option<&str>,
) -> Result<String> {
    let path = format!(
        "/projects/{}/merge_requests/{}/merge",
        urlencoding::encode(project_id),
        mr_iid
    );

    let mut body = serde_json::json!({});
    if let Some(s) = squash {
        body["squash"] = serde_json::Value::Bool(s);
    }
    if let Some(r) = should_remove_source_branch {
        body["should_remove_source_branch"] = serde_json::Value::Bool(r);
    }
    if let Some(msg) = merge_commit_message
        && !msg.is_empty()
    {
        body["merge_commit_message"] = serde_json::Value::String(msg.to_string());
    }

    // GitLab's merge endpoint fails with well-defined status codes; translate the
    // bare HTTP status into something actionable rather than surfacing a raw
    // "GitLab API error (405)" that the caller has to reverse-engineer.
    let mr: Value = match client.put(&path, &body).await {
        Ok(v) => v,
        Err(crate::error::Error::GitLab {
            host,
            status,
            message,
        }) => {
            let hint = match status.as_u16() {
                401 | 403 => Some(
                    "you lack permission to merge here — Maintainer role is required on this project/group",
                ),
                405 => Some(
                    "the MR is not in a mergeable state — its pipeline may still be running, required approvals may be missing, it may have merge conflicts, or it may still be a draft. Run `get_merge_request` to see the detailed merge status",
                ),
                406 => Some(
                    "merge conflict — the source branch needs rebasing onto the target (see `rebase_mr`)",
                ),
                _ => None,
            };
            return Err(match hint {
                Some(h) => crate::error::Error::UserInput(format!(
                    "Cannot merge !{mr_iid}: {h}. (GitLab: {})",
                    message.trim_matches('"')
                )),
                None => crate::error::Error::GitLab {
                    host,
                    status,
                    message,
                },
            });
        }
        Err(e) => return Err(e),
    };

    let title = mr["title"].as_str().unwrap_or("?");
    let state = mr["state"].as_str().unwrap_or("?");
    let merge_sha = mr["merge_commit_sha"].as_str().unwrap_or("–");

    Ok(format!(
        "Merged: **!{mr_iid}** — {title}\n**State:** {state}\n**Merge commit:** {merge_sha}"
    ))
}

/// Rebase a merge request.
pub async fn rebase_mr(client: &GitLabClient, project_id: &str, mr_iid: u64) -> Result<String> {
    let path = format!(
        "/projects/{}/merge_requests/{}/rebase",
        urlencoding::encode(project_id),
        mr_iid
    );

    let mr: Value = client.put(&path, &serde_json::json!({})).await?;

    let rebase_in_progress = mr["rebase_in_progress"].as_bool().unwrap_or(false);
    let status = if rebase_in_progress {
        "Rebase in progress"
    } else {
        "Rebase initiated"
    };

    // Try to get the MR title for a better message
    let detail_path = format!(
        "/projects/{}/merge_requests/{}",
        urlencoding::encode(project_id),
        mr_iid
    );
    let title = if let Ok(detail) = client.get::<Value>(&detail_path, &[]).await {
        detail["title"].as_str().unwrap_or("?").to_string()
    } else {
        format!("!{mr_iid}")
    };

    Ok(format!("{status}: **!{mr_iid}** — {title}"))
}

/// Close a merge request.
pub async fn close_mr(client: &GitLabClient, project_id: &str, mr_iid: u64) -> Result<String> {
    let path = format!(
        "/projects/{}/merge_requests/{}",
        urlencoding::encode(project_id),
        mr_iid
    );

    let mr: Value = client
        .put(&path, &serde_json::json!({"state_event": "close"}))
        .await?;

    let title = mr["title"].as_str().unwrap_or("?");
    let state = mr["state"].as_str().unwrap_or("?");

    Ok(format!("Closed: **!{mr_iid}** — {title} [{state}]"))
}

/// Update a merge request's title, description, labels, or target branch.
/// Only the fields you pass (non-empty) are changed.
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn update_merge_request(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
    title: &str,
    description: &str,
    labels: &str,
    target_branch: &str,
    assignee: &str,
) -> Result<String> {
    let path = format!(
        "/projects/{}/merge_requests/{}",
        urlencoding::encode(project_id),
        mr_iid
    );

    let mut body = serde_json::Map::new();
    if !title.is_empty() {
        body.insert("title".into(), serde_json::json!(title));
    }
    if !description.is_empty() {
        body.insert("description".into(), serde_json::json!(description));
    }
    if !labels.is_empty() {
        body.insert("labels".into(), serde_json::json!(labels));
    }
    if !target_branch.is_empty() {
        body.insert("target_branch".into(), serde_json::json!(target_branch));
    }

    // Assignee resolves *hard* here, on purpose — the opposite of
    // create_merge_request. There the assignee is optional enrichment and a bad
    // username is silently dropped so the MR still gets created. Here, setting
    // the assignee is the entire reason the call was made: a typo'd username must
    // fail loudly, not report "Updated!" while changing nothing (the same
    // "errors are half the story" trap that produced the Sentry false-pages).
    if !assignee.is_empty() {
        let a = assignee.trim();
        if matches!(
            a.to_lowercase().as_str(),
            "none" | "unassign" | "unassigned" | "0"
        ) {
            // GitLab clears the assignee when assignee_id is 0.
            body.insert("assignee_id".into(), serde_json::json!(0));
        } else {
            let (id, _) = super::super::users::resolve_user_id(client, a).await?;
            body.insert("assignee_id".into(), serde_json::json!(id));
        }
    }

    if body.is_empty() {
        return Err(crate::error::Error::UserInput(
            "Nothing to update — set at least one of title, description, labels, target_branch, assignee."
                .into(),
        ));
    }

    let mr: Value = client.put(&path, &Value::Object(body)).await?;

    let new_title = mr["title"].as_str().unwrap_or("?");
    let web_url = mr["web_url"].as_str().unwrap_or("");
    let mut out = format!("Updated **!{mr_iid}** — {new_title}");
    // Echo the resulting assignee so success is visible, not assumed.
    if !assignee.is_empty() {
        match mr["assignee"]["username"].as_str() {
            Some(u) => {
                let _ = write!(out, "\nAssignee: @{u}");
            }
            None => out.push_str("\nAssignee: (none)"),
        }
    }
    if !web_url.is_empty() {
        out.push('\n');
        out.push_str(web_url);
    }
    Ok(out)
}

/// Get MR discussions (threaded comments).
pub async fn get_mr_discussions(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
    summary_only: bool,
) -> Result<String> {
    let path = format!(
        "/projects/{}/merge_requests/{}/discussions",
        urlencoding::encode(project_id),
        mr_iid
    );

    let discussions: Vec<Value> = client.get(&path, &[("per_page", "100")]).await?;

    Ok(render_get_mr_discussions(
        project_id,
        mr_iid,
        summary_only,
        discussions,
    ))
}

/// Reviewer velocity: how quickly each reviewer responds to MRs.
pub async fn get_reviewer_velocity(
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
                ("per_page", "100"),
                ("order_by", "updated_at"),
                ("sort", "desc"),
            ],
        )
        .await?;

    if mrs.is_empty() {
        return Ok("No merged MRs in this period.".to_string());
    }

    use futures::future::join_all;

    // For each MR with reviewers, fetch notes concurrently and find first reviewer activity
    let lookups: Vec<_> = mrs
        .iter()
        .filter_map(|mr| {
            let reviewers: Vec<String> = mr["reviewers"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v["username"].as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            if reviewers.is_empty() {
                return None;
            }
            let created = mr["created_at"].as_str().unwrap_or("").to_string();
            let created_dt = chrono::DateTime::parse_from_rfc3339(&created).ok()?;

            let project_path = mr_project_path(mr)?;
            let mr_iid = mr["iid"].as_u64().unwrap_or(0);
            if mr_iid == 0 {
                return None;
            }

            let client = client.clone();
            Some(async move {
                let notes_path = format!(
                    "/projects/{}/merge_requests/{}/notes",
                    urlencoding::encode(&project_path),
                    mr_iid
                );
                let notes: Vec<Value> = client
                    .get(
                        &notes_path,
                        &[
                            ("per_page", "100"),
                            ("order_by", "created_at"),
                            ("sort", "asc"),
                        ],
                    )
                    .await
                    .or_default_logged();

                // For each reviewer, find their first non-system note timestamp
                let mut first_responses: Vec<(String, f64)> = Vec::new();
                for reviewer in &reviewers {
                    for note in &notes {
                        if note["system"].as_bool().unwrap_or(true) {
                            continue;
                        }
                        let author = note["author"]["username"].as_str().unwrap_or("");
                        if author != reviewer {
                            continue;
                        }
                        let note_created = note["created_at"].as_str().unwrap_or("");
                        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(note_created) {
                            let hours = (dt - created_dt).num_minutes() as f64 / 60.0;
                            if hours >= 0.0 {
                                first_responses.push((reviewer.clone(), hours));
                                break;
                            }
                        }
                    }
                }
                first_responses
            })
        })
        .collect();

    let total_mr_count = mrs.len();
    let results: Vec<Vec<(String, f64)>> = join_all(lookups).await;

    // Aggregate per reviewer
    let mut by_reviewer: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for batch in results {
        for (reviewer, hours) in batch {
            by_reviewer.entry(reviewer).or_default().push(hours);
        }
    }

    if by_reviewer.is_empty() {
        return Ok(format!(
            "No reviewer activity found across {total_mr_count} merged MRs in the last {days} days."
        ));
    }

    fn fmt_hours(h: f64) -> String {
        if h >= 24.0 {
            format!("{:.1}d", h / 24.0)
        } else {
            format!("{:.1}h", h)
        }
    }

    // Build sorted entries: (reviewer, count, avg, median)
    let mut entries: Vec<(String, usize, f64, f64)> = by_reviewer
        .into_iter()
        .map(|(rev, mut times)| {
            let count = times.len();
            let avg = times.iter().sum::<f64>() / count as f64;
            let med = crate::tools::stats::median(&mut times);
            (rev, count, avg, med)
        })
        .collect();
    entries.sort_by(|a, b| a.2.total_cmp(&b.2));

    let scope = if !group_id.is_empty() {
        group_id
    } else if !project_id.is_empty() {
        project_id
    } else {
        "all"
    };

    if summary_only {
        let reviewers_count = entries.len();
        let fastest = entries
            .first()
            .map(|(name, _, avg, _)| format!("Fastest: @{name} ({:.1}h avg)", avg))
            .unwrap_or_else(|| "Fastest: –".to_string());
        let slowest = entries
            .last()
            .map(|(name, _, avg, _)| format!("Slowest: @{name} ({:.1}h avg)", avg))
            .unwrap_or_else(|| "Slowest: –".to_string());
        return Ok(format!(
            "{scope}: {total_mr_count} MRs, {reviewers_count} reviewers. {fastest}. {slowest}"
        ));
    }

    let mut lines = vec![
        format!("## Reviewer Velocity: {scope} (last {days} days, {total_mr_count} MRs)"),
        String::new(),
        "| Reviewer | MRs Reviewed | Avg Response Time | Median |".to_string(),
        "|----------|--------------|-------------------|--------|".to_string(),
    ];

    for (reviewer, count, avg, med) in &entries {
        lines.push(format!(
            "| @{reviewer} | {count} | {} | {} |",
            fmt_hours(*avg),
            fmt_hours(*med)
        ));
    }

    Ok(lines.join("\n"))
}

/// Code review load distribution and bus factor.
pub async fn get_review_load(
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
                ("per_page", "100"),
                ("order_by", "updated_at"),
                ("sort", "desc"),
            ],
        )
        .await?;

    Ok(render_get_review_load(
        project_id,
        group_id,
        days,
        summary_only,
        mrs,
    ))
}

/// Weekly trend of MR sizes (files changed, LOC).
pub async fn get_mr_size_trend(
    client: &GitLabClient,
    project_id: &str,
    group_id: &str,
    days: u32,
    summary_only: bool,
) -> Result<String> {
    use futures::future::join_all;

    let since_dt = chrono::Utc::now() - chrono::Duration::days(days as i64);
    let since = since_dt.format("%Y-%m-%dT00:00:00Z").to_string();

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
                ("per_page", "100"),
                ("order_by", "updated_at"),
                ("sort", "desc"),
            ],
        )
        .await?;

    if mrs.is_empty() {
        return Ok("No merged MRs in this period.".to_string());
    }

    // Fetch /changes for each MR concurrently to get file count and LOC
    let lookups: Vec<_> = mrs
        .iter()
        .filter_map(|mr| {
            let merged_at = mr["merged_at"].as_str().unwrap_or("").to_string();
            let merged_dt = chrono::DateTime::parse_from_rfc3339(&merged_at).ok()?;

            let project_path = mr_project_path(mr)?;
            let mr_iid = mr["iid"].as_u64().unwrap_or(0);
            if mr_iid == 0 {
                return None;
            }

            let client = client.clone();
            Some(async move {
                let path = format!(
                    "/projects/{}/merge_requests/{}/changes",
                    urlencoding::encode(&project_path),
                    mr_iid
                );
                let detail: std::result::Result<Value, _> =
                    client.get(&path, &[("access_raw_diffs", "true")]).await;

                if let Ok(d) = detail
                    && let Some(files) = d["changes"].as_array()
                {
                    let file_count = files.len();
                    let mut loc = 0usize;
                    for f in files {
                        let diff = f["diff"].as_str().unwrap_or("");
                        for line in diff.lines() {
                            if (line.starts_with('+') && !line.starts_with("+++"))
                                || (line.starts_with('-') && !line.starts_with("---"))
                            {
                                loc += 1;
                            }
                        }
                    }
                    return Some((merged_dt.with_timezone(&chrono::Utc), file_count, loc));
                }
                None
            })
        })
        .collect();

    let mr_data: Vec<(chrono::DateTime<chrono::Utc>, usize, usize)> =
        join_all(lookups).await.into_iter().flatten().collect();

    if mr_data.is_empty() {
        return Ok("No MR change data available.".to_string());
    }

    // Bucket into weekly windows starting from since_dt
    struct WeekBucket {
        start: chrono::DateTime<chrono::Utc>,
        end: chrono::DateTime<chrono::Utc>,
        mr_count: usize,
        total_files: usize,
        total_loc: usize,
    }

    // Number of weeks
    let total_days = days as i64;
    let week_count = ((total_days + 6) / 7) as usize;
    let mut buckets: Vec<WeekBucket> = (0..week_count)
        .map(|i| {
            let start = since_dt + chrono::Duration::days((i * 7) as i64);
            let end = start + chrono::Duration::days(7);
            WeekBucket {
                start,
                end,
                mr_count: 0,
                total_files: 0,
                total_loc: 0,
            }
        })
        .collect();

    for (merged_at, files, loc) in &mr_data {
        for b in buckets.iter_mut() {
            if *merged_at >= b.start && *merged_at < b.end {
                b.mr_count += 1;
                b.total_files += files;
                b.total_loc += loc;
                break;
            }
        }
    }

    let scope = if !group_id.is_empty() {
        group_id
    } else if !project_id.is_empty() {
        project_id
    } else {
        "all"
    };

    if summary_only {
        let weeks_with_data: Vec<&WeekBucket> = buckets.iter().filter(|b| b.mr_count > 0).collect();
        let total_mrs: usize = mr_data.len();
        let total_weeks = buckets.len();
        let (trend, start_files, end_files) =
            if let (Some(first), Some(last)) = (weeks_with_data.first(), weeks_with_data.last()) {
                let first_avg = first.total_files as f64 / first.mr_count as f64;
                let last_avg = last.total_files as f64 / last.mr_count as f64;
                let delta = last_avg - first_avg;
                let trend = if delta.abs() / first_avg.max(1.0) < 0.1 {
                    "stable"
                } else if delta > 0.0 {
                    "larger"
                } else {
                    "smaller"
                };
                (trend, first_avg, last_avg)
            } else {
                ("insufficient data", 0.0, 0.0)
            };
        return Ok(format!(
            "{scope}: {total_weeks} weeks, {total_mrs} MRs. Trend: {trend}, avg files {:.0}->{:.0}",
            start_files, end_files
        ));
    }

    let mut lines = vec![
        format!("## MR Size Trend: {scope} (last {days} days, weekly buckets)"),
        String::new(),
        "| Week | MRs | Avg Files | Avg LOC | Trend |".to_string(),
        "|------|-----|-----------|---------|-------|".to_string(),
    ];

    let mut prev_files: Option<f64> = None;
    let mut first_files: Option<f64> = None;
    let mut last_files: Option<f64> = None;

    for b in &buckets {
        if b.mr_count == 0 {
            lines.push(format!(
                "| {} | 0 | – | – | – |",
                format_week_range(b.start, b.end)
            ));
            continue;
        }

        let avg_files = b.total_files as f64 / b.mr_count as f64;
        let avg_loc = b.total_loc as f64 / b.mr_count as f64;

        let trend = match prev_files {
            None => "–".to_string(),
            Some(prev) => {
                let delta = avg_files - prev;
                if delta.abs() / prev.max(1.0) < 0.1 {
                    "→".to_string()
                } else if delta > 0.0 {
                    "↑".to_string()
                } else {
                    "↓".to_string()
                }
            }
        };

        lines.push(format!(
            "| {} | {} | {:.0} | {:.0} | {trend} |",
            format_week_range(b.start, b.end),
            b.mr_count,
            avg_files,
            avg_loc
        ));

        prev_files = Some(avg_files);
        if first_files.is_none() {
            first_files = Some(avg_files);
        }
        last_files = Some(avg_files);
    }

    lines.push(String::new());
    let verdict = match (first_files, last_files) {
        (Some(first), Some(last)) => {
            let delta = last - first;
            if delta.abs() / first.max(1.0) < 0.1 {
                format!(
                    "**Verdict:** MRs trending stable — avg files {:.0}→{:.0}",
                    first, last
                )
            } else if delta > 0.0 {
                format!(
                    "**Verdict:** MRs trending larger — avg files {:.0}→{:.0}",
                    first, last
                )
            } else {
                format!(
                    "**Verdict:** MRs trending smaller — avg files {:.0}→{:.0}",
                    first, last
                )
            }
        }
        _ => "**Verdict:** insufficient data".to_string(),
    };
    lines.push(verdict);

    Ok(lines.join("\n"))
}
