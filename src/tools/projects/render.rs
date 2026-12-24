//! projects: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Rendering half of [`list_projects`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_projects(per_page: u32, projects: Vec<Value>) -> String {
    if projects.is_empty() {
        return "No projects found.".to_string();
    }

    // A page exactly as long as the cap is a cut, not a count: say so, or a
    // caller takes the first page for the whole list (ADR 059).
    let mut lines = vec![if projects.len() as u32 >= per_page {
        format!(
            "**Found: {} projects (first page — more may exist; raise `per_page` or narrow `search`)**\n",
            projects.len()
        )
    } else {
        format!("**Found: {} projects**\n", projects.len())
    }];
    for p in &projects {
        let name = p["path_with_namespace"].as_str().unwrap_or("?");
        let id = p["id"].as_u64().unwrap_or(0);
        let desc = p["description"].as_str().unwrap_or("");
        let desc_short = if desc.len() > 80 {
            let truncated: String = desc.chars().take(80).collect();
            format!("{truncated}...")
        } else {
            desc.to_string()
        };
        let stars = p["star_count"].as_u64().unwrap_or(0);
        let visibility = p["visibility"].as_str().unwrap_or("?");

        let desc_part = if desc_short.is_empty() {
            String::new()
        } else {
            format!(" — {desc_short}")
        };

        lines.push(format!(
            "- **{name}** (id: {id}) [{visibility}] ★{stars}{desc_part}"
        ));
    }

    lines.join("\n")
}

/// Rendering half of [`get_project`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_project(p: Value) -> String {
    let name = p["path_with_namespace"].as_str().unwrap_or("?");
    let id = p["id"].as_u64().unwrap_or(0);
    let desc = p["description"].as_str().unwrap_or("No description");
    let default_branch = p["default_branch"].as_str().unwrap_or("main");
    let visibility = p["visibility"].as_str().unwrap_or("?");
    let web_url = p["web_url"].as_str().unwrap_or("");
    let stars = p["star_count"].as_u64().unwrap_or(0);
    let forks = p["forks_count"].as_u64().unwrap_or(0);
    // GitHub has one count for both, so it is not passed off as issues.
    let open = match p["open_issues_and_mrs_count"].as_u64() {
        Some(n) => format!("**Open issues and pull requests:** {n}"),
        None => format!(
            "**Open issues:** {}",
            p["open_issues_count"].as_u64().unwrap_or(0)
        ),
    };
    let created = p["created_at"].as_str().unwrap_or("?");
    let updated = p["last_activity_at"].as_str().unwrap_or("?");
    let archived = p["archived"].as_bool().unwrap_or(false);

    let topics: Vec<&str> = p["topics"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();

    let mut parts = vec![format!("# {name}"), String::new()];

    // Archived projects are read-only: no pushes, no comments, no merges. Surface
    // this first — it invalidates most write operations and GitLab does not
    // reflect it in a merge request's merge_status.
    if archived {
        parts.push(
            "⚠️ **ARCHIVED** — read-only. Pushes, comments, and merges are rejected.".to_string(),
        );
        parts.push(String::new());
    }

    parts.extend([
        format!("**ID:** {id}"),
        format!("**Visibility:** {visibility}"),
        format!("**Default branch:** {default_branch}"),
        format!("**URL:** {web_url}"),
        format!("**Stars:** {stars} | **Forks:** {forks} | {open}"),
        format!("**Created:** {created}"),
        format!("**Last activity:** {updated}"),
    ]);

    if !topics.is_empty() {
        parts.push(format!("**Topics:** {}", topics.join(", ")));
    }

    if desc != "No description" {
        parts.push(String::new());
        parts.push(format!("## Description\n{desc}"));
    }

    parts.join("\n")
}

/// Rendering half of [`list_members`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_members(members: Vec<Value>) -> String {
    if members.is_empty() {
        return "No members found.".to_string();
    }

    let mut lines = vec![format!("**Members: {}**\n", members.len())];
    for m in &members {
        let name = m["name"].as_str().unwrap_or("?");
        let username = m["username"].as_str().unwrap_or("?");
        let access = match m["access_level"].as_u64().unwrap_or(0) {
            10 => "Guest",
            20 => "Reporter",
            30 => "Developer",
            40 => "Maintainer",
            50 => "Owner",
            _ => "?",
        };
        lines.push(format!("- **{name}** (@{username}) — {access}"));
    }

    lines.join("\n")
}

/// Rendering half of [`list_branches`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_branches(branches: Vec<Value>) -> String {
    if branches.is_empty() {
        return "No branches found.".to_string();
    }

    let mut lines = vec![format!("**Branches: {}**\n", branches.len())];
    for b in &branches {
        let name = b["name"].as_str().unwrap_or("?");
        let is_default = b["default"].as_bool().unwrap_or(false);
        let is_protected = b["protected"].as_bool().unwrap_or(false);
        let author = b["commit"]["author_name"].as_str().unwrap_or("?");
        let date = b["commit"]["created_at"].as_str().unwrap_or("?");
        let date_short = date.get(..10).unwrap_or(date);
        let message = b["commit"]["title"].as_str().unwrap_or("");

        let mut flags = Vec::new();
        if is_default {
            flags.push("default");
        }
        if is_protected {
            flags.push("protected");
        }
        let flag_str = if flags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", flags.join(", "))
        };

        lines.push(format!(
            "- **{name}**{flag_str} — {message} (@{author}, {date_short})"
        ));
    }

    lines.join("\n")
}

/// Rendering half of [`search_users`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_search_users(users: Vec<Value>) -> String {
    if users.is_empty() {
        return "No users found.".to_string();
    }

    let mut lines = vec![format!("**Found: {} users**\n", users.len())];
    for u in &users {
        let username = u["username"].as_str().unwrap_or("?");
        let name = u["name"].as_str().unwrap_or("?");
        let state = u["state"].as_str().unwrap_or("?");
        let email = u["email"]
            .as_str()
            .or(u["public_email"].as_str())
            .unwrap_or("–");
        let is_admin = u["is_admin"].as_bool().unwrap_or(false);
        let admin_str = if is_admin { " (admin)" } else { "" };

        lines.push(format!(
            "- **{name}** (@{username}) [{state}] {email}{admin_str}"
        ));
    }

    lines.join("\n")
}

/// Rendering half of [`get_group_members`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_group_members(members: Vec<Value>) -> String {
    if members.is_empty() {
        return "No members found.".to_string();
    }

    let mut lines = vec![format!("**Members: {}**\n", members.len())];
    for m in &members {
        let name = m["name"].as_str().unwrap_or("?");
        let username = m["username"].as_str().unwrap_or("?");
        let state = m["state"].as_str().unwrap_or("?");
        let access = match m["access_level"].as_u64().unwrap_or(0) {
            10 => "Guest",
            20 => "Reporter",
            30 => "Developer",
            40 => "Maintainer",
            50 => "Owner",
            _ => "?",
        };
        let state_str = if state != "active" {
            format!(" [{state}]")
        } else {
            String::new()
        };
        lines.push(format!("- **{name}** (@{username}) — {access}{state_str}"));
    }

    lines.join("\n")
}

/// Rendering half of [`get_project_events`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_project_events(
    project_id: &str,
    summary_only: bool,
    events: Vec<Value>,
) -> String {
    if events.is_empty() {
        return "No events found.".to_string();
    }

    if summary_only {
        use std::collections::BTreeSet;
        let total = events.len();
        let mut pushes = 0u32;
        let mut mrs = 0u32;
        let mut comments = 0u32;
        let mut authors: BTreeSet<String> = BTreeSet::new();
        for e in &events {
            let action_name = e["action_name"].as_str().unwrap_or("");
            let target_type = e["target_type"].as_str().unwrap_or("");
            if e["push_data"].is_object() || action_name.contains("pushed") {
                pushes += 1;
            } else if target_type == "MergeRequest" || action_name.contains("merge") {
                mrs += 1;
            } else if target_type == "Note"
                || target_type == "DiffNote"
                || target_type == "DiscussionNote"
                || action_name.contains("comment")
            {
                comments += 1;
            }
            if let Some(a) = e["author"]["username"].as_str() {
                authors.insert(a.to_string());
            }
        }
        return format!(
            "{project_id}: {total} events ({pushes} pushes, {mrs} MRs, {comments} comments) by {} authors",
            authors.len()
        );
    }

    let mut lines = vec![format!("**Events: {}**\n", events.len())];
    for e in &events {
        let author = e["author"]["username"].as_str().unwrap_or("?");
        let action_name = e["action_name"].as_str().unwrap_or("?");
        let target_type = e["target_type"].as_str().unwrap_or("");
        let target_title = e["target_title"].as_str().unwrap_or("");
        let created = e["created_at"].as_str().unwrap_or("?");
        let date_short = created.get(..10).unwrap_or(created);

        let push_data = if e["push_data"].is_object() {
            let ref_type = e["push_data"]["ref_type"].as_str().unwrap_or("branch");
            let ref_name = e["push_data"]["ref"].as_str().unwrap_or("?");
            let commit_count = e["push_data"]["commit_count"].as_u64().unwrap_or(0);
            format!(" {ref_type} `{ref_name}` ({commit_count} commits)")
        } else {
            String::new()
        };

        let target_str = if !target_title.is_empty() {
            format!(" {target_type}: {target_title}")
        } else if !target_type.is_empty() {
            format!(" {target_type}")
        } else {
            String::new()
        };

        lines.push(format!(
            "- [{date_short}] @{author} {action_name}{push_data}{target_str}"
        ));
    }

    lines.join("\n")
}

/// Render a credential-creation response.
pub(crate) fn render_credential(
    kind: &str,
    name: &str,
    project_id: &str,
    meta: &[String],
    delivery: &CredentialDelivery<'_>,
) -> String {
    let mut lines = vec![
        format!("{kind} **{name}** created for **{project_id}**."),
        String::new(),
    ];
    lines.extend(meta.iter().cloned());
    match delivery {
        CredentialDelivery::Stored { key, protected } => {
            lines.push(format!(
                "**Stored as CI variable:** `{key}` (masked, protected={protected})"
            ));
            lines.push(String::new());
            lines.push(
                "_The value was written directly to CI/CD variables and is not shown here._"
                    .to_string(),
            );
        }
        CredentialDelivery::Revealed { value } => {
            lines.push(String::new());
            lines.push(
                "**Value (shown once — it is now in this transcript, so treat it as disclosed):**"
                    .to_string(),
            );
            lines.push(format!("```\n{value}\n```"));
        }
    }
    lines.join("\n")
}

/// Rendering half of [`list_deploy_tokens`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_deploy_tokens(tokens: Vec<Value>) -> String {
    if tokens.is_empty() {
        return "No deploy tokens found.".to_string();
    }

    let mut lines = vec![format!("**Deploy Tokens: {}**\n", tokens.len())];
    lines.push("| Name | Username | Scopes | Expires | Revoked |".to_string());
    lines.push("|------|----------|--------|---------|---------|".to_string());

    for t in &tokens {
        let name = t["name"].as_str().unwrap_or("?");
        let username = t["username"].as_str().unwrap_or("?");
        let scopes: Vec<&str> = t["scopes"]
            .as_array()
            .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        let expires = t["expires_at"].as_str().unwrap_or("never");
        let revoked = if t["revoked"].as_bool().unwrap_or(false) {
            "yes"
        } else {
            "no"
        };

        lines.push(format!(
            "| {name} | {username} | {} | {expires} | {revoked} |",
            scopes.join(", ")
        ));
    }

    lines.join("\n")
}

/// Inventory of every runner on the instance, oldest version first.
pub(crate) fn render_runner_inventory(
    instance_version: &str,
    rows: &[RunnerRow],
    owned_only: bool,
    activity: bool,
) -> String {
    let mut sorted: Vec<&RunnerRow> = rows.iter().collect();
    sorted.sort_by_key(|r| (minor_of(&r.version).unwrap_or((0, 0)), r.id));
    let online = rows.iter().filter(|r| r.state == "online").count();
    let unsupported = rows
        .iter()
        .filter(|r| runner_lag(&r.version, instance_version).contains("major"))
        .count();
    let mut out = vec![format!(
        "**Runners: {}** ({online} online) · instance GitLab {instance_version}{}",
        rows.len(),
        if unsupported > 0 {
            format!(" · ⚠️ {unsupported} on an older major (unsupported)")
        } else {
            String::new()
        }
    )];
    if owned_only {
        out.push("_Not an admin token: only runners this token owns are listed._".into());
    }
    out.push(String::new());
    let jobs_col = if activity { " Jobs 30d |" } else { "" };
    out.push(format!("| ID | Description | Type | State | Version | vs instance | Platform | Last contact | Tags | Scope |{jobs_col}"));
    out.push(format!("|----|-------------|------|-------|---------|-------------|----------|--------------|------|-------|{}", if activity { "----------|" } else { "" }));
    for r in sorted {
        let jobs = match (activity, r.jobs_30d) {
            (true, Some(n)) if n >= 100 => " 100+ |".to_string(),
            (true, Some(n)) => format!(" {n} |"),
            (true, None) => " ? |".to_string(),
            (false, _) => String::new(),
        };
        out.push(format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |{jobs}",
            r.id,
            if r.description.is_empty() {
                "—"
            } else {
                &r.description
            },
            r.kind.trim_end_matches("_type"),
            r.state,
            if r.version.is_empty() {
                "?"
            } else {
                &r.version
            },
            runner_lag(&r.version, instance_version),
            if r.platform.is_empty() {
                "?"
            } else {
                &r.platform
            },
            if r.contacted.is_empty() {
                "never"
            } else {
                &r.contacted
            },
            if r.tags.is_empty() {
                "_untagged only_".to_string()
            } else {
                r.tags.join(", ")
            },
            if r.scope.is_empty() { "—" } else { &r.scope },
        ));
    }
    out.join("\n")
}

/// Access-token table, soonest expiry first among active tokens, then inactive ones.
///
/// Pure so the expiry arithmetic is testable against a fixed `today`.
pub(crate) fn render_access_tokens(
    project_id: &str,
    tokens: &[Value],
    today: chrono::NaiveDate,
) -> String {
    if tokens.is_empty() {
        return format!("No access tokens on **{project_id}**.");
    }
    let expiry = |t: &Value| {
        t["expires_at"]
            .as_str()
            .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    };
    let is_active = |t: &Value| {
        t["active"].as_bool().unwrap_or(false) && !t["revoked"].as_bool().unwrap_or(false)
    };
    let mut sorted: Vec<&Value> = tokens.iter().collect();
    sorted.sort_by_key(|t| (!is_active(t), expiry(t).unwrap_or(chrono::NaiveDate::MAX)));

    let active = tokens.iter().filter(|t| is_active(t)).count();
    let mut lines = vec![
        format!(
            "**Access tokens on {project_id}: {} ({active} active)**\n",
            tokens.len()
        ),
        "| ID | Name | Role | Scopes | Expires | Last used | State |".to_string(),
        "|----|------|------|--------|---------|-----------|-------|".to_string(),
    ];
    for t in sorted {
        let expires = match expiry(t) {
            Some(d) if is_active(t) => {
                let days = (d - today).num_days();
                if days <= 7 {
                    format!("{d} ⚠️ {days}d")
                } else {
                    d.to_string()
                }
            }
            Some(d) => d.to_string(),
            None => "never".to_string(),
        };
        let state = if t["revoked"].as_bool().unwrap_or(false) {
            "revoked"
        } else if is_active(t) {
            "active"
        } else {
            "expired"
        };
        let last_used = t["last_used_at"]
            .as_str()
            .and_then(|d| d.get(..10))
            .unwrap_or("never");
        lines.push(format!(
            "| {} | {} | {} | {} | {expires} | {last_used} | {state} |",
            t["id"].as_u64().unwrap_or(0),
            t["name"].as_str().unwrap_or("?"),
            access_level_name(t["access_level"].as_u64().unwrap_or(0)),
            str_list(&t["scopes"]).join(", "),
        ));
    }
    lines.join("\n")
}
