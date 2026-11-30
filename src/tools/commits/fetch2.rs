//! commits: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Compare multiple developers' performance in a project over a given period.
pub async fn compare_developers(
    client: &GitLabClient,
    project_id: &str,
    usernames: &[&str],
    days: u32,
    summary_only: bool,
) -> Result<String> {
    use futures::future::join_all;

    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    // Support comma-separated project IDs
    let projects: Vec<&str> = project_id
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    struct DevStats {
        username: String,
        mrs_opened: u64,
        mrs_merged: u64,
        mrs_reviewed: u64,
        reviewed_authors: BTreeMap<String, u64>,
        approvals_given: u64,
        avg_merge_hours: f64,
        mr_comments: u64,
        commits: u64,
        additions: u64,
        deletions: u64,
        files_changed: u64,
        mr_sizes: (u64, u64, u64),
    }

    let futures: Vec<_> = usernames.iter().map(|&username| {
        let client = client.clone();
        let since = since.clone();
        let projects = projects.clone();
        async move {
            let mut fan = crate::error::FanOut::default();
            let mut total_opened: u64 = 0;
            let mut total_merged_count: u64 = 0;
            let mut total_reviewed_count: u64 = 0;
            let mut all_reviewed_authors: BTreeMap<String, u64> = BTreeMap::new();
            let mut all_merge_hours: Vec<f64> = Vec::new();
            let mut total_additions: u64 = 0;
            let mut total_deletions: u64 = 0;
            let mut total_files: u64 = 0;
            let mut mr_small: u64 = 0;
            let mut mr_medium: u64 = 0;
            let mut mr_large: u64 = 0;
            let mut total_approvals: u64 = 0;
            let mut total_comments: u64 = 0;
            let mut total_commits: u64 = 0;

            for proj in &projects {
                let encoded_project = urlencoding::encode(proj);
                let mr_path = format!("/projects/{encoded_project}/merge_requests");

                // 1) Fetch opened MRs by this author
                let opened_mrs = client.get::<Vec<Value>>(&mr_path, &[
                    ("author_username", username),
                    ("state", "opened"),
                    ("created_after", &since),
                    ("per_page", "100"),
                ]).await;
                let opened_mrs: Vec<Value> = fan.take(opened_mrs).unwrap_or_default();
                total_opened += opened_mrs.len() as u64;

                // 2) Fetch merged MRs by this author
                let merged_mrs = client.get::<Vec<Value>>(&mr_path, &[
                    ("author_username", username),
                    ("state", "merged"),
                    ("created_after", &since),
                    ("per_page", "100"),
                ]).await;
                let merged_mrs: Vec<Value> = fan.take(merged_mrs).unwrap_or_default();
                total_merged_count += merged_mrs.len() as u64;

                // 3) Fetch MRs where this user is reviewer (merged)
                let reviewed_mrs = client.get::<Vec<Value>>(&mr_path, &[
                    ("reviewer_username", username),
                    ("state", "merged"),
                    ("created_after", &since),
                    ("per_page", "100"),
                ]).await;
                let reviewed_mrs: Vec<Value> = fan.take(reviewed_mrs).unwrap_or_default();
                total_reviewed_count += reviewed_mrs.len() as u64;

                // 4) Calculate avg merge time + LOC/files from merged MRs
                for mr in &merged_mrs {
                    let created = mr["created_at"].as_str().unwrap_or("");
                    let merged = mr["merged_at"].as_str().unwrap_or("");
                    let created_dt = chrono::DateTime::parse_from_rfc3339(created).ok();
                    let merged_dt = chrono::DateTime::parse_from_rfc3339(merged).ok();
                    if let (Some(c), Some(m)) = (created_dt, merged_dt) {
                        all_merge_hours.push((m - c).num_minutes() as f64 / 60.0);
                    }

                    let mr_iid = mr["iid"].as_u64().unwrap_or(0);
                    if mr_iid > 0 {
                        let changes: std::result::Result<Value, _> = client
                            .get(
                                &format!("/projects/{encoded_project}/merge_requests/{mr_iid}/changes"),
                                &[("access_raw_diffs", "true")],
                            )
                            .await;
                        if let Ok(detail) = changes
                            && let Some(files) = detail["changes"].as_array() {
                                let file_count = files.len() as u64;
                                total_files += file_count;
                                match file_count {
                                    0..=9 => mr_small += 1,
                                    10..=50 => mr_medium += 1,
                                    _ => mr_large += 1,
                                }
                                for f in files {
                                    let diff = f["diff"].as_str().unwrap_or("");
                                    for line in diff.lines() {
                                        if line.starts_with('+') && !line.starts_with("+++") {
                                            total_additions += 1;
                                        } else if line.starts_with('-') && !line.starts_with("---") {
                                            total_deletions += 1;
                                        }
                                    }
                                }
                            }
                    }
                }

                // 5) Build review matrix
                for mr in &reviewed_mrs {
                    let author = mr["author"]["username"].as_str().unwrap_or("?").to_string();
                    *all_reviewed_authors.entry(author).or_insert(0) += 1;
                }

                // 6) Count approvals/comments/commits via events API
                // Only fetch events once (for the first project), then filter across all projects
                if proj == projects.first().unwrap() {
                    let cache_key = format!("user:{username}");
                    let users: Vec<Value> = client
                        .get_cached(&cache_key, "/users", &[("username", username)], 60)
                        .await
                        .or_default_logged();

                    let user_id = users.first().and_then(|u| u["id"].as_u64()).unwrap_or(0);
                    let since_ts = (chrono::Utc::now() - chrono::Duration::days(days as i64)).timestamp();
                    let events = if user_id > 0 {
                        fetch_user_events(&client, user_id, since_ts).await.or_default_logged()
                    } else {
                        Vec::new()
                    };

                    // Resolve all project numeric IDs for filtering
                    let mut project_numeric_ids: Vec<u64> = Vec::new();
                    for p in &projects {
                        let enc = urlencoding::encode(p);
                        let info: Option<Value> = client
                            .get_cached(
                                &format!("project_info:{enc}"),
                                &format!("/projects/{enc}"),
                                &[("simple", "true")],
                                60,
                            )
                            .await
                            .ok();
                        if let Some(id) = info.as_ref().and_then(|v| v["id"].as_u64()) {
                            project_numeric_ids.push(id);
                        }
                    }

                    for event in &events {
                        let event_pid = event["project_id"].as_u64();
                        if !project_numeric_ids.is_empty()
                            && let Some(epid) = event_pid
                                && !project_numeric_ids.contains(&epid) {
                                    continue;
                                }

                        let action = event["action_name"].as_str().unwrap_or("");
                        let target_type = event["target_type"].as_str().unwrap_or("");

                        match (action, target_type) {
                            ("approved", "MergeRequest") => total_approvals += 1,
                            ("commented on", "MergeRequest") => total_comments += 1,
                            ("pushed to", _) | ("pushed new", _) => {
                                let raw = event["push_data"]["commit_count"].as_u64().unwrap_or(1);
                                let count = if raw > 20 { 1 } else { raw };
                                total_commits += count;
                            }
                            _ => {}
                        }
                    }
                }
            }

            let avg_merge = if all_merge_hours.is_empty() {
                0.0
            } else {
                all_merge_hours.iter().sum::<f64>() / all_merge_hours.len() as f64
            };

            (fan, DevStats {
                username: username.to_string(),
                mrs_opened: total_opened,
                mrs_merged: total_merged_count,
                mrs_reviewed: total_reviewed_count,
                reviewed_authors: all_reviewed_authors,
                approvals_given: total_approvals,
                avg_merge_hours: avg_merge,
                mr_comments: total_comments,
                commits: total_commits,
                additions: total_additions,
                deletions: total_deletions,
                files_changed: total_files,
                mr_sizes: (mr_small, mr_medium, mr_large),
            })
        }
    }).collect();

    let mut fan = crate::error::FanOut::default();
    let results: Vec<DevStats> = join_all(futures)
        .await
        .into_iter()
        .map(|(f, stats)| {
            fan.absorb(f);
            stats
        })
        .collect();
    let warning = fan.finish("merge-request lookups")?.unwrap_or_default();

    if summary_only {
        let mut lines: Vec<String> = Vec::new();
        for s in &results {
            let merge_str = if s.mrs_merged == 0 {
                "–".to_string()
            } else {
                format!("{:.1}h avg merge", s.avg_merge_hours)
            };
            lines.push(format!(
                "@{}: {} commits, +{}/-{} LOC, {} MRs merged, {} reviewed, {}",
                s.username,
                s.commits,
                s.additions,
                s.deletions,
                s.mrs_merged,
                s.mrs_reviewed,
                merge_str
            ));
        }
        return Ok(format!("{warning}{}", lines.join("\n")));
    }

    // Resolve project display name(s)
    let project_label = if projects.len() == 1 {
        let encoded_project = urlencoding::encode(projects[0]);
        client
            .get_cached::<Value>(
                &format!("project_info:{encoded_project}"),
                &format!("/projects/{encoded_project}"),
                &[("simple", "true")],
                60,
            )
            .await
            .ok()
            .and_then(|p| p["path_with_namespace"].as_str().map(|s| s.to_string()))
            .unwrap_or_else(|| project_id.to_string())
    } else {
        format!("{} projects", projects.len())
    };

    // Build markdown table
    let mut header = "| Metric".to_string();
    for stats in &results {
        let _ = write!(header, " | @{}", stats.username);
    }
    header.push_str(" |");

    let mut separator = "|--------".to_string();
    for _ in &results {
        separator.push_str("|-------");
    }
    separator.push('|');

    type Metric = (&'static str, Box<dyn Fn(&DevStats) -> String>);
    let metrics: Vec<Metric> = vec![
        ("Commits", Box::new(|s: &DevStats| s.commits.to_string())),
        (
            "Lines added",
            Box::new(|s: &DevStats| format!("+{}", s.additions)),
        ),
        (
            "Lines deleted",
            Box::new(|s: &DevStats| format!("-{}", s.deletions)),
        ),
        (
            "Files changed",
            Box::new(|s: &DevStats| s.files_changed.to_string()),
        ),
        (
            "MRs opened",
            Box::new(|s: &DevStats| s.mrs_opened.to_string()),
        ),
        (
            "MRs merged",
            Box::new(|s: &DevStats| s.mrs_merged.to_string()),
        ),
        (
            "MR sizes (S/M/L)",
            Box::new(|s: &DevStats| format!("{}/{}/{}", s.mr_sizes.0, s.mr_sizes.1, s.mr_sizes.2)),
        ),
        (
            "MRs reviewed",
            Box::new(|s: &DevStats| s.mrs_reviewed.to_string()),
        ),
        (
            "Approvals given",
            Box::new(|s: &DevStats| s.approvals_given.to_string()),
        ),
        (
            "Avg merge time",
            Box::new(|s: &DevStats| {
                if s.mrs_merged == 0 {
                    "–".to_string()
                } else {
                    format!("{:.1}h", s.avg_merge_hours)
                }
            }),
        ),
        (
            "Comments on MRs",
            Box::new(|s: &DevStats| s.mr_comments.to_string()),
        ),
    ];

    let mut lines = vec![
        format!(
            "## Developer Comparison: {} (last {} days)\n",
            project_label, days
        ),
        header,
        separator,
    ];

    for (metric_name, formatter) in &metrics {
        let mut row = format!("| {metric_name}");
        for stats in &results {
            let _ = write!(row, " | {}", formatter(stats));
        }
        row.push_str(" |");
        lines.push(row);
    }

    // Review matrix
    let all_usernames: Vec<&str> = results.iter().map(|s| s.username.as_str()).collect();
    let has_reviews = results.iter().any(|s| !s.reviewed_authors.is_empty());
    if has_reviews {
        lines.push(String::new());
        lines.push("### Review Matrix (who reviewed whom)\n".to_string());
        let mut matrix_header = "| Reviewer \\ Author".to_string();
        for u in &all_usernames {
            let _ = write!(matrix_header, " | @{u}");
        }
        matrix_header.push_str(" |");
        lines.push(matrix_header);

        let mut matrix_sep = "|---".to_string();
        for _ in &all_usernames {
            matrix_sep.push_str("|---");
        }
        matrix_sep.push('|');
        lines.push(matrix_sep);

        for reviewer in &results {
            let mut row = format!("| @{}", reviewer.username);
            for author_name in &all_usernames {
                let count = reviewer.reviewed_authors.get(*author_name).unwrap_or(&0);
                let cell = if *count == 0 {
                    "–".to_string()
                } else {
                    count.to_string()
                };
                let _ = write!(row, " | {cell}");
            }
            row.push_str(" |");
            lines.push(row);
        }
    }

    Ok(format!("{warning}{}", lines.join("\n")))
}

/// Identify code hotspots: files that change most frequently in recent history.
pub async fn get_code_hotspots(
    client: &GitLabClient,
    project_id: &str,
    days: u32,
    branch: &str,
    summary_only: bool,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let mut params: Vec<(&str, &str)> = vec![("since", &since)];
    if !branch.is_empty() {
        params.push(("ref_name", branch));
    }

    // Fetch recent commits
    let commits: Vec<Value> = client
        .get_all_pages(
            &format!("/projects/{encoded}/repository/commits"),
            &params,
            5, // max 5 pages = 500 commits
        )
        .await?;

    if commits.is_empty() {
        return Ok(format!("No commits found in the last {days} days."));
    }

    // For each commit, get the diff stats and count file changes.
    // Fetch diffs concurrently in batches of 10 to parallelize I/O.
    let mut file_changes: BTreeMap<String, (u32, String)> = BTreeMap::new(); // path -> (count, last_author)

    // Pre-extract (sha, author) pairs from commits that have an id.
    let commit_meta: Vec<(String, String)> = commits
        .iter()
        .filter_map(|c| {
            let sha = c["id"].as_str()?.to_string();
            let author = c["author_name"].as_str().unwrap_or("?").to_string();
            Some((sha, author))
        })
        .collect();

    for chunk in commit_meta.chunks(10) {
        let futs: Vec<_> = chunk
            .iter()
            .map(|(sha, author)| {
                let client = client.clone();
                let encoded = encoded.to_string();
                let sha = sha.clone();
                let author = author.clone();
                async move {
                    let diff_path = format!("/projects/{encoded}/repository/commits/{sha}/diff");
                    let diffs: std::result::Result<Vec<Value>, _> =
                        client.get(&diff_path, &[("per_page", "100")]).await;
                    (author, diffs)
                }
            })
            .collect();

        let results = futures::future::join_all(futs).await;

        for (author, diffs) in results {
            if let Ok(diffs) = diffs {
                for d in &diffs {
                    let file_path = d["new_path"]
                        .as_str()
                        .or(d["old_path"].as_str())
                        .unwrap_or("?");

                    // Skip generated/lock files
                    if should_skip_file(file_path) {
                        continue;
                    }

                    let entry = file_changes
                        .entry(file_path.to_string())
                        .or_insert((0, String::new()));
                    entry.0 += 1;
                    entry.1 = author.clone(); // last modifier
                }
            }
        }
    }

    if file_changes.is_empty() {
        return Ok(format!(
            "No file changes found in {days} days ({} commits scanned).",
            commits.len()
        ));
    }

    // Sort by change count descending
    let mut sorted: Vec<(String, u32, String)> = file_changes
        .into_iter()
        .map(|(path, (count, author))| (path, count, author))
        .collect();
    sorted.sort_by_key(|x| std::cmp::Reverse(x.1));

    // Take top 20
    let top = sorted.into_iter().take(20).collect::<Vec<_>>();

    if summary_only {
        let hot_count = top.iter().filter(|(_, count, _)| *count > 5).count();
        let top_str = top
            .first()
            .map(|(path, count, _)| format!("top hotspot {path} ({count} changes)"))
            .unwrap_or_else(|| "no hotspots".to_string());
        return Ok(format!(
            "{project_id}: {top_str}. {hot_count} files changed >5 times."
        ));
    }

    let mut lines = vec![
        format!(
            "**Code Hotspots** — {project_id} (last {days} days, {} commits)\n",
            commits.len()
        ),
        "| # | File | Changes | Last Modified By |".to_string(),
        "|---|------|---------|------------------|".to_string(),
    ];

    for (i, (path, count, author)) in top.iter().enumerate() {
        lines.push(format!("| {} | `{path}` | {count} | @{author} |", i + 1));
    }

    Ok(lines.join("\n"))
}

/// Who last changed each line of a file, and in which commit — over the API, so
/// answering "why is this line like this" needs no local clone.
pub async fn get_blame(
    client: &GitLabClient,
    project_id: &str,
    file_path: &str,
    ref_name: &str,
    start_line: Option<u32>,
    end_line: Option<u32>,
) -> Result<String> {
    let range = blame_range(start_line, end_line)?;
    let ref_param = if ref_name.is_empty() {
        "HEAD"
    } else {
        ref_name
    };
    let (start_s, end_s);
    let mut params: Vec<(&str, &str)> = vec![("ref", ref_param)];
    if let Some((start, end)) = range {
        start_s = start.to_string();
        end_s = end.to_string();
        params.push(("range[start]", &start_s));
        params.push(("range[end]", &end_s));
    }
    let chunks: Vec<Value> = client
        .get(
            &format!(
                "/projects/{}/repository/files/{}/blame",
                urlencoding::encode(project_id),
                urlencoding::encode(file_path)
            ),
            &params,
        )
        .await?;
    let first_line = range.map_or(1, |(start, _)| start as usize);
    Ok(render_blame(file_path, ref_param, first_line, &chunks))
}

/// The common ancestor of two or more refs — where they diverged.
pub async fn get_merge_base(
    client: &GitLabClient,
    project_id: &str,
    refs: &[String],
) -> Result<String> {
    if refs.len() < 2 {
        return Err(Error::user_input(
            "a merge base needs at least two refs (comma-separated).",
        ));
    }
    let params: Vec<(&str, &str)> = refs.iter().map(|r| ("refs[]", r.as_str())).collect();
    let commit: Value = client
        .get(
            &format!(
                "/projects/{}/repository/merge_base",
                urlencoding::encode(project_id)
            ),
            &params,
        )
        .await?;
    Ok(render_merge_base(refs, &commit))
}

pub async fn get_commit_refs(client: &GitLabClient, project_id: &str, sha: &str) -> Result<String> {
    let path = format!(
        "/projects/{}/repository/commits/{}/refs",
        urlencoding::encode(project_id),
        urlencoding::encode(sha)
    );

    let refs: Vec<Value> = client
        .get(&path, &[("type", "all"), ("per_page", "100")])
        .await?;

    if refs.is_empty() {
        return Ok(format!("No refs contain commit `{sha}` in {project_id}."));
    }

    let mut branches: Vec<&str> = Vec::new();
    let mut tags: Vec<&str> = Vec::new();

    for r in &refs {
        let kind = r["type"].as_str().unwrap_or("");
        let name = r["name"].as_str().unwrap_or("");
        if name.is_empty() {
            continue;
        }
        match kind {
            "branch" => branches.push(name),
            "tag" => tags.push(name),
            _ => {}
        }
    }

    branches.sort();
    tags.sort();

    let mut lines = vec![
        format!("**Refs containing `{sha}`** in {project_id}"),
        format!("Branches: {} | Tags: {}", branches.len(), tags.len()),
        String::new(),
    ];

    if !branches.is_empty() {
        lines.push("### Branches".to_string());
        for b in &branches {
            lines.push(format!("- `{b}`"));
        }
        lines.push(String::new());
    }

    if !tags.is_empty() {
        lines.push("### Tags".to_string());
        for t in &tags {
            lines.push(format!("- `{t}`"));
        }
    }

    Ok(lines.join("\n"))
}

/// Revert a commit on a target branch (creates a new revert commit).
pub async fn revert_commit(
    client: &GitLabClient,
    project_id: &str,
    sha: &str,
    branch: &str,
) -> Result<String> {
    let path = format!(
        "/projects/{}/repository/commits/{}/revert",
        urlencoding::encode(project_id),
        urlencoding::encode(sha)
    );

    let body = serde_json::json!({ "branch": branch });
    let result: Value = client.post(&path, &body).await?;

    let new_sha = result["short_id"]
        .as_str()
        .or(result["id"].as_str())
        .unwrap_or("?");
    let title = result["title"].as_str().unwrap_or("");
    let message = result["message"].as_str().unwrap_or(title);
    let author = result["author_name"].as_str().unwrap_or("?");
    let web_url = result["web_url"].as_str().unwrap_or("");

    let mut lines = vec![
        format!("Reverted `{sha}` on `{branch}` in **{project_id}**"),
        String::new(),
        format!("**New commit:** `{new_sha}`"),
        format!("**Author:** @{author}"),
    ];
    if !title.is_empty() {
        lines.push(format!("**Title:** {title}"));
    }
    if !message.is_empty() && message != title {
        lines.push(format!("**Message:** {message}"));
    }
    if !web_url.is_empty() {
        lines.push(format!("**URL:** {web_url}"));
    }

    Ok(lines.join("\n"))
}

/// Analyze team timezone distribution based on event activity.
pub async fn get_team_timezone(
    client: &GitLabClient,
    usernames: &[&str],
    days: u32,
    summary_only: bool,
) -> Result<String> {
    use futures::future::join_all;

    if usernames.is_empty() {
        return Ok("No usernames provided.".to_string());
    }

    let since = chrono::Utc::now() - chrono::Duration::days(days as i64);
    let since_ts = since.timestamp();

    // Resolve user IDs
    let user_lookups: Vec<_> = usernames
        .iter()
        .map(|&u| {
            let client = client.clone();
            let username = u.to_string();
            async move {
                let cache_key = format!("user:{username}");
                let users: Result<Vec<Value>> = client
                    .get_cached(&cache_key, "/users", &[("username", &username)], 60)
                    .await;
                users.map(|list| list.into_iter().next().map(|u| (username, u)))
            }
        })
        .collect();

    let mut fan = crate::error::FanOut::default();
    let resolved: Vec<(String, Value)> = join_all(user_lookups)
        .await
        .into_iter()
        .filter_map(|r| fan.take(r).flatten())
        .collect();

    if resolved.is_empty() {
        fan.finish("user lookups")?;
        return Ok("No users found.".to_string());
    }

    struct UserTz {
        username: String,
        display_name: String,
        hour_buckets: [u32; 24],
        weekday_total: u32,
        weekend_total: u32,
        total_events: u32,
    }

    let mut results: Vec<UserTz> = Vec::new();

    for (username, user) in &resolved {
        let user_id = match user["id"].as_u64() {
            Some(id) => id,
            None => continue,
        };
        let display_name = user["name"].as_str().unwrap_or(username).to_string();

        let Some(events) = fan.take(fetch_user_events(client, user_id, since_ts).await) else {
            continue;
        };

        let mut hour_buckets = [0u32; 24];
        let mut weekday_total = 0u32;
        let mut weekend_total = 0u32;

        for ev in &events {
            let created = match ev["created_at"].as_str() {
                Some(s) => s,
                None => continue,
            };
            let dt = match chrono::DateTime::parse_from_rfc3339(created) {
                Ok(d) => d.with_timezone(&chrono::Utc),
                Err(_) => continue,
            };

            use chrono::{Datelike, Timelike};
            let hour = dt.hour() as usize;
            hour_buckets[hour] += 1;

            let weekday = dt.weekday().num_days_from_monday();
            if weekday >= 5 {
                weekend_total += 1;
            } else {
                weekday_total += 1;
            }
        }

        let total_events: u32 = hour_buckets.iter().sum();
        results.push(UserTz {
            username: username.clone(),
            display_name,
            hour_buckets,
            weekday_total,
            weekend_total,
            total_events,
        });
    }

    let warning = fan.finish("user lookups")?.unwrap_or_default();

    if results.iter().all(|r| r.total_events == 0) {
        return Ok(format!(
            "{warning}No activity for any of the {} users in the last {days} days.",
            usernames.len()
        ));
    }

    // Find peak window per user: 10-hour rolling window with max activity
    fn find_peak_window(buckets: &[u32; 24]) -> (usize, usize) {
        let window_size = 10usize;
        let mut best_start = 0usize;
        let mut best_sum = 0u32;
        // Wrap-around so peaks crossing midnight are detected
        for start in 0..24 {
            let sum: u32 = (0..window_size).map(|i| buckets[(start + i) % 24]).sum();
            if sum > best_sum {
                best_sum = sum;
                best_start = start;
            }
        }
        let end = (best_start + window_size) % 24;
        (best_start, end)
    }

    fn likely_tz(peak_start: usize) -> String {
        // Assume people work roughly 9am local. peak_start in UTC ≈ 9 local.
        // local = UTC + offset → offset = peak_start - 9 (where peak_start is "9 local")
        // We treat the window start (e.g., 6 UTC) as ~9am local so offset = 9 - peak_start.
        let offset_i = 9i32 - peak_start as i32;
        // Normalize to [-11, 12]
        let offset = ((offset_i + 11).rem_euclid(24)) - 11;
        let label = match offset {
            -8 => " (Pacific)",
            -5 => " (Eastern)",
            0 => " (UTC)",
            1 => " (Central Europe)",
            2 => " (Eastern Europe)",
            3 => " (Moscow)",
            4 => " (Caucasus)",
            5 => " (Pakistan)",
            6 => " (Bangladesh)",
            7 => " (SE Asia)",
            8 => " (China)",
            9 => " (Japan)",
            _ => "",
        };
        let sign = if offset >= 0 { "+" } else { "" };
        format!("UTC{sign}{offset}{label}")
    }

    // Sort by total events desc
    results.sort_by_key(|x| std::cmp::Reverse(x.total_events));

    if summary_only {
        let active_devs = results.iter().filter(|r| r.total_events > 0).count();
        // Compute most common TZ across active devs
        let mut tz_counts: BTreeMap<String, u32> = BTreeMap::new();
        let mut weekend_pcts: Vec<f64> = Vec::new();
        for r in &results {
            if r.total_events == 0 {
                continue;
            }
            let (start, _) = find_peak_window(&r.hour_buckets);
            let tz = likely_tz(start);
            *tz_counts.entry(tz).or_default() += 1;
            let weekend_pct = (r.weekend_total as f64 / r.total_events as f64) * 100.0;
            weekend_pcts.push(weekend_pct);
        }
        let common_tz = tz_counts
            .iter()
            .max_by_key(|(_, c)| *c)
            .map(|(tz, count)| format!("{tz} ({count} devs)"))
            .unwrap_or_else(|| "–".to_string());
        let avg_weekend = if weekend_pcts.is_empty() {
            0.0
        } else {
            weekend_pcts.iter().sum::<f64>() / weekend_pcts.len() as f64
        };
        return Ok(format!(
            "{warning}{active_devs} developers analyzed. Common TZ: {common_tz}. Weekend work: avg {:.0}%",
            avg_weekend
        ));
    }

    let mut lines = vec![
        format!("## Team Timezone Analysis (last {days} days, UTC)"),
        String::new(),
        "| Developer | Peak Hours (UTC) | Likely TZ | Weekend Work |".to_string(),
        "|-----------|------------------|-----------|--------------|".to_string(),
    ];

    for r in &results {
        if r.total_events == 0 {
            lines.push(format!("| @{} | – | – | – |", r.username));
            continue;
        }
        let (start, end) = find_peak_window(&r.hour_buckets);
        let tz = likely_tz(start);
        let weekend_pct = if r.total_events > 0 {
            (r.weekend_total as f64 / r.total_events as f64) * 100.0
        } else {
            0.0
        };
        lines.push(format!(
            "| @{} | {:02}:00-{:02}:00 | {tz} | {:.0}% |",
            r.username, start, end, weekend_pct
        ));
    }

    let active = results.iter().filter(|r| r.total_events > 0).count();
    lines.push(String::new());
    lines.push(format!(
        "**Analyzed:** {active}/{} developers with activity. Total events: {}.",
        results.len(),
        results.iter().map(|r| r.total_events).sum::<u32>()
    ));

    // Suppress unused-field warning
    let _ = (
        results.first().map(|r| r.display_name.as_str()),
        results.first().map(|r| r.weekday_total),
    );

    Ok(format!("{warning}{}", lines.join("\n")))
}
