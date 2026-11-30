//! GitLab merge request tools.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Extract the project path (e.g. `group/subgroup/project`) from an MR JSON object.
///
/// Prefers `web_url` (always present, format is stable) over `references.full`
/// which uses a `group/project!iid` notation that silently corrupts on malformed
/// input. Returns `None` if the URL cannot be parsed or does not look like an MR URL.
fn mr_project_path(mr: &Value) -> Option<String> {
    let url = mr["web_url"].as_str()?;
    let parsed = url::Url::parse(url).ok()?;
    let path = parsed.path();
    // Path format: /group/subgroup/project/-/merge_requests/42
    let idx = path.find("/-/merge_requests/")?;
    let project_path = path[..idx].strip_prefix('/').unwrap_or(&path[..idx]);
    if project_path.is_empty() {
        return None;
    }
    Some(project_path.to_string())
}

/// The MR's full reference, e.g. `group/project!42`.
///
/// GitLab's `references.full` **already includes the `!iid`**, so appending the iid
/// again yields `group/project!42!42`. Falls back to a bare `!iid` when the
/// reference is absent.
fn mr_reference(mr: &Value, iid: u64) -> String {
    mr["references"]["full"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("!{iid}"))
}

/// The MR's assignee(s) as a display string: `@user` (comma-joined if there are
/// several), or `(unassigned)` when there is none. Reads the modern `assignees`
/// array and falls back to the deprecated single `assignee` field.
///
/// `(unassigned)` is returned explicitly rather than an empty string on purpose:
/// once the tool can *set* an assignee, the absence of one has to be *visible*,
/// or "is this already assigned?" stays unanswerable from the output.
fn assignee_display(mr: &Value) -> String {
    let assignees: Vec<String> = mr["assignees"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v["username"].as_str())
                .map(|u| format!("@{u}"))
                .collect()
        })
        .unwrap_or_default();
    if !assignees.is_empty() {
        return assignees.join(", ");
    }
    if let Some(u) = mr["assignee"]["username"].as_str() {
        return format!("@{u}");
    }
    "(unassigned)".to_string()
}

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

/// Rendering half of [`list_merge_requests`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_merge_requests(
    summary_only: bool,
    include_descriptions: bool,
    mrs: Vec<Value>,
) -> String {
    if mrs.is_empty() {
        return "No merge requests found.".to_string();
    }

    if summary_only {
        // Compact: one line per MR, pipe-delimited
        let mut lines = vec![format!("{} merge requests", mrs.len())];
        for mr in &mrs {
            let iid = mr["iid"].as_u64().unwrap_or(0);
            let title = mr["title"].as_str().unwrap_or("?");
            let state = mr["state"].as_str().unwrap_or("?");
            let author = mr["author"]["username"].as_str().unwrap_or("?");
            let reference = mr_reference(mr, iid);
            let draft = if mr["draft"].as_bool().unwrap_or(false) {
                "D"
            } else {
                ""
            };
            let assignee = assignee_display(mr);
            lines.push(format!(
                "{reference}|{state}{draft}|{author}|{assignee}|{title}"
            ));
            if include_descriptions {
                let desc = mr["description"].as_str().unwrap_or("").trim();
                if !desc.is_empty() {
                    // Indent description lines for readability, strip trailing whitespace
                    for line in desc.lines() {
                        lines.push(format!("  {}", line.trim_end()));
                    }
                }
            }
        }
        return lines.join("\n");
    }

    let mut lines = vec![format!("**Found: {} merge requests**\n", mrs.len())];

    for mr in &mrs {
        let iid = mr["iid"].as_u64().unwrap_or(0);
        let title = mr["title"].as_str().unwrap_or("?");
        let state = mr["state"].as_str().unwrap_or("?");
        let author = mr["author"]["username"].as_str().unwrap_or("?");
        let source = mr["source_branch"].as_str().unwrap_or("?");
        let target = mr["target_branch"].as_str().unwrap_or("?");
        let fallback = format!("!{iid}");
        let project = mr["references"]["full"].as_str().unwrap_or(&fallback);

        let draft = if mr["draft"].as_bool().unwrap_or(false) {
            " [DRAFT]"
        } else {
            ""
        };

        let created = mr["created_at"].as_str().unwrap_or("?");
        let created_short = created.get(..10).unwrap_or(created);

        let pipeline_status = mr["head_pipeline"]["status"]
            .as_str()
            .or(mr["pipeline"]["status"].as_str())
            .unwrap_or("none");
        let ci = if pipeline_status != "none" {
            format!(" [CI: {pipeline_status}]")
        } else {
            String::new()
        };

        let reviewers: Vec<&str> = mr["reviewers"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v["username"].as_str()).collect())
            .unwrap_or_default();
        let rev_str = if reviewers.is_empty() {
            String::new()
        } else {
            format!(
                " reviewers: {}",
                reviewers
                    .iter()
                    .map(|r| format!("@{r}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let asg_str = format!(" assignee: {}", assignee_display(mr));

        lines.push(format!(
            "- **{project}** [{state}]{draft}{ci} {title} ({source} → {target}) by @{author} ({created_short}){asg_str}{rev_str}"
        ));
    }

    lines.join("\n")
}

/// Smart MR title from branch name: "feature/PROJ-123-add-oauth" → "PROJ-123: Add OAuth"
fn title_from_branch(branch: &str) -> String {
    // Strip known prefixes
    let stripped = branch
        .trim_start_matches("feature/")
        .trim_start_matches("feat/")
        .trim_start_matches("hotfix/")
        .trim_start_matches("bugfix/")
        .trim_start_matches("fix/")
        .trim_start_matches("chore/")
        .trim_start_matches("docs/")
        .trim_start_matches("test/")
        .trim_start_matches("ci/")
        .trim_start_matches("refactor/");

    // Check for ticket prefix like PROJ-123
    static RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^([A-Z]+-\d+)-?(.*)$").unwrap());
    let re = &*RE;
    if let Some(caps) = re.captures(stripped) {
        let ticket = &caps[1];
        let rest = caps[2].replace(['-', '_'], " ");
        let rest = rest.trim();
        if rest.is_empty() {
            return ticket.to_string();
        }
        // Capitalize first letter
        let mut chars = rest.chars();
        let first = chars.next().unwrap().to_uppercase().to_string();
        return format!("{ticket}: {first}{}", chars.as_str());
    }

    // No ticket — just humanize
    let humanized = stripped.replace(['-', '_'], " ");
    let humanized = humanized.trim();
    if humanized.is_empty() {
        return branch.to_string();
    }
    let mut chars = humanized.chars();
    let first = chars.next().unwrap().to_uppercase().to_string();
    format!("{first}{}", chars.as_str())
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
        if let Ok(Some(id)) = super::users::lookup_user_id(client, assignee).await {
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
            if let Ok(Some(id)) = super::users::lookup_user_id(client, username).await {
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

/// "N files (+a, -d)" from compare/changes diff entries.
pub(crate) fn render_diff_stats(diffs: &[Value]) -> String {
    let count = |prefix: char, header: &str| {
        diffs
            .iter()
            .filter_map(|f| f["diff"].as_str())
            .flat_map(str::lines)
            .filter(|l| l.starts_with(prefix) && !l.starts_with(header))
            .count()
    };
    let files = diffs.len();
    if files == 0 {
        return "no changes against the target branch".to_string();
    }
    format!(
        "{files} file{} (+{}, -{})",
        if files == 1 { "" } else { "s" },
        count('+', "+++"),
        count('-', "---")
    )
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

/// Rendering half of [`get_mr_turnaround`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_mr_turnaround(
    project_id: &str,
    group_id: &str,
    days: u32,
    mrs: Vec<Value>,
) -> String {
    if mrs.is_empty() {
        return "No merged MRs found in this period.".to_string();
    }

    struct MrStats {
        iid: u64,
        title: String,
        author: String,
        merged_by: String,
        hours_to_merge: f64,
        project: String,
    }

    let mut stats: Vec<MrStats> = Vec::new();

    for mr in &mrs {
        let created = mr["created_at"].as_str().unwrap_or("");
        let merged = mr["merged_at"].as_str().unwrap_or("");

        let created_dt = chrono::DateTime::parse_from_rfc3339(created).ok();
        let merged_dt = chrono::DateTime::parse_from_rfc3339(merged).ok();

        if let (Some(c), Some(m)) = (created_dt, merged_dt) {
            let Some(project) = mr_project_path(mr) else {
                continue;
            };
            let hours = (m - c).num_minutes() as f64 / 60.0;
            let iid = mr["iid"].as_u64().unwrap_or(0);
            let title = mr["title"].as_str().unwrap_or("?").to_string();
            let author = mr["author"]["username"].as_str().unwrap_or("?").to_string();
            let merged_by = mr["merged_by"]["username"]
                .as_str()
                .unwrap_or("?")
                .to_string();

            stats.push(MrStats {
                iid,
                title,
                author,
                merged_by,
                hours_to_merge: hours,
                project,
            });
        }
    }

    if stats.is_empty() {
        return "No MRs with valid timestamps found.".to_string();
    }

    let total: f64 = stats.iter().map(|s| s.hours_to_merge).sum();
    let avg = total / stats.len() as f64;
    let median = crate::tools::stats::median(
        &mut stats.iter().map(|s| s.hours_to_merge).collect::<Vec<_>>(),
    );
    let max = stats
        .iter()
        .map(|s| s.hours_to_merge)
        .fold(0.0f64, f64::max);
    let min = stats
        .iter()
        .map(|s| s.hours_to_merge)
        .fold(f64::MAX, f64::min);

    let mut by_author: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for s in &stats {
        by_author
            .entry(s.author.clone())
            .or_default()
            .push(s.hours_to_merge);
    }

    let scope = if !group_id.is_empty() {
        group_id
    } else {
        project_id
    };
    let mut lines = vec![
        format!(
            "**MR Turnaround: {scope}** (last {days} days, {} MRs)\n",
            stats.len()
        ),
        "| Metric | Value |".to_string(),
        "|--------|-------|".to_string(),
        format!("| Average | {:.1}h |", avg),
        format!("| Median | {:.1}h |", median),
        format!("| Fastest | {:.1}h |", min),
        format!("| Slowest | {:.1}h |", max),
        String::new(),
        "**By author:**".to_string(),
    ];

    for (author, times) in &by_author {
        let author_avg: f64 = times.iter().sum::<f64>() / times.len() as f64;
        lines.push(format!(
            "- @{author}: {} MRs, avg {:.1}h",
            times.len(),
            author_avg
        ));
    }

    let mut by_merger: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for s in &stats {
        by_merger
            .entry(s.merged_by.clone())
            .or_default()
            .push(s.hours_to_merge);
    }
    lines.push(String::new());
    lines.push("**By merger (who merged):**".to_string());
    for (merger, times) in &by_merger {
        let merger_avg: f64 = times.iter().sum::<f64>() / times.len() as f64;
        lines.push(format!(
            "- @{merger}: {} MRs merged, avg {:.1}h",
            times.len(),
            merger_avg
        ));
    }

    stats.sort_by(|a, b| b.hours_to_merge.total_cmp(&a.hours_to_merge));
    lines.push(String::new());
    lines.push("**Slowest MRs:**".to_string());
    for s in stats.iter().take(5) {
        let duration = if s.hours_to_merge > 24.0 {
            format!("{:.1}d", s.hours_to_merge / 24.0)
        } else {
            format!("{:.1}h", s.hours_to_merge)
        };
        lines.push(format!(
            "- {}!{} {} (@{}, merged by @{}) — {duration}",
            s.project, s.iid, s.title, s.author, s.merged_by
        ));
    }

    lines.join("\n")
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

/// Rendering half of [`get_mr_dashboard`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_mr_dashboard(
    group_id: &str,
    summary_only: bool,
    mrs: Vec<Value>,
    now: chrono::DateTime<chrono::Utc>,
) -> String {
    if mrs.is_empty() {
        return format!("No open MRs in group {group_id}.");
    }

    struct MrInfo {
        iid: u64,
        project: String,
        title: String,
        #[allow(dead_code)]
        author: String,
        age_hours: f64,
        reviewers: Vec<String>,
        draft: bool,
    }

    let mut infos: Vec<MrInfo> = Vec::new();
    let mut reviewer_counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut project_counts: BTreeMap<String, u32> = BTreeMap::new();

    for mr in &mrs {
        let Some(project) = mr_project_path(mr) else {
            continue;
        };
        let created = mr["created_at"].as_str().unwrap_or("");
        let age_hours = chrono::DateTime::parse_from_rfc3339(created)
            .ok()
            .map(|dt| (now - dt.with_timezone(&chrono::Utc)).num_hours() as f64)
            .unwrap_or(0.0);

        let author = mr["author"]["username"].as_str().unwrap_or("?").to_string();
        let draft = mr["draft"].as_bool().unwrap_or(false);
        let iid = mr["iid"].as_u64().unwrap_or(0);
        let title = mr["title"].as_str().unwrap_or("?").to_string();

        let reviewers: Vec<String> = mr["reviewers"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v["username"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();

        *project_counts.entry(project.clone()).or_default() += 1;
        for r in &reviewers {
            *reviewer_counts.entry(r.clone()).or_default() += 1;
        }

        infos.push(MrInfo {
            iid,
            project,
            title,
            author,
            age_hours,
            reviewers,
            draft,
        });
    }

    let total = infos.len();
    let drafts = infos.iter().filter(|m| m.draft).count();
    let avg_age = infos.iter().map(|m| m.age_hours).sum::<f64>() / total as f64;
    let stale_count = infos.iter().filter(|m| m.age_hours > 168.0).count();
    let no_reviewer = infos.iter().filter(|m| m.reviewers.is_empty()).count();

    if summary_only {
        let top_reviewer = reviewer_counts
            .iter()
            .max_by_key(|(_, c)| *c)
            .map(|(name, count)| format!("top reviewer: @{name} ({count})"))
            .unwrap_or_else(|| "no reviewers".to_string());
        return format!(
            "{group_id}: {total} open MRs, avg age {:.1}d, {stale_count} stale (>7d), {top_reviewer}",
            avg_age / 24.0
        );
    }

    let mut lines = vec![
        format!("**MR Dashboard: {group_id}** ({total} open)\n"),
        "| Metric | Value |".to_string(),
        "|--------|-------|".to_string(),
        format!("| Open MRs | {total} |"),
        format!("| Drafts | {drafts} |"),
        format!("| Avg age | {:.0}h ({:.1}d) |", avg_age, avg_age / 24.0),
        format!("| Stale (>7d) | {stale_count} |"),
        format!("| No reviewer | {no_reviewer} |"),
    ];

    if !reviewer_counts.is_empty() {
        lines.push(String::new());
        lines.push("**Reviewer load:**".to_string());
        let mut sorted_reviewers: Vec<_> = reviewer_counts.iter().collect();
        sorted_reviewers.sort_by(|a, b| b.1.cmp(a.1));
        for (reviewer, count) in sorted_reviewers {
            lines.push(format!("- @{reviewer}: {count} MRs to review"));
        }
    }

    lines.push(String::new());
    lines.push("**By project:**".to_string());
    let mut sorted_projects: Vec<_> = project_counts.iter().collect();
    sorted_projects.sort_by(|a, b| b.1.cmp(a.1));
    for (project, count) in sorted_projects {
        lines.push(format!("- {project}: {count} open"));
    }

    if stale_count > 0 {
        lines.push(String::new());
        lines.push("**Stale MRs (>7 days):**".to_string());
        for m in infos.iter().filter(|m| m.age_hours > 168.0) {
            let age_days = m.age_hours / 24.0;
            let rev = if m.reviewers.is_empty() {
                "no reviewer".to_string()
            } else {
                m.reviewers
                    .iter()
                    .map(|r| format!("@{r}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            lines.push(format!(
                "- {}!{} {} ({:.0}d old, {rev})",
                m.project, m.iid, m.title, age_days
            ));
        }
    }

    lines.join("\n")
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
        let user_notes = mr["user_notes_count"].as_u64().unwrap_or(0);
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
        Err(crate::error::Error::GitLab { status, message }) => {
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
                None => crate::error::Error::GitLab { status, message },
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
            let (id, _) = super::users::resolve_user_id(client, a).await?;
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

/// Rendering half of [`get_mr_discussions`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_mr_discussions(
    project_id: &str,
    mr_iid: u64,
    summary_only: bool,
    discussions: Vec<Value>,
) -> String {
    if discussions.is_empty() {
        return format!("No discussions on !{mr_iid}.");
    }

    // Filter to only non-system discussions with notes
    let mut lines = Vec::new();
    let mut discussion_count = 0u32;
    let mut resolved_count = 0u32;
    let mut unresolved_count = 0u32;
    let mut authors: BTreeMap<String, u32> = BTreeMap::new();

    for d in &discussions {
        let notes = match d["notes"].as_array() {
            Some(n) => n,
            None => continue,
        };

        // Skip system-only discussions
        let has_user_note = notes.iter().any(|n| !n["system"].as_bool().unwrap_or(true));
        if !has_user_note {
            continue;
        }

        discussion_count += 1;
        let resolvable = d["notes"]
            .as_array()
            .and_then(|ns| ns.first())
            .and_then(|n| n["resolvable"].as_bool())
            .unwrap_or(false);

        let is_resolved_bool = if resolvable {
            d["notes"]
                .as_array()
                .and_then(|ns| ns.first())
                .and_then(|n| n["resolved"].as_bool())
                .unwrap_or(false)
        } else {
            false
        };

        if resolvable {
            if is_resolved_bool {
                resolved_count += 1;
            } else {
                unresolved_count += 1;
            }
        }

        let is_resolved = if resolvable {
            if is_resolved_bool {
                " ✓ Resolved"
            } else {
                " ✗ Unresolved"
            }
        } else {
            ""
        };

        for (i, note) in notes.iter().enumerate() {
            if note["system"].as_bool().unwrap_or(true) {
                continue;
            }
            let author = note["author"]["username"].as_str().unwrap_or("?");
            *authors.entry(author.to_string()).or_default() += 1;
            let body = note["body"].as_str().unwrap_or("");
            let created = note["created_at"].as_str().unwrap_or("?");
            let date_short = created.get(..10).unwrap_or(created);

            if i == 0 {
                lines.push(format!(
                    "### Discussion by @{author} ({date_short}){is_resolved}"
                ));
                lines.push(format!("> {}", body.replace('\n', "\n> ")));
            } else {
                lines.push(format!("  **@{author}** ({date_short}):"));
                lines.push(format!("  > {}", body.replace('\n', "\n  > ")));
            }
        }
        lines.push(String::new());
    }

    if discussion_count == 0 {
        return format!("No user discussions on !{mr_iid}.");
    }

    if summary_only {
        let mut author_list: Vec<(&String, &u32)> = authors.iter().collect();
        author_list.sort_by(|a, b| b.1.cmp(a.1));
        let authors_str = author_list
            .iter()
            .take(5)
            .map(|(name, _)| format!("@{name}"))
            .collect::<Vec<_>>()
            .join(", ");
        return format!(
            "{project_id}!{mr_iid}: {discussion_count} discussions, {resolved_count} resolved, {unresolved_count} unresolved ({authors_str})"
        );
    }

    let header = format!("**Discussions: {discussion_count}** on !{mr_iid}\n");
    format!("{header}\n{}", lines.join("\n"))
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

/// Rendering half of [`get_review_load`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_review_load(
    project_id: &str,
    group_id: &str,
    days: u32,
    summary_only: bool,
    mrs: Vec<Value>,
) -> String {
    if mrs.is_empty() {
        return "No merged MRs in this period.".to_string();
    }

    let mut reviewer_counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut mr_with_reviewer = 0u32;

    for mr in &mrs {
        let reviewers: Vec<&str> = mr["reviewers"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v["username"].as_str()).collect())
            .unwrap_or_default();
        if !reviewers.is_empty() {
            mr_with_reviewer += 1;
        }
        for r in reviewers {
            *reviewer_counts.entry(r.to_string()).or_default() += 1;
        }
    }

    if reviewer_counts.is_empty() {
        return format!(
            "No reviewers assigned across {} merged MRs in the last {days} days.",
            mrs.len()
        );
    }

    let total: u32 = reviewer_counts.values().sum();
    let mut entries: Vec<(String, u32)> = reviewer_counts.into_iter().collect();
    entries.sort_by_key(|x| std::cmp::Reverse(x.1));

    let scope = if !group_id.is_empty() {
        group_id
    } else if !project_id.is_empty() {
        project_id
    } else {
        "all"
    };

    // Bus factor: how many reviewers cover 80% of reviews
    let mut cumulative = 0u32;
    let mut bus_factor = 0u32;
    for (_, count) in &entries {
        bus_factor += 1;
        cumulative += count;
        if (cumulative as f64 / total as f64) >= 0.8 {
            break;
        }
    }

    let top_pct = if let Some((_, top_count)) = entries.first() {
        (*top_count as f64 / total as f64) * 100.0
    } else {
        0.0
    };

    if summary_only {
        let reviewers_count = entries.len();
        let top_str = entries
            .first()
            .map(|(name, _)| format!("Top: @{name} ({:.0}%)", top_pct))
            .unwrap_or_else(|| "Top: –".to_string());
        let bus_note = if top_pct > 70.0 {
            " (top reviewer >70%)"
        } else {
            ""
        };
        return format!(
            "{scope}: {reviewers_count} reviewers, {mr_with_reviewer} MRs. {top_str}. Bus factor: {bus_factor}{bus_note}"
        );
    }

    let mut lines = vec![
        format!("## Code Review Load: {scope} (last {days} days)"),
        String::new(),
        "| Reviewer | MRs Reviewed | % of Total | Avg per Day |".to_string(),
        "|----------|--------------|------------|-------------|".to_string(),
    ];

    for (reviewer, count) in &entries {
        let pct = (*count as f64 / total as f64) * 100.0;
        let avg_per_day = *count as f64 / days as f64;
        lines.push(format!(
            "| @{reviewer} | {count} | {pct:.0}% | {avg_per_day:.1} |"
        ));
    }

    lines.push(String::new());
    lines.push(format!(
        "**Bus factor:** {bus_factor} (top reviewer{} cover{} 80% of reviews)",
        if bus_factor == 1 { "" } else { "s" },
        if bus_factor == 1 { "s" } else { "" }
    ));
    lines.push(format!(
        "**Total reviews:** {total} across {mr_with_reviewer} MRs ({} reviewers)",
        entries.len()
    ));

    if top_pct > 70.0 {
        if let Some((top_reviewer, top_count)) = entries.first() {
            lines.push(format!(
                "**Recommendation:** Distribute reviews more evenly — @{top_reviewer} handles {:.0}% ({top_count}/{total})",
                top_pct
            ));
        }
    } else {
        lines.push("**Recommendation:** Review load is reasonably distributed.".to_string());
    }

    lines.join("\n")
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

fn format_week_range(
    start: chrono::DateTime<chrono::Utc>,
    end: chrono::DateTime<chrono::Utc>,
) -> String {
    use chrono::Datelike;
    let end_inclusive = end - chrono::Duration::days(1);
    let start_month = match start.month() {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "?",
    };
    let end_month = match end_inclusive.month() {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "?",
    };
    if start.month() == end_inclusive.month() {
        format!("{start_month} {}-{}", start.day(), end_inclusive.day())
    } else {
        format!(
            "{start_month} {} – {end_month} {}",
            start.day(),
            end_inclusive.day()
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::golden::assert_golden;

    #[test]
    fn diff_stats_count_lines_not_headers_and_say_when_empty() {
        use serde_json::json;
        let diffs = vec![
            json!({"diff": "--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-old\n+new\n+more"}),
            json!({"diff": "+only"}),
        ];
        assert_eq!(super::render_diff_stats(&diffs), "2 files (+3, -1)");
        assert_eq!(super::render_diff_stats(&diffs[1..]), "1 file (+1, -0)");
        assert_eq!(
            super::render_diff_stats(&[]),
            "no changes against the target branch"
        );
    }

    /// Fixed clock so ages and staleness are reproducible.
    fn now() -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339("2026-01-20T12:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc)
    }

    /// Synthetic merge requests covering every branch the renderers take: drafts,
    /// stale and fresh, reviewed and unreviewed, merged by self and by others,
    /// pipelines present and absent, nested project paths.
    fn mr_fixtures() -> Vec<serde_json::Value> {
        vec![
            json!({"iid": 1, "title": "feat: add parser", "state": "merged", "draft": false,
                   "author": {"username": "ada"}, "merged_by": {"username": "lin"},
                   "created_at": "2026-01-01T09:00:00Z", "merged_at": "2026-01-02T15:30:00Z",
                   "reviewers": [{"username": "lin"}, {"username": "sam"}],
                   "source_branch": "feature/parser", "target_branch": "main",
                   "references": {"full": "acme/core/api!1"}, "description": "Adds the parser.",
                   "head_pipeline": {"status": "success"},
                   "web_url": "https://git.example.com/acme/core/api/-/merge_requests/1"}),
            json!({"iid": 2, "title": "fix: crash on empty input", "state": "merged", "draft": false,
                   "author": {"username": "sam"}, "merged_by": {"username": "sam"},
                   "created_at": "2026-01-10T08:00:00Z", "merged_at": "2026-01-10T09:00:00Z",
                   "reviewers": [], "source_branch": "hotfix/empty", "target_branch": "main",
                   "references": {"full": "acme/web/site!2"}, "description": "",
                   "pipeline": {"status": "failed"},
                   "web_url": "https://git.example.com/acme/web/site/-/merge_requests/2"}),
            json!({"iid": 3, "title": "Draft: rework layout", "state": "opened", "draft": true,
                   "author": {"username": "ada"},
                   "created_at": "2026-01-02T10:00:00Z",
                   "reviewers": [{"username": "lin"}], "source_branch": "chore/layout", "target_branch": "develop",
                   "references": {"full": "acme/core/api!3"},
                   "web_url": "https://git.example.com/acme/core/api/-/merge_requests/3"}),
            json!({"iid": 4, "title": "docs: readme", "state": "opened", "draft": false,
                   "author": {"username": "kim"},
                   "created_at": "2026-01-19T12:00:00Z",
                   "reviewers": [], "source_branch": "docs/readme", "target_branch": "main",
                   "references": {"full": "acme/core/worker!4"},
                   "web_url": "https://git.example.com/acme/core/worker/-/merge_requests/4"}),
        ]
    }

    #[test]
    fn golden_mr_renderers() {
        let mrs = mr_fixtures();
        assert_golden(
            "mrs/list.md",
            &render_list_merge_requests(false, true, mrs.clone()),
        );
        assert_golden(
            "mrs/list_summary.txt",
            &render_list_merge_requests(true, false, mrs.clone()),
        );
        assert_golden(
            "mrs/turnaround.md",
            &render_get_mr_turnaround("", "acme", 30, mrs.clone()),
        );
        assert_golden(
            "mrs/dashboard.md",
            &render_get_mr_dashboard("acme", false, mrs.clone(), now()),
        );
        assert_golden(
            "mrs/dashboard_summary.txt",
            &render_get_mr_dashboard("acme", true, mrs.clone(), now()),
        );
        assert_golden(
            "mrs/review_load.md",
            &render_get_review_load("", "acme", 30, false, mrs.clone()),
        );
        assert_golden(
            "mrs/review_load_summary.txt",
            &render_get_review_load("", "acme", 30, true, mrs),
        );
    }

    #[test]
    fn golden_mr_discussions() {
        let discussions = vec![
            json!({"notes": [
                {"author": {"username": "lin"}, "body": "Please add a test for the empty case.", "created_at": "2026-01-01T10:00:00Z",
                 "resolvable": true, "resolved": true, "system": false},
                {"author": {"username": "ada"}, "body": "Added.", "created_at": "2026-01-01T11:00:00Z",
                 "resolvable": true, "resolved": true, "system": false}]}),
            json!({"notes": [
                {"author": {"username": "sam"}, "body": "Naming nit: `x` is unclear.", "created_at": "2026-01-02T09:00:00Z",
                 "resolvable": true, "resolved": false, "system": false}]}),
            json!({"notes": [
                {"author": {"username": "bot"}, "body": "added 1 commit", "created_at": "2026-01-02T09:05:00Z",
                 "resolvable": false, "system": true}]}),
        ];
        assert_golden(
            "mrs/discussions.md",
            &render_get_mr_discussions("acme/core/api", 1, false, discussions.clone()),
        );
        assert_golden(
            "mrs/discussions_summary.txt",
            &render_get_mr_discussions("acme/core/api", 1, true, discussions),
        );
    }

    fn merged(
        iid: u64,
        author: &str,
        merger: &str,
        created: &str,
        merged_at: &str,
    ) -> serde_json::Value {
        json!({"iid": iid, "title": format!("change {iid}"), "author": {"username": author},
               "merged_by": {"username": merger}, "created_at": created, "merged_at": merged_at,
               "web_url": format!("https://git.example.com/acme/api/-/merge_requests/{iid}")})
    }

    #[test]
    fn turnaround_averages_over_several_mrs_and_keeps_a_full_day_in_hours() {
        let out = render_get_mr_turnaround(
            "",
            "acme",
            30,
            vec![
                merged(
                    1,
                    "ada",
                    "lin",
                    "2026-01-01T00:00:00Z",
                    "2026-01-01T02:00:00Z",
                ), // 2h
                merged(
                    2,
                    "ada",
                    "lin",
                    "2026-01-02T00:00:00Z",
                    "2026-01-02T06:00:00Z",
                ), // 6h
                merged(
                    3,
                    "sam",
                    "sam",
                    "2026-01-03T00:00:00Z",
                    "2026-01-04T00:00:00Z",
                ), // exactly 24h
            ],
        );
        assert!(out.contains("- @ada: 2 MRs, avg 4.0h"), "{out}");
        assert!(out.contains("- @lin: 2 MRs merged, avg 4.0h"), "{out}");
        assert!(
            out.contains("— 24.0h"),
            "exactly a day is still shown in hours: {out}"
        );
    }

    fn opened(iid: u64, created: &str) -> serde_json::Value {
        json!({"iid": iid, "title": "t", "author": {"username": "ada"}, "created_at": created, "reviewers": [],
               "web_url": format!("https://git.example.com/acme/api/-/merge_requests/{iid}")})
    }

    #[test]
    fn an_mr_exactly_a_week_old_is_not_stale() {
        let at_limit = render_get_mr_dashboard(
            "acme",
            false,
            vec![opened(1, "2026-01-13T12:00:00Z")],
            now(),
        );
        assert!(at_limit.contains("| Stale (>7d) | 0 |"), "{at_limit}");
        assert!(
            !at_limit.contains("Stale MRs"),
            "no stale section without stale MRs"
        );
        let over = render_get_mr_dashboard(
            "acme",
            false,
            vec![opened(1, "2026-01-13T11:00:00Z")],
            now(),
        );
        assert!(
            over.contains("| Stale (>7d) | 1 |") && over.contains("Stale MRs"),
            "{over}"
        );
        // With a stale MR present, the one exactly a week old is still not listed.
        let both = render_get_mr_dashboard(
            "acme",
            false,
            vec![
                opened(1, "2026-01-13T11:00:00Z"),
                opened(2, "2026-01-13T12:00:00Z"),
            ],
            now(),
        );
        assert!(
            both.contains("acme/api!1 ") && !both.contains("acme/api!2 "),
            "{both}"
        );
    }

    fn reviewed(reviewers: &[&str]) -> serde_json::Value {
        json!({"reviewers": reviewers.iter().map(|r| json!({"username": r})).collect::<Vec<_>>()})
    }

    #[test]
    fn review_load_counts_bus_factor_scope_and_the_seventy_percent_line() {
        // 4 + 1 + 1 reviews: the top two reach 80% (5/6), so the bus factor is 2.
        let mrs = vec![
            reviewed(&["ada", "lin"]),
            reviewed(&["ada", "sam"]),
            reviewed(&["ada"]),
            reviewed(&["ada"]),
            reviewed(&[]),
        ];
        let out = render_get_review_load("acme/api", "", 30, false, mrs.clone());
        assert!(
            out.contains("## Code Review Load: acme/api"),
            "project scope when no group: {out}"
        );
        assert!(out.contains("**Bus factor:** 2"), "{out}");
        assert!(
            out.contains("across 4 MRs"),
            "the MR without reviewers is not counted: {out}"
        );
        // Exactly 70% is not flagged; above it is.
        let seventy: Vec<_> = (0..7)
            .map(|_| reviewed(&["ada"]))
            .chain((0..3).map(|_| reviewed(&["lin"])))
            .collect();
        assert!(
            render_get_review_load("", "g", 30, false, seventy.clone())
                .contains("reasonably distributed")
        );
        assert!(!render_get_review_load("", "g", 30, true, seventy).contains(">70%"));
        let heavy: Vec<_> = (0..8)
            .map(|_| reviewed(&["ada"]))
            .chain((0..2).map(|_| reviewed(&["lin"])))
            .collect();
        assert!(
            render_get_review_load("", "g", 30, false, heavy.clone())
                .contains("Distribute reviews more evenly")
        );
        assert!(render_get_review_load("", "g", 30, true, heavy).contains("(top reviewer >70%)"));
    }

    #[test]
    fn empty_inputs_say_so_rather_than_rendering_empty_tables() {
        assert!(!render_get_mr_dashboard("acme", false, vec![], now()).contains('|'));
        assert!(!render_get_review_load("", "acme", 30, false, vec![]).is_empty());
        assert!(!render_get_mr_turnaround("", "acme", 30, vec![]).is_empty());
    }

    use super::*;
    use serde_json::json;

    /// `references.full` already carries the `!iid` — it must not be appended twice.
    #[test]
    fn mr_reference_does_not_duplicate_the_iid() {
        let mr = json!({ "references": { "full": "group/project!42" } });
        assert_eq!(mr_reference(&mr, 42), "group/project!42");
    }

    #[test]
    fn mr_reference_falls_back_when_missing() {
        assert_eq!(mr_reference(&json!({}), 7), "!7");
        assert_eq!(
            mr_reference(&json!({ "references": { "full": "" } }), 7),
            "!7"
        );
    }

    #[test]
    fn assignee_display_prefers_the_assignees_array() {
        let mr = json!({ "assignees": [{ "username": "alice" }] });
        assert_eq!(assignee_display(&mr), "@alice");
    }

    #[test]
    fn assignee_display_joins_multiple_assignees() {
        let mr = json!({ "assignees": [{ "username": "alice" }, { "username": "bob" }] });
        assert_eq!(assignee_display(&mr), "@alice, @bob");
    }

    #[test]
    fn assignee_display_falls_back_to_the_single_field() {
        // No `assignees` array, only the deprecated single `assignee`.
        let mr = json!({ "assignee": { "username": "carol" } });
        assert_eq!(assignee_display(&mr), "@carol");
    }

    /// The whole point of the fix: an unassigned MR must say so, not render blank.
    #[test]
    fn assignee_display_shows_unassigned_explicitly() {
        assert_eq!(assignee_display(&json!({})), "(unassigned)");
        assert_eq!(
            assignee_display(&json!({ "assignees": [] })),
            "(unassigned)"
        );
        assert_eq!(
            assignee_display(&json!({ "assignee": null })),
            "(unassigned)"
        );
    }

    /// Locks down `mr_project_path` behavior across the full surface of
    /// realistic inputs. This helper feeds 6 downstream tools — a regression
    /// here silently breaks MR analytics across the whole suite.
    ///
    /// Mutations this test catches:
    /// - Changing `/-/merge_requests/` → `/merge_requests/` (breaks subgroups)
    /// - Replacing `strip_prefix('/')` with `trim_start_matches('/')` (works) vs
    ///   `replace('/', "")` (silently flattens `group/subgroup/proj` to `groupsubgroupproj`)
    /// - Returning `Some("?".to_string())` on parse failure instead of `None`
    /// - Returning `Some("".to_string())` for malformed URLs
    /// - Skipping the empty-string guard
    /// - Using `references.full` first (corrupts on `!` in project names)
    /// - Trimming the wrong number of path segments
    #[test]
    fn mr_project_path_extracts_correctly_across_url_shapes() {
        // Standard project
        let mr = json!({
            "web_url": "https://gitlab.example.com/my-group/my-project/-/merge_requests/42"
        });
        assert_eq!(mr_project_path(&mr).as_deref(), Some("my-group/my-project"));

        // Nested subgroup (the main mutation hazard — `find("/merge_requests/")` would match too early)
        let mr = json!({
            "web_url": "https://gitlab.example.com/org/team/backend/api/-/merge_requests/7"
        });
        assert_eq!(
            mr_project_path(&mr).as_deref(),
            Some("org/team/backend/api")
        );

        // Self-hosted instance with non-default port
        let mr = json!({
            "web_url": "https://gitlab.internal.corp:8443/devops/platform/-/merge_requests/1"
        });
        assert_eq!(mr_project_path(&mr).as_deref(), Some("devops/platform"));

        // Single-segment path (user namespace, no group)
        let mr = json!({
            "web_url": "https://gitlab.com/alice/personal-repo/-/merge_requests/3"
        });
        assert_eq!(mr_project_path(&mr).as_deref(), Some("alice/personal-repo"));

        // Project name containing `!` (would corrupt naive `references.full` parsing)
        let mr = json!({
            "web_url": "https://gitlab.example.com/group/wow!stuff/-/merge_requests/1",
            "references": {"full": "group/wow!stuff!1"}  // ambiguous on .split('!').next()
        });
        // web_url path-decoded keeps the `!` literally; we should still get the right path
        assert_eq!(mr_project_path(&mr).as_deref(), Some("group/wow!stuff"));

        // ── Negative cases — all must return None, NOT Some("?") or Some("") ──

        // Missing web_url
        assert_eq!(mr_project_path(&json!({})), None);

        // web_url present but not a URL
        let mr = json!({"web_url": "not-a-url"});
        assert_eq!(mr_project_path(&mr), None);

        // Wrong URL shape (no /-/merge_requests/ segment)
        let mr = json!({"web_url": "https://gitlab.com/group/proj"});
        assert_eq!(mr_project_path(&mr), None);

        // The /merge_requests/ segment without the /-/ prefix must NOT match
        // (catches the most plausible refactor mutation: dropping `/-/`)
        let mr = json!({"web_url": "https://gitlab.com/group/proj/merge_requests/1"});
        assert_eq!(mr_project_path(&mr), None);

        // Empty path before the marker should yield None, not Some("")
        let mr = json!({"web_url": "https://gitlab.com/-/merge_requests/1"});
        assert_eq!(mr_project_path(&mr), None);

        // web_url is the wrong type (number instead of string)
        let mr = json!({"web_url": 42});
        assert_eq!(mr_project_path(&mr), None);
    }
}
