//! commits: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// List commits for a project.
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn list_commits(
    client: &GitLabClient,
    project_id: &str,
    branch: &str,
    all_branches: bool,
    author: &str,
    since: &str,
    until: &str,
    per_page: u32,
    summary_only: bool,
) -> Result<String> {
    let per_page_str = per_page.to_string();
    let path = format!(
        "/projects/{}/repository/commits",
        urlencoding::encode(project_id)
    );

    // Don't send author to API — GitLab does exact match which breaks on
    // Cyrillic names (a transliterated surname won't match its Cyrillic form).
    // Fetch all commits and filter client-side with fuzzy contains.
    let mut params: Vec<(&str, &str)> = vec![("per_page", &per_page_str)];
    if all_branches {
        // Scan all branches — catches feature-branch work mobile teams
        // do before merging. Mutually exclusive with branch (branch wins if both set).
        params.push(("all", "true"));
    } else if !branch.is_empty() {
        params.push(("ref_name", branch));
    }
    if !since.is_empty() {
        params.push(("since", since));
    }
    if !until.is_empty() {
        params.push(("until", until));
    }

    let all_commits: Vec<Value> = client.get(&path, &params).await?;

    Ok(render_list_commits(author, summary_only, all_commits))
}

/// Get commit diff with smart filtering.
///
/// Modes:
/// - summary_only=true: file list + stats, no diff content (~10x smaller)
/// - file="path": only show diff for matching file
/// - compact=true: strip markdown formatting
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn get_commit_diff(
    client: &GitLabClient,
    project_id: &str,
    sha: &str,
    max_lines_per_file: usize,
    skip_generated: bool,
    summary_only: bool,
    file_filter: &str,
    compact: bool,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let commit: Value = client
        .get(
            &format!("/projects/{encoded}/repository/commits/{sha}"),
            &[],
        )
        .await?;

    let _title = commit["title"].as_str().unwrap_or("?");
    let author = commit["author_name"].as_str().unwrap_or("?");
    let date = commit["created_at"].as_str().unwrap_or("?");
    let message = commit["message"].as_str().unwrap_or("");
    let stats_add = commit["stats"]["additions"].as_u64().unwrap_or(0);
    let stats_del = commit["stats"]["deletions"].as_u64().unwrap_or(0);

    let diffs: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/repository/commits/{sha}/diff"),
            &[],
        )
        .await?;

    let (files, skipped) = process_diffs(&diffs, skip_generated, file_filter);

    let mut parts = if compact {
        vec![
            format!("{project_id}|{sha}|{author}|{date}"),
            message.to_string(),
            format!("+{stats_add}|-{stats_del}|{}f", diffs.len()),
            String::new(),
        ]
    } else {
        vec![
            format!("## Commit `{sha}` in {project_id}"),
            format!("**Author:** {author} | **Date:** {date}"),
            format!("**Message:** {message}"),
            format!(
                "**Stats:** +{stats_add} -{stats_del} in {} files",
                diffs.len()
            ),
            String::new(),
        ]
    };

    if summary_only {
        parts.extend(format_summary(&files, &skipped));
    } else {
        parts.extend(format_full_diffs(
            &files,
            &skipped,
            max_lines_per_file,
            compact,
        ));
    }

    let result = parts.join("\n");
    Ok(result)
}

/// Get MR changes (aggregated diff across all commits).
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn get_mr_changes(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
    max_lines_per_file: usize,
    skip_generated: bool,
    summary_only: bool,
    file_filter: &str,
    compact: bool,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let mr: Value = client
        .get(&format!("/projects/{encoded}/merge_requests/{mr_iid}"), &[])
        .await?;

    let title = mr["title"].as_str().unwrap_or("?");
    let author = mr["author"]["username"].as_str().unwrap_or("?");
    let source = mr["source_branch"].as_str().unwrap_or("?");
    let target = mr["target_branch"].as_str().unwrap_or("?");
    let state = mr["state"].as_str().unwrap_or("?");

    let changes_data: Value = client
        .get(
            &format!("/projects/{encoded}/merge_requests/{mr_iid}/changes"),
            &[],
        )
        .await?;

    let changes = changes_data["changes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let (files, skipped) = process_diffs(&changes, skip_generated, file_filter);

    let mut parts = if compact {
        vec![
            format!("{project_id}|!{mr_iid}|{title}|{state}"),
            format!("{author}|{source}→{target}|{}f", changes.len()),
            String::new(),
        ]
    } else {
        vec![
            format!("## {project_id} !{mr_iid}: {title}"),
            format!("**Author:** @{author} | **State:** {state}"),
            format!("**Branch:** {source} → {target}"),
            format!("**Files changed:** {}", changes.len()),
            String::new(),
        ]
    };

    if summary_only {
        parts.extend(format_summary(&files, &skipped));
    } else {
        parts.extend(format_full_diffs(
            &files,
            &skipped,
            max_lines_per_file,
            compact,
        ));
    }

    let result = parts.join("\n");
    Ok(result)
}

/// Fetch a file's decoded raw content at a ref, no formatting. Returns None on
/// any error (missing file, bad ref). Used by tooling that needs to parse the
/// file rather than display it.
pub(crate) async fn get_file_raw(
    client: &GitLabClient,
    project_id: &str,
    file_path: &str,
    ref_name: &str,
) -> Option<String> {
    let encoded_project = urlencoding::encode(project_id);
    let encoded_file = urlencoding::encode(file_path);
    let data: Value = client
        .get(
            &format!("/projects/{encoded_project}/repository/files/{encoded_file}"),
            &[("ref", ref_name)],
        )
        .await
        .ok()?;
    crate::tools::encoding::file_text(&data).ok()
}

#[allow(clippy::too_many_arguments)]
pub async fn get_file_content(
    client: &GitLabClient,
    project_id: &str,
    file_path: &str,
    ref_name: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
    pattern: &str,
) -> Result<String> {
    let encoded_project = urlencoding::encode(project_id);
    let encoded_file = urlencoding::encode(file_path);

    let data: Value = client
        .get(
            &format!("/projects/{encoded_project}/repository/files/{encoded_file}"),
            &[("ref", ref_name)],
        )
        .await?;

    let size = data["size"].as_u64().unwrap_or(0);
    let lang = detect_language(file_path);

    let content = crate::tools::encoding::file_text(&data)?;

    let total_lines = content.lines().count();
    let head = |note: String| {
        vec![
            format!("## {file_path}"),
            format!(
                "**Ref:** {ref_name} | **Size:** {size} bytes | **Lines:** {total_lines} | **Language:** {lang}"
            ),
            note,
        ]
    };

    // A pattern answers "where is X"; a line window answers "show me here". When
    // both are given the search wins, since a window would silently constrain it.
    if !pattern.is_empty() {
        let re = match regex::RegexBuilder::new(pattern)
            .case_insensitive(true)
            .build()
        {
            Ok(re) => re,
            Err(e) => {
                return Err(Error::user_input(format!(
                    "invalid pattern `{pattern}`: {e}"
                )));
            }
        };
        let (found, hits) = crate::tools::pipelines::grep_lines(&content, &re, 400);
        if found == 0 {
            return Ok(format!(
                "## {file_path}\n\n*No line matches `{pattern}` ({total_lines} lines searched).*"
            ));
        }
        let note = if hits.len() < found {
            format!(
                "*`{pattern}`: {found} matching lines of {total_lines}, showing {}*",
                hits.len()
            )
        } else {
            format!("*`{pattern}`: {found} matching lines of {total_lines}*")
        };
        let mut parts = head(note);
        parts.push(String::new());
        parts.push(format!("```{}", lang.to_lowercase()));
        for (n, l) in hits {
            parts.push(format!("{n}: {l}"));
        }
        parts.push("```".to_string());
        return Ok(parts.join("\n"));
    }

    let (selected, total) = match select_lines(&content, start_line, end_line) {
        Ok(v) => v,
        Err(msg) => return Err(Error::user_input(msg)),
    };
    let windowed = selected.len() < total;
    let note = if windowed {
        format!(
            "*Showing lines {}–{} of {total}.*",
            selected[0].0,
            selected[selected.len() - 1].0
        )
    } else {
        String::new()
    };

    let mut parts = head(note);
    parts.push(String::new());
    parts.push(format!("```{}", lang.to_lowercase()));
    if windowed {
        // Numbered, so a windowed read can be quoted by line without re-fetching.
        for (n, l) in &selected {
            parts.push(format!("{n}: {l}"));
        }
    } else {
        parts.push(content.clone());
    }
    parts.push("```".to_string());

    Ok(parts.join("\n"))
}

/// Get user activity (events) for the last N hours.
/// Fetch user events for a time window. Shared by get_user_activity and get_user_daily_report.
pub async fn fetch_user_events(
    client: &GitLabClient,
    user_id: u64,
    since_ts: i64,
) -> Result<Vec<Value>> {
    let all_events: Vec<Value> = client
        .get_all_pages(&format!("/users/{user_id}/events"), &[("sort", "desc")], 10)
        .await?;

    Ok(all_events
        .into_iter()
        .filter(|e| {
            e["created_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp() >= since_ts)
                .unwrap_or(false)
        })
        .collect())
}

/// Resolve project IDs to names via concurrent batch lookup.
pub async fn resolve_project_names(
    client: &GitLabClient,
    project_ids: &std::collections::BTreeSet<u64>,
) -> BTreeMap<u64, String> {
    use futures::future::join_all;

    let futures: Vec<_> = project_ids
        .iter()
        .map(|&pid| {
            let client = client.clone();
            async move {
                let cache_key = format!("project:{pid}");
                let name = client
                    .get_cached::<Value>(
                        &cache_key,
                        &format!("/projects/{pid}"),
                        &[("simple", "true")],
                        60,
                    )
                    .await
                    .ok()
                    .and_then(|proj| proj["path_with_namespace"].as_str().map(|s| s.to_string()))
                    .unwrap_or_else(|| "?".to_string());
                (pid, name)
            }
        })
        .collect();

    join_all(futures).await.into_iter().collect()
}

/// Get developer activity with per-day, per-project breakdown.
pub async fn get_user_activity(
    client: &GitLabClient,
    username: &str,
    hours: u32,
) -> Result<String> {
    let cache_key = format!("user:{username}");
    let users: Vec<Value> = client
        .get_cached(&cache_key, "/users", &[("username", username)], 60)
        .await?;

    let user = users
        .first()
        .ok_or_else(|| Error::NotFound(format!("User @{username} not found")))?;
    let user_id = user["id"]
        .as_u64()
        .ok_or(Error::UserInput("User has no ID".into()))?;
    let display_name = user["name"].as_str().unwrap_or(username);

    let since = chrono::Utc::now() - chrono::Duration::hours(hours as i64);
    let events = fetch_user_events(client, user_id, since.timestamp()).await?;

    if events.is_empty() {
        return Ok(format!(
            "## @{username} ({display_name})\n**Period:** last {hours}h\n\nNo activity."
        ));
    }

    // Collect unique project IDs
    let mut project_ids: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    for e in &events {
        if let Some(pid) = e["project_id"].as_u64() {
            project_ids.insert(pid);
        }
    }

    // Resolve project names
    let project_names = resolve_project_names(client, &project_ids).await;

    // Aggregate: day → project → stats
    // Also aggregate totals
    let mut by_day: BTreeMap<String, BTreeMap<u64, DayProjectStats>> = BTreeMap::new();
    let mut total = DayProjectStats::new();

    for event in &events {
        let date = event["created_at"]
            .as_str()
            .and_then(|s| s.get(..10))
            .unwrap_or("?")
            .to_string();
        let pid = event["project_id"].as_u64().unwrap_or(0);
        let action = event["action_name"].as_str().unwrap_or("");
        let target_type = event["target_type"].as_str().unwrap_or("");

        let stats = by_day
            .entry(date)
            .or_default()
            .entry(pid)
            .or_insert_with(DayProjectStats::new);

        if action == "pushed to" || action == "pushed new" {
            let raw_count = event["push_data"]["commit_count"].as_u64().unwrap_or(1);
            // Detect merge commits: >20 commits in a single push is almost certainly a branch merge
            let is_merge = raw_count > 20;
            let display_count = if is_merge { 1 } else { raw_count };
            stats.pushes += 1;
            stats.commits += display_count;
            if is_merge {
                stats.merges += 1;
            }
            total.pushes += 1;
            total.commits += display_count;
            if is_merge {
                total.merges += 1;
            }
        } else if target_type == "MergeRequest" {
            match action {
                "opened" => {
                    stats.mr_opened += 1;
                    total.mr_opened += 1;
                }
                "accepted" => {
                    stats.mr_merged += 1;
                    total.mr_merged += 1;
                }
                "approved" => {
                    stats.mr_approved += 1;
                    total.mr_approved += 1;
                }
                _ => {
                    stats.other_events += 1;
                    total.other_events += 1;
                }
            }
        } else {
            stats.other_events += 1;
            total.other_events += 1;
        }
    }

    // Format output
    let mut lines = vec![
        format!("## @{username} ({display_name})"),
        format!(
            "**Period:** last {hours}h | **Events:** {} | **Projects:** {}",
            events.len(),
            project_ids.len()
        ),
        format!(
            "**Totals:** {} pushes ({} commits, {} branch merges), {} MRs opened, {} merged, {} approved",
            total.pushes,
            total.commits,
            total.merges,
            total.mr_opened,
            total.mr_merged,
            total.mr_approved
        ),
        String::new(),
    ];

    // Per-day breakdown (newest first)
    for (day, projects) in by_day.iter().rev() {
        let day_total: u64 = projects.values().map(|s| s.total()).sum();
        let day_commits: u64 = projects.values().map(|s| s.commits).sum();
        lines.push(format!(
            "### {day} ({day_total} events, {day_commits} commits)"
        ));

        for (pid, stats) in projects {
            let proj_name = project_names
                .get(pid)
                .map(|s| s.as_str())
                .unwrap_or("unknown");
            // Short name: last 2 path segments
            let short = proj_name
                .rsplit('/')
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("/");

            let mut parts = Vec::new();
            if stats.pushes > 0 {
                let merge_note = if stats.merges > 0 {
                    format!(" + {} branch merge", stats.merges)
                } else {
                    String::new()
                };
                parts.push(format!(
                    "{} pushes ({} commits{})",
                    stats.pushes, stats.commits, merge_note
                ));
            }
            if stats.mr_opened > 0 {
                parts.push(format!("{} MR opened", stats.mr_opened));
            }
            if stats.mr_merged > 0 {
                parts.push(format!("{} MR merged", stats.mr_merged));
            }
            if stats.mr_approved > 0 {
                parts.push(format!("{} MR approved", stats.mr_approved));
            }
            if stats.other_events > 0 {
                parts.push(format!("{} other", stats.other_events));
            }

            lines.push(format!("- **{}**: {}", short, parts.join(", ")));
        }
        lines.push(String::new());
    }

    Ok(lines.join("\n"))
}

/// Get team activity — multiple users in one call.
pub async fn get_team_activity(
    client: &GitLabClient,
    usernames: &[&str],
    hours: u32,
) -> Result<String> {
    let since = chrono::Utc::now() - chrono::Duration::hours(hours as i64);
    let since_ts = since.timestamp();

    struct UserSummary {
        display_name: String,
        events: u64,
        pushes: u64,
        commits: u64,
        merges: u64,
        mr_opened: u64,
        mr_merged: u64,
        mr_approved: u64,
        projects: std::collections::BTreeSet<String>,
    }

    let mut all_project_ids: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();

    // Resolve all users and fetch events concurrently
    let user_futures: Vec<_> = usernames
        .iter()
        .map(|&username| {
            let client = client.clone();
            async move {
                let cache_key = format!("user:{username}");
                let users: Vec<serde_json::Value> = client
                    .get_cached(&cache_key, "/users", &[("username", username)], 60)
                    .await?;

                let Some(user) = users.first() else {
                    return Ok(None);
                };
                let Some(user_id) = user["id"].as_u64() else {
                    return Ok(None);
                };
                let display_name = user["name"].as_str().unwrap_or(username).to_string();

                let events = fetch_user_events(&client, user_id, since_ts).await?;

                Ok(Some((username.to_string(), display_name, events)))
            }
        })
        .collect();

    let results = futures::future::join_all(user_futures).await;

    let mut fan = crate::error::FanOut::default();
    let found: Vec<_> = results
        .into_iter()
        .filter_map(|r: Result<Option<_>>| fan.take(r).flatten())
        .collect();
    let warning = fan.finish("user lookups")?;

    let mut user_summaries: Vec<(String, UserSummary)> = Vec::new();
    for result in found {
        let (username, display_name, events) = result;
        let mut summary = UserSummary {
            display_name,
            events: events.len() as u64,
            pushes: 0,
            commits: 0,
            merges: 0,
            mr_opened: 0,
            mr_merged: 0,
            mr_approved: 0,
            projects: std::collections::BTreeSet::new(),
        };

        for event in &events {
            let action = event["action_name"].as_str().unwrap_or("");
            let target_type = event["target_type"].as_str().unwrap_or("");

            if let Some(pid) = event["project_id"].as_u64() {
                summary.projects.insert(pid.to_string());
                all_project_ids.insert(pid);
            }

            if action == "pushed to" || action == "pushed new" {
                let raw = event["push_data"]["commit_count"].as_u64().unwrap_or(1);
                let is_merge = raw > 20;
                summary.pushes += 1;
                summary.commits += if is_merge { 1 } else { raw };
                if is_merge {
                    summary.merges += 1;
                }
            } else if target_type == "MergeRequest" {
                match action {
                    "opened" => summary.mr_opened += 1,
                    "accepted" => summary.mr_merged += 1,
                    "approved" => summary.mr_approved += 1,
                    _ => {}
                }
            }
        }

        user_summaries.push((username, summary));
    }

    if user_summaries.is_empty() {
        return Ok("No users found.".to_string());
    }

    // Resolve project names
    let project_names = resolve_project_names(client, &all_project_ids).await;

    // Format
    let total_events: u64 = user_summaries.iter().map(|(_, s)| s.events).sum();
    let total_commits: u64 = user_summaries.iter().map(|(_, s)| s.commits).sum();

    let mut lines = vec![
        format!(
            "## Team Activity ({} members, last {hours}h)",
            user_summaries.len()
        ),
        format!(
            "**Total:** {total_events} events, {total_commits} commits, {} projects\n",
            all_project_ids.len()
        ),
        "| Developer | Events | Commits | MRs opened | MRs merged | Approved | Projects |"
            .to_string(),
        "|-----------|--------|---------|------------|------------|----------|----------|"
            .to_string(),
    ];

    // Sort by events descending
    user_summaries.sort_by_key(|x| std::cmp::Reverse(x.1.events));

    for (username, s) in &user_summaries {
        let proj_names: Vec<String> = s
            .projects
            .iter()
            .filter_map(|pid_str| {
                pid_str.parse::<u64>().ok().and_then(|pid| {
                    project_names
                        .get(&pid)
                        .map(|name| name.rsplit('/').next().unwrap_or(name).to_string())
                })
            })
            .collect();

        let proj_str = if proj_names.is_empty() {
            "–".to_string()
        } else {
            proj_names.join(", ")
        };

        lines.push(format!(
            "| @{} ({}) | {} | {} | {} | {} | {} | {} |",
            username,
            s.display_name,
            s.events,
            s.commits,
            s.mr_opened,
            s.mr_merged,
            s.mr_approved,
            proj_str
        ));
    }

    // Flag inactive users
    let inactive: Vec<&str> = user_summaries
        .iter()
        .filter(|(_, s)| s.events == 0)
        .map(|(u, _)| u.as_str())
        .collect();

    if !inactive.is_empty() {
        lines.push(String::new());
        lines.push(format!("**Inactive:** {}", inactive.join(", ")));
    }

    if let Some(w) = warning {
        lines.insert(0, w);
    }
    Ok(lines.join("\n"))
}

/// Get activity for all members of a GitLab group.
pub async fn get_group_activity(
    client: &GitLabClient,
    group_path: &str,
    hours: u32,
    include_commit_messages: bool,
) -> Result<String> {
    // Get group members
    let path = format!("/groups/{}/members", urlencoding::encode(group_path));
    let members: Vec<Value> = client.get(&path, &[("per_page", "100")]).await?;

    if members.is_empty() {
        return Ok(format!("No members found in group {group_path}"));
    }

    let since = chrono::Utc::now() - chrono::Duration::hours(hours as i64);
    let since_ts = since.timestamp();

    let mut lines = vec![format!(
        "**Group activity: {group_path}**\nPeriod: last {hours}h\n"
    )];
    let mut total_commits = 0u64;
    let mut total_mrs = 0u64;
    let mut active_count = 0u32;

    // Fetch all members' events concurrently (same pattern as get_team_activity).
    let member_futures: Vec<_> = members
        .iter()
        .filter_map(|member| {
            let username = member["username"].as_str()?.to_string();
            let name = member["name"].as_str().unwrap_or(&username).to_string();
            let user_id = member["id"].as_u64()?;

            // Skip bots
            if username.contains("bot") || username.starts_with("group_") {
                return None;
            }

            let client = client.clone();
            Some(async move {
                let events = fetch_user_events(&client, user_id, since_ts)
                    .await
                    .or_default_logged();
                (username, name, events)
            })
        })
        .collect();

    let results = futures::future::join_all(member_futures).await;

    for (username, name, events) in results {
        if events.is_empty() {
            lines.push(format!("- @{username} ({name}): no activity"));
            continue;
        }

        active_count += 1;
        let mut commits = 0u64;
        let mut mrs_opened = 0u64;
        let mut mrs_merged = 0u64;
        let mut project_ids: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
        // Head-commit titles from push events (already in the events payload —
        // no extra API calls). One entry per push: "branch: title".
        let mut push_titles: Vec<String> = Vec::new();

        for event in &events {
            let action = event["action_name"].as_str().unwrap_or("");
            let target_type = event["target_type"].as_str().unwrap_or("");
            let project_id = event["project_id"].as_u64().unwrap_or(0);

            if action == "pushed to" || action == "pushed new" {
                let push_commits = event["push_data"]["commit_count"].as_u64().unwrap_or(0);
                commits += push_commits;
                if include_commit_messages
                    && let Some(title) = event["push_data"]["commit_title"].as_str()
                {
                    let branch = event["push_data"]["ref"].as_str().unwrap_or("?");
                    push_titles.push(format!("{branch}: {title}"));
                }
            }
            if target_type == "MergeRequest" {
                if action == "opened" {
                    mrs_opened += 1;
                }
                if action == "accepted" {
                    mrs_merged += 1;
                }
            }
            if project_id > 0 {
                project_ids.insert(project_id);
            }
        }

        // Resolve project names
        let project_names = resolve_project_names(client, &project_ids).await;
        let proj_list: Vec<&str> = project_names.values().map(|s| s.as_str()).collect();

        total_commits += commits;
        total_mrs += mrs_opened;

        lines.push(format!(
            "- @{username} ({name}): {commits} commits, {mrs_opened} MRs opened, {mrs_merged} merged | {}",
            if proj_list.is_empty() { "\u{2013}".to_string() } else { proj_list.join(", ") }
        ));

        // Indented head-commit titles under the member line (cap 10, newest first —
        // events arrive newest-first). Enough for text correlation (issue IDs etc.)
        // without per-project commit fetches.
        if include_commit_messages && !push_titles.is_empty() {
            let total = push_titles.len();
            for t in push_titles.iter().take(10) {
                lines.push(format!("    · {t}"));
            }
            if total > 10 {
                lines.push(format!("    · … {} more pushes", total - 10));
            }
        }
    }

    lines.insert(
        1,
        format!(
            "Active: {active_count}/{} members | {total_commits} commits, {total_mrs} MRs\n",
            members
                .iter()
                .filter(|m| !m["username"].as_str().unwrap_or("").contains("bot"))
                .count()
        ),
    );

    Ok(lines.join("\n"))
}

/// List projects in a GitLab group (with subgroups).
pub async fn list_group_projects(
    client: &GitLabClient,
    group_path: &str,
    max_results: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(group_path);

    // `max_results` is a cap, not a page size — GitLab clamps per_page to 100,
    // so paginate via get_all_pages and truncate. Without this, groups with
    // >100 projects were silently cut off despite "list all projects".
    let cap = (max_results as usize).max(1);
    let max_pages = cap.div_ceil(100).min(20); // hard ceiling: 2000 projects
    let mut projects: Vec<Value> = client
        .get_all_pages(
            &format!("/groups/{encoded}/projects"),
            &[
                ("include_subgroups", "true"),
                ("order_by", "last_activity_at"),
                ("sort", "desc"),
            ],
            max_pages,
        )
        .await?;

    if projects.is_empty() {
        return Ok(format!("No projects found in group '{group_path}'."));
    }

    let capped = projects.len() > cap;
    projects.truncate(cap);
    let suffix = if capped {
        " (capped — pass a higher per_page for more)"
    } else {
        ""
    };
    let mut lines = vec![format!(
        "**Group '{group_path}': {} projects{suffix}**\n",
        projects.len()
    )];
    for p in &projects {
        let name = p["path_with_namespace"].as_str().unwrap_or("?");
        let id = p["id"].as_u64().unwrap_or(0);
        let last_activity = p["last_activity_at"].as_str().unwrap_or("?");
        let date_short = if last_activity.len() > 10 {
            &last_activity[..10]
        } else {
            last_activity
        };
        lines.push(format!("- **{name}** (id: {id}) last: {date_short}"));
    }
    Ok(lines.join("\n"))
}
