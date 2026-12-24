//! merge_requests: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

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
    by_merger.remove("?"); // GitHub lists do not say who merged.
    if !by_merger.is_empty() {
        lines.push(String::new());
        lines.push("**By merger (who merged):**".to_string());
    }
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

pub(super) fn format_week_range(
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
