//! repository: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Project search results: source hits first with snippets; lockfile hits listed after
/// them by path only; binary hits by path only — raw image bytes are noise, not evidence.
pub(crate) fn render_search_hits(query: &str, project_id: &str, results: &[Value]) -> String {
    let mut lines = vec![format!(
        "**Search '{query}' in {project_id}: {} results**\n",
        results.len()
    )];
    let mut lockfiles = Vec::new();
    let mut binaries = Vec::new();
    for r in results {
        let path = r["path"].as_str().unwrap_or("?");
        let startline = r["startline"].as_u64().unwrap_or(0);
        let data = r["data"].as_str().unwrap_or("").trim();
        if is_binary_hit(path, data) {
            binaries.push(path);
            continue;
        }
        if is_lockfile(path) {
            lockfiles.push(format!("{path}:{startline}"));
            continue;
        }
        let preview = if data.chars().count() > 200 {
            format!("{}...", data.chars().take(200).collect::<String>())
        } else {
            data.to_string()
        };
        lines.push(format!("**{path}:{startline}**"));
        lines.push(format!("```\n{preview}\n```\n"));
    }
    if !lockfiles.is_empty() {
        lines.push(format!(
            "_Also in lockfiles ({}):_ {}",
            lockfiles.len(),
            lockfiles.join(", ")
        ));
    }
    if !binaries.is_empty() {
        binaries.dedup();
        lines.push(format!(
            "_Also in binary files ({}), preview omitted:_ {}",
            binaries.len(),
            binaries.join(", ")
        ));
    }
    lines.join("\n")
}

/// Rendering half of [`get_tree`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_tree(
    project_id: &str,
    path: &str,
    recursive: bool,
    per_page: u32,
    entries: Vec<Value>,
) -> String {
    if entries.is_empty() {
        let path_str = if path.is_empty() { "root" } else { path };
        return format!("No entries at '{path_str}' in {project_id}.");
    }

    let path_label = if path.is_empty() { "/" } else { path };
    let mut lines = vec![format!(
        "**{project_id}:{path_label}** ({} entries)\n",
        entries.len()
    )];
    // A full page is indistinguishable from "that was everything" unless we say so.
    if entries.len() as u64 >= u64::from(per_page) {
        lines.push(format!(
            "⚠️ Listing stopped at per_page={per_page} — there are probably more entries. Raise per_page or narrow `path`.\n"
        ));
    }

    for entry in &entries {
        let name = entry["name"].as_str().unwrap_or("?");
        let entry_path = entry["path"].as_str().unwrap_or(name);
        let entry_type = entry["type"].as_str().unwrap_or("?");

        let icon = match entry_type {
            "tree" => "📁",
            "blob" => "📄",
            _ => "❓",
        };

        let display = if recursive { entry_path } else { name };
        lines.push(format!("{icon} {display}"));
    }

    lines.join("\n")
}

/// Rendering half of [`compare_branches`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_compare_branches(
    project_id: &str,
    from: &str,
    to: &str,
    data: Value,
) -> String {
    let commits = data["commits"].as_array().map(|a| a.len()).unwrap_or(0);
    let diffs = data["diffs"].as_array().map(|a| a.len()).unwrap_or(0);

    let mut total_add: u64 = 0;
    let mut total_del: u64 = 0;
    let mut files: Vec<String> = Vec::new();

    if let Some(diff_array) = data["diffs"].as_array() {
        for d in diff_array {
            let path = d["new_path"].as_str().unwrap_or("?");
            let diff_text = d["diff"].as_str().unwrap_or("");
            let is_new = d["new_file"].as_bool().unwrap_or(false);
            let is_deleted = d["deleted_file"].as_bool().unwrap_or(false);

            let mut add: u64 = 0;
            let mut del: u64 = 0;
            for line in diff_text.lines() {
                if line.starts_with('+') && !line.starts_with("+++") {
                    add += 1;
                }
                if line.starts_with('-') && !line.starts_with("---") {
                    del += 1;
                }
            }
            total_add += add;
            total_del += del;

            let status = if is_new {
                " (new)"
            } else if is_deleted {
                " (deleted)"
            } else {
                ""
            };
            files.push(format!("  {path}{status} +{add} -{del}"));
        }
    }

    let mut lines = vec![
        format!("**Compare {from} → {to}** in {project_id}"),
        format!(
            "**Commits:** {commits} | **Files:** {diffs} | **Lines:** +{total_add} -{total_del}"
        ),
        String::new(),
    ];

    // Commit list
    if let Some(commit_array) = data["commits"].as_array() {
        lines.push("### Commits".to_string());
        for c in commit_array.iter().rev().take(20) {
            let sha = c["short_id"].as_str().unwrap_or("?");
            let title = c["title"].as_str().unwrap_or("?");
            let author = c["author_name"].as_str().unwrap_or("?");
            lines.push(format!("- `{sha}` {title} — @{author}"));
        }
        if commit_array.len() > 20 {
            lines.push(format!("  ...and {} more", commit_array.len() - 20));
        }
        lines.push(String::new());
    }

    // Files
    if !files.is_empty() {
        lines.push(format!("### Files ({})", files.len()));
        lines.extend(files.into_iter().take(50));
        if diffs > 50 {
            lines.push(format!("  ...and {} more files", diffs - 50));
        }
    }

    lines.join("\n")
}

/// Rendering half of [`list_tags`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_tags(tags: Vec<Value>) -> String {
    if tags.is_empty() {
        return "No tags found.".to_string();
    }

    let mut lines = vec![format!("**Tags: {}**\n", tags.len())];
    for t in &tags {
        let name = t["name"].as_str().unwrap_or("?");
        let msg = t["message"].as_str().unwrap_or("");
        let sha = t["commit"]["short_id"].as_str().unwrap_or("?");
        let date = t["commit"]["created_at"].as_str().unwrap_or("?");
        let date_short = date.get(..10).unwrap_or(date);

        let msg_str = if msg.is_empty() {
            String::new()
        } else {
            format!(" — {msg}")
        };
        lines.push(format!("- **{name}** `{sha}` ({date_short}){msg_str}"));
    }

    lines.join("\n")
}

/// Rendering half of [`get_mr_approvals`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_mr_approvals(mr_iid: u64, data: Value) -> String {
    let approved = data["approved"].as_bool().unwrap_or(false);
    let approvals_required = data["approvals_required"].as_u64().unwrap_or(0);
    let approvals_left = data["approvals_left"].as_u64().unwrap_or(0);

    let approved_by: Vec<String> = data["approved_by"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|u| u["user"]["username"].as_str().map(|s| format!("@{s}")))
                .collect()
        })
        .unwrap_or_default();

    let mut lines = vec![
        format!("**MR !{mr_iid} Approvals**"),
        format!(
            "**Status:** {} | **Required:** {} | **Remaining:** {}",
            if approved { "Approved" } else { "Pending" },
            approvals_required,
            approvals_left,
        ),
    ];

    if !approved_by.is_empty() {
        lines.push(format!("**Approved by:** {}", approved_by.join(", ")));
    }

    lines.join("\n")
}

/// Rendering half of [`get_contributors`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_contributors(project_id: &str, contributors: Vec<Value>) -> String {
    if contributors.is_empty() {
        return format!("No contributor data for {project_id}.");
    }

    let total_commits: u64 = contributors
        .iter()
        .map(|c| c["commits"].as_u64().unwrap_or(0))
        .sum();

    // Commits only — no Additions/Deletions columns. GitLab's contributors
    // endpoint reports both as 0 regardless of history, so rendering them
    // produced a table whose every line ended "+0 -0" and a header reading
    // "Total: N commits, +0 -0". That is not "this project changed nothing",
    // it is "the API does not supply this", and the two must not look alike.
    // Line counts require walking commit diffs — see get_commit_diff for a
    // single commit, or the dev-report tools for aggregated churn (ADR 045).
    let mut lines = vec![
        format!("**{project_id} — {} contributors**", contributors.len()),
        format!("**Total:** {total_commits} commits\n"),
        "| Contributor | Commits | % |".to_string(),
        "|------------|---------|---|".to_string(),
    ];

    for c in contributors.iter().take(20) {
        let name = c["name"].as_str().unwrap_or("?");
        let email = c["email"].as_str().unwrap_or("?");
        let commits = c["commits"].as_u64().unwrap_or(0);
        let pct = if total_commits > 0 {
            commits as f64 / total_commits as f64 * 100.0
        } else {
            0.0
        };

        lines.push(format!("| {name} ({email}) | {commits} | {pct:.0}% |"));
    }

    if contributors.len() > 20 {
        lines.push(format!("| ...and {} more | | |", contributors.len() - 20));
    }

    lines.push(String::from(
        "\n_Line-count columns omitted: the GitLab contributors endpoint returns \
         additions/deletions as 0 for every entry._",
    ));

    lines.join("\n")
}

/// Rendering half of [`get_approval_rules`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_approval_rules(project_id: &str, rules: Vec<Value>) -> String {
    if rules.is_empty() {
        return format!("No approval rules configured for {project_id}.");
    }

    let mut lines = vec![format!(
        "**{project_id} — {} approval rules**\n",
        rules.len()
    )];

    for rule in &rules {
        let name = rule["name"].as_str().unwrap_or("?");
        let approvals_required = rule["approvals_required"].as_u64().unwrap_or(0);
        let rule_type = rule["rule_type"].as_str().unwrap_or("?");

        let eligible: Vec<&str> = rule["eligible_approvers"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v["username"].as_str()).collect())
            .unwrap_or_default();

        let groups: Vec<&str> = rule["groups"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v["name"].as_str()).collect())
            .unwrap_or_default();

        lines.push(format!(
            "- **{name}** (type: {rule_type}, required: {approvals_required})"
        ));
        if !eligible.is_empty() {
            lines.push(format!(
                "  Approvers: {}",
                eligible
                    .iter()
                    .map(|u| format!("@{u}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !groups.is_empty() {
            lines.push(format!("  Groups: {}", groups.join(", ")));
        }
    }

    lines.join("\n")
}

/// Human-readable byte size in binary units (1 KB = 1024 B), one decimal place.
pub(crate) fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    match bytes {
        b if b >= GB => format!("{:.1} GB", b as f64 / GB as f64),
        b if b >= MB => format!("{:.1} MB", b as f64 / MB as f64),
        b if b >= KB => format!("{:.1} KB", b as f64 / KB as f64),
        b => format!("{b} B"),
    }
}

/// Rendering half of [`get_deploy_frequency`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_deploy_frequency(
    project_id: &str,
    days: u32,
    deployments: Vec<Value>,
) -> String {
    if deployments.is_empty() {
        return format!("No successful deployments in the last {days} days for {project_id}.");
    }

    // Group by day and environment
    let mut by_env: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    let mut deployers: BTreeMap<String, u32> = BTreeMap::new();

    for d in &deployments {
        let env_name = d["environment"]["name"].as_str().unwrap_or("?").to_string();
        let created = d["created_at"].as_str().unwrap_or("");
        let day = created.get(..10).unwrap_or(created);
        let deployer = d["user"]["username"].as_str().unwrap_or("?").to_string();

        *by_env
            .entry(env_name)
            .or_default()
            .entry(day.to_string())
            .or_default() += 1;
        *deployers.entry(deployer).or_default() += 1;
    }

    let total = deployments.len();
    let freq = total as f64 / days as f64;

    let mut lines = vec![
        format!("**Deploy Frequency: {project_id}** (last {days}d)\n"),
        "| Metric | Value |".to_string(),
        "|--------|-------|".to_string(),
        format!("| Total deploys | {} |", total),
        format!("| Per day | {:.1} |", freq),
    ];

    // Per-environment breakdown
    lines.push(String::new());
    lines.push("**By environment:**".to_string());
    for (env, days_map) in &by_env {
        let env_total: u32 = days_map.values().sum();
        let env_freq = env_total as f64 / days as f64;
        lines.push(format!(
            "- **{env}**: {env_total} deploys ({env_freq:.1}/day)"
        ));
    }

    // Per-deployer
    lines.push(String::new());
    lines.push("**By deployer:**".to_string());
    let mut sorted_deployers: Vec<_> = deployers.iter().collect();
    sorted_deployers.sort_by(|a, b| b.1.cmp(a.1));
    for (deployer, count) in sorted_deployers {
        lines.push(format!("- @{deployer}: {count} deploys"));
    }

    // Daily timeline (last 7 days max)
    let mut all_days: BTreeMap<String, u32> = BTreeMap::new();
    for days_map in by_env.values() {
        for (day, count) in days_map {
            *all_days.entry(day.clone()).or_default() += count;
        }
    }
    if all_days.len() > 1 {
        lines.push(String::new());
        lines.push("**Daily:**".to_string());
        for (day, count) in all_days.iter().rev().take(7) {
            lines.push(format!("- {day}: {count} deploys"));
        }
    }

    lines.join("\n")
}
