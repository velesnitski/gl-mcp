//! GitLab project tools.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use serde_json::Value;
use std::fmt::Write as _;

use super::users::{access_level_name, parse_access_level, protection_level_name, resolve_user_id};

/// List projects accessible to the authenticated user.
pub async fn list_projects(client: &GitLabClient, search: &str, per_page: u32) -> Result<String> {
    let per_page_str = per_page.to_string();
    let mut params = vec![
        ("per_page", per_page_str.as_str()),
        ("order_by", "last_activity_at"),
        ("sort", "desc"),
    ];
    if !search.is_empty() {
        params.push(("search", search));
    }

    let projects: Vec<Value> = client.get("/projects", &params).await?;

    Ok(render_list_projects(per_page, projects))
}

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

/// Get detailed info about a single project.
pub async fn get_project(client: &GitLabClient, project_id: &str) -> Result<String> {
    let path = format!("/projects/{}", urlencoding::encode(project_id));
    let p: Value = client.get(&path, &[]).await?;

    Ok(render_get_project(p))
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
    let open_issues = p["open_issues_count"].as_u64().unwrap_or(0);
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
        format!("**Stars:** {stars} | **Forks:** {forks} | **Open issues:** {open_issues}"),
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

/// List project members.
pub async fn list_members(client: &GitLabClient, project_id: &str) -> Result<String> {
    let path = format!("/projects/{}/members/all", urlencoding::encode(project_id));
    let members: Vec<Value> = client.get(&path, &[("per_page", "100")]).await?;

    Ok(render_list_members(members))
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

/// List branches for a project.
pub async fn list_branches(
    client: &GitLabClient,
    project_id: &str,
    search: &str,
    per_page: u32,
) -> Result<String> {
    let per_page_str = per_page.to_string();
    let path = format!(
        "/projects/{}/repository/branches",
        urlencoding::encode(project_id)
    );

    // Branches API accepts sort=name_asc|updated_asc|updated_desc only;
    // order_by is not a valid param and "desc" alone 400s on GitLab 17+.
    let mut params: Vec<(&str, &str)> = vec![("per_page", &per_page_str), ("sort", "updated_desc")];
    if !search.is_empty() {
        params.push(("search", search));
    }

    let branches: Vec<Value> = client.get(&path, &params).await?;

    Ok(render_list_branches(branches))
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

/// Delete a branch from a project.
pub async fn delete_branch(
    client: &GitLabClient,
    project_id: &str,
    branch: &str,
) -> Result<String> {
    let path = format!(
        "/projects/{}/repository/branches/{}",
        urlencoding::encode(project_id),
        urlencoding::encode(branch)
    );
    client.delete(&path).await?;
    Ok(format!("Branch `{branch}` deleted from **{project_id}**."))
}

/// Create a branch from a source ref (default: main).
pub async fn create_branch(
    client: &GitLabClient,
    project_id: &str,
    branch: &str,
    ref_name: &str,
) -> Result<String> {
    let from = if ref_name.is_empty() {
        "main"
    } else {
        ref_name
    };
    let path = format!(
        "/projects/{}/repository/branches?branch={}&ref={}",
        urlencoding::encode(project_id),
        urlencoding::encode(branch),
        urlencoding::encode(from),
    );
    let b: Value = client.post(&path, &serde_json::json!({})).await?;
    let name = b["name"].as_str().unwrap_or(branch);
    let sha = b["commit"]["short_id"].as_str().unwrap_or("?");
    Ok(format!(
        "Branch `{name}` created from `{from}` at `{sha}` in **{project_id}**."
    ))
}

/// Look up a GitLab user by username or numeric ID.
pub async fn get_user(
    client: &GitLabClient,
    username: &str,
    user_id: Option<u32>,
) -> Result<String> {
    let user: Value = if let Some(id) = user_id {
        let cache_key = format!("user_id:{id}");
        client
            .get_cached(&cache_key, &format!("/users/{id}"), &[], 60)
            .await?
    } else {
        let cache_key = format!("user:{username}");
        let users: Vec<Value> = client
            .get_cached(&cache_key, "/users", &[("username", username)], 60)
            .await?;
        users
            .into_iter()
            .next()
            .ok_or_else(|| crate::error::Error::UserInput(format!("User not found: {username}")))?
    };

    let username = user["username"].as_str().unwrap_or("?");
    let name = user["name"].as_str().unwrap_or("?");
    let email = user["email"]
        .as_str()
        .or(user["public_email"].as_str())
        .unwrap_or("–");
    let state = user["state"].as_str().unwrap_or("?");
    let id = user["id"].as_u64().unwrap_or(0);
    let created = user["created_at"].as_str().unwrap_or("?");
    let last_sign_in = user["last_sign_in_at"].as_str().unwrap_or("–");
    let is_admin = user["is_admin"].as_bool().unwrap_or(false);
    let web_url = user["web_url"].as_str().unwrap_or("");

    let admin_str = if is_admin { " (admin)" } else { "" };

    let parts = vec![
        format!("# @{username} — {name}{admin_str}"),
        String::new(),
        format!("**ID:** {id}"),
        format!("**State:** {state}"),
        format!("**Email:** {email}"),
        format!("**Created:** {created}"),
        format!("**Last sign-in:** {last_sign_in}"),
        format!("**URL:** {web_url}"),
    ];

    Ok(parts.join("\n"))
}

/// Search GitLab users by name, username, or email.
pub async fn search_users(client: &GitLabClient, query: &str, per_page: u32) -> Result<String> {
    let per_page_str = per_page.to_string();
    let params = vec![("search", query), ("per_page", &per_page_str)];

    let users: Vec<Value> = client.get("/users", &params).await?;

    Ok(render_search_users(users))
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

/// Get all members of a group (including inherited members).
pub async fn get_group_members(
    client: &GitLabClient,
    group_id: &str,
    per_page: u32,
) -> Result<String> {
    let per_page_str = per_page.to_string();
    let path = format!("/groups/{}/members/all", urlencoding::encode(group_id));

    let members: Vec<Value> = client
        .get(&path, &[("per_page", per_page_str.as_str())])
        .await?;

    Ok(render_get_group_members(members))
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

/// Get recent project events (activity feed).
pub async fn get_project_events(
    client: &GitLabClient,
    project_id: &str,
    action: &str,
    per_page: u32,
    summary_only: bool,
) -> Result<String> {
    let per_page_str = per_page.to_string();
    let path = format!("/projects/{}/events", urlencoding::encode(project_id));

    let mut params: Vec<(&str, &str)> = vec![("per_page", &per_page_str)];
    if !action.is_empty() {
        params.push(("action", action));
    }

    let events: Vec<Value> = client.get(&path, &params).await?;

    Ok(render_get_project_events(project_id, summary_only, events))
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

/// Check protection status for a single branch.
pub async fn check_branch_protection(
    client: &GitLabClient,
    project_id: &str,
    branch: &str,
) -> Result<String> {
    let path = format!(
        "/projects/{}/protected_branches/{}",
        urlencoding::encode(project_id),
        urlencoding::encode(branch)
    );

    let result: std::result::Result<Value, _> = client.get(&path, &[]).await;

    let pb = match result {
        Ok(v) => v,
        Err(crate::error::Error::GitLab { status, .. }) if status.as_u16() == 404 => {
            // A 404 here means "no protection RULE for this name" — which is
            // also what you get for a branch that does not exist at all. The
            // two are very different answers: reporting a typo'd or deleted
            // branch as "not protected" reads as a real compliance gap and
            // invites someone to "fix" a branch that was never there. Probe
            // the branch itself before answering (ADR 045).
            let branch_path = format!(
                "/projects/{}/repository/branches/{}",
                urlencoding::encode(project_id),
                urlencoding::encode(branch)
            );
            let exists: std::result::Result<Value, _> = client.get(&branch_path, &[]).await;
            return match exists {
                Ok(_) => Ok(format!("Branch '{branch}' exists but is NOT protected.")),
                Err(crate::error::Error::GitLab { status, .. }) if status.as_u16() == 404 => {
                    Ok(format!(
                        "Branch '{branch}' does not exist in this project — so there is \
                         nothing to protect. Check the name (the default branch is not \
                         always 'main')."
                    ))
                }
                // Probe failed for some other reason: report the protection
                // fact we do know, and say the existence check was unavailable.
                Err(_) => Ok(format!(
                    "Branch '{branch}' has no protection rule (could not verify whether \
                     the branch exists)."
                )),
            };
        }
        Err(e) => return Err(e),
    };

    let name = pb["name"].as_str().unwrap_or(branch);
    let allow_force_push = pb["allow_force_push"].as_bool().unwrap_or(false);
    let code_owner_required = pb["code_owner_approval_required"]
        .as_bool()
        .unwrap_or(false);

    fn format_access_levels(arr: Option<&Vec<Value>>) -> String {
        match arr {
            Some(items) if !items.is_empty() => items
                .iter()
                .map(|v| {
                    let level = v["access_level"].as_u64().unwrap_or(0);
                    let desc = v["access_level_description"].as_str().unwrap_or("");
                    if !desc.is_empty() && desc != protection_level_name(level) {
                        format!("{} ({desc})", protection_level_name(level))
                    } else {
                        protection_level_name(level).to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(", "),
            _ => "–".to_string(),
        }
    }

    let push_access = format_access_levels(pb["push_access_levels"].as_array());
    let merge_access = format_access_levels(pb["merge_access_levels"].as_array());

    let lines = vec![
        format!("# Protected branch: {name}"),
        String::new(),
        format!("**Push access:** {push_access}"),
        format!("**Merge access:** {merge_access}"),
        format!("**Allow force push:** {allow_force_push}"),
        format!("**Code owner approval required:** {code_owner_required}"),
    ];

    Ok(lines.join("\n"))
}

/// Update branch protection settings (delete + recreate, since GitLab has no PATCH).
pub async fn update_branch_protection(
    client: &GitLabClient,
    project_id: &str,
    branch: &str,
    push_access_level: u32,
    merge_access_level: u32,
    allow_force_push: bool,
    code_owner_approval_required: bool,
) -> Result<String> {
    let enc_project = urlencoding::encode(project_id).to_string();
    let enc_branch = urlencoding::encode(branch).to_string();

    // Validate access levels
    let valid_levels = [0u32, 30, 40, 60];
    if !valid_levels.contains(&push_access_level) {
        return Err(Error::user_input(format!(
            "Invalid push_access_level {push_access_level}. Use 0 (None), 30 (Developer), 40 (Maintainer), or 60 (Admin)."
        )));
    }
    if !valid_levels.contains(&merge_access_level) {
        return Err(Error::user_input(format!(
            "Invalid merge_access_level {merge_access_level}. Use 0 (None), 30 (Developer), 40 (Maintainer), or 60 (Admin)."
        )));
    }

    // Delete existing protection (if any) — ignore 404
    let delete_path = format!("/projects/{enc_project}/protected_branches/{enc_branch}");
    if let Err(e) = client.delete(&delete_path).await {
        match e {
            crate::error::Error::GitLab { status, .. } if status.as_u16() == 404 => {
                // Not previously protected — that's fine
            }
            other => return Err(other),
        }
    }

    // Create new protection — encode params in URL since GitLab API takes query params here
    let create_path = format!(
        "/projects/{enc_project}/protected_branches?name={enc_branch}&push_access_level={push_access_level}&merge_access_level={merge_access_level}&allow_force_push={allow_force_push}&code_owner_approval_required={code_owner_approval_required}",
    );
    let body = serde_json::json!({});
    let _: Value = client.post(&create_path, &body).await?;

    Ok(format!(
        "Branch protection updated for `{branch}` on **{project_id}**:\n- Push: {} ({push_access_level})\n- Merge: {} ({merge_access_level})\n- Allow force push: {allow_force_push}\n- Code owner approval required: {code_owner_approval_required}",
        protection_level_name(push_access_level.into()),
        protection_level_name(merge_access_level.into())
    ))
}

/// Create a new GitLab project.
#[allow(clippy::too_many_arguments)]
pub async fn create_project(
    client: &GitLabClient,
    name: &str,
    path: &str,
    namespace_id: Option<u32>,
    namespace: &str,
    visibility: &str,
    default_branch: &str,
    description: &str,
    initialize_with_readme: bool,
) -> Result<String> {
    let effective_path = if path.is_empty() { name } else { path };

    let mut body = serde_json::json!({
        "name": name,
        "path": effective_path,
        "visibility": visibility,
        "default_branch": default_branch,
        "initialize_with_readme": initialize_with_readme,
    });
    // Namespace: a full group path or numeric id via `namespace` takes precedence
    // (resolved + validated so mistakes fail fast); otherwise fall back to the
    // numeric namespace_id.
    if !namespace.is_empty() {
        let (ns_id, _) = resolve_namespace(client, namespace).await?;
        body["namespace_id"] = serde_json::json!(ns_id);
    } else if let Some(ns) = namespace_id {
        body["namespace_id"] = serde_json::json!(ns);
    }
    if !description.is_empty() {
        body["description"] = serde_json::json!(description);
    }

    let p: Value = client.post("/projects", &body).await?;

    let id = p["id"].as_u64().unwrap_or(0);
    let full_path = p["path_with_namespace"].as_str().unwrap_or("?");
    let web_url = p["web_url"].as_str().unwrap_or("");
    let default_branch_resp = p["default_branch"].as_str().unwrap_or(default_branch);
    let visibility_resp = p["visibility"].as_str().unwrap_or(visibility);

    let mut lines = vec![
        format!("Project **{full_path}** created."),
        String::new(),
        format!("**ID:** {id}"),
        format!("**Path:** {full_path}"),
        format!("**Visibility:** {visibility_resp}"),
        format!("**Default branch:** {default_branch_resp}"),
        format!("**URL:** {web_url}"),
    ];

    // A project that cannot run a pipeline is a poor end to an otherwise complete
    // setup: CI config, variables and a schedule can all be added and the result
    // still never executes. Say it at creation, where it is cheap to fix.
    let runners: Vec<Value> = client
        .get(&format!("/projects/{id}/runners"), &[("per_page", "20")])
        .await
        .or_default_logged();
    if runners.is_empty() {
        lines.push(String::new());
        lines.push("> ⚠️ **No runner is attached to this project**, so any pipeline will sit `pending` indefinitely rather than fail. Enable inherited runners with `update_project` (`shared_runners_enabled` / `group_runners_enabled`), or check what is available with `list_project_runners`.".to_string());
    }

    Ok(lines.join("\n"))
}

/// Resolve a namespace given as a numeric group ID or a full group path, returning
/// `(numeric id, full_path)`. Validates the group is accessible. `GET /groups/:id`
/// accepts both a numeric id and a URL-encoded path, so one call handles both.
async fn resolve_namespace(client: &GitLabClient, ns: &str) -> Result<(u64, String)> {
    let g: Value = client
        .get(&format!("/groups/{}", urlencoding::encode(ns)), &[])
        .await?;
    let id = g["id"].as_u64().ok_or_else(|| {
        crate::error::Error::UserInput(format!("Group '{ns}' not found or not accessible"))
    })?;
    let full = g["full_path"].as_str().unwrap_or(ns).to_string();
    Ok((id, full))
}

/// Transfer a project to a different namespace/group (PUT /projects/:id/transfer).
/// `namespace` is a numeric group id or a full path like `group/subgroup`. The
/// target is resolved and validated before the move, which is non-destructive.
pub async fn transfer_project(
    client: &GitLabClient,
    project_id: &str,
    namespace: &str,
) -> Result<String> {
    let (ns_id, ns_full) = resolve_namespace(client, namespace).await?;
    let path = format!("/projects/{}/transfer", urlencoding::encode(project_id));
    let proj: Value = client
        .put(&path, &serde_json::json!({ "namespace": ns_id }))
        .await?;
    let full = proj["path_with_namespace"].as_str().unwrap_or("?");
    let web_url = proj["web_url"].as_str().unwrap_or("");
    let mut out = format!("Transferred **{project_id}** into `{ns_full}` → new path `{full}`");
    if !web_url.is_empty() {
        out.push('\n');
        out.push_str(web_url);
    }
    Ok(out)
}

/// Delete a project (DELETE /projects/:id) — irreversible. Guarded:
/// `confirm_full_path` must exactly equal the project's `path_with_namespace`,
/// so a mistyped id cannot delete the wrong project.
pub async fn delete_project(
    client: &GitLabClient,
    project_id: &str,
    confirm_full_path: &str,
) -> Result<String> {
    let proj: Value = client
        .get(
            &format!("/projects/{}", urlencoding::encode(project_id)),
            &[],
        )
        .await?;
    let actual = proj["path_with_namespace"].as_str().unwrap_or("");
    if confirm_full_path.trim() != actual {
        return Err(crate::error::Error::UserInput(format!(
            "Refusing to delete: confirm_full_path ('{}') does not match the project's full path ('{}'). Pass the exact path_with_namespace to confirm.",
            confirm_full_path.trim(),
            actual
        )));
    }
    client
        .delete(&format!("/projects/{}", urlencoding::encode(project_id)))
        .await?;
    Ok(format!(
        "Deleted **{actual}**. GitLab may retain it for a deletion-protection window (marked for deletion) before permanent removal."
    ))
}

/// Add a member to a project (POST /projects/:id/members). `user` is a username
/// (with or without `@`) or a numeric id; `access_level` is a role name
/// (guest/reporter/developer/maintainer/owner) or number. Optional `expires_at`
/// (YYYY-MM-DD) sets a membership expiry.
pub async fn add_member(
    client: &GitLabClient,
    project_id: &str,
    user: &str,
    access_level: &str,
    expires_at: &str,
) -> Result<String> {
    let (user_id, username) = resolve_user_id(client, user).await?;
    let level = parse_access_level(access_level)?;
    let mut body = serde_json::json!({ "user_id": user_id, "access_level": level });
    if !expires_at.is_empty() {
        body["expires_at"] = serde_json::json!(expires_at);
    }
    let path = format!("/projects/{}/members", urlencoding::encode(project_id));
    let m: Value = client.post(&path, &body).await?;
    let role = m["access_level"]
        .as_u64()
        .map(access_level_name)
        .unwrap_or("?");
    let expiry = m["expires_at"].as_str().filter(|s| !s.is_empty());
    let mut out =
        format!("Added **@{username}** (id {user_id}) to **{project_id}** as **{role}**.");
    if let Some(e) = expiry {
        let _ = write!(out, " Expires {e}.");
    }
    Ok(out)
}

/// Add a member to a group (POST /groups/:id/members). Unlike `add_member`, this
/// grants access to **all projects in the group**. `group_id` is a numeric id or
/// a full path (e.g. `my-org/devops`); `user`/`access_level`/`expires_at` behave
/// as in `add_member`.
pub async fn add_group_member(
    client: &GitLabClient,
    group_id: &str,
    user: &str,
    access_level: &str,
    expires_at: &str,
) -> Result<String> {
    let (user_id, username) = resolve_user_id(client, user).await?;
    let level = parse_access_level(access_level)?;
    let mut body = serde_json::json!({ "user_id": user_id, "access_level": level });
    if !expires_at.is_empty() {
        body["expires_at"] = serde_json::json!(expires_at);
    }
    let path = format!("/groups/{}/members", urlencoding::encode(group_id));
    let m: Value = client.post(&path, &body).await?;
    let role = m["access_level"]
        .as_u64()
        .map(access_level_name)
        .unwrap_or("?");
    let expiry = m["expires_at"].as_str().filter(|s| !s.is_empty());
    let mut out = format!(
        "Added **@{username}** (id {user_id}) to group **{group_id}** as **{role}** — grants access to all projects in the group."
    );
    if let Some(e) = expiry {
        let _ = write!(out, " Expires {e}.");
    }
    Ok(out)
}

/// Create a new deploy token for a project.
#[allow(clippy::too_many_arguments)]
pub async fn create_deploy_token(
    client: &GitLabClient,
    project_id: &str,
    name: &str,
    scopes: &[&str],
    expires_at: &str,
    username: &str,
    store_as_ci_variable: &str,
    reveal_token: bool,
    variable_protected: bool,
) -> Result<String> {
    let valid_scopes = [
        "read_repository",
        "read_registry",
        "write_registry",
        "read_package_registry",
        "write_package_registry",
    ];
    for s in scopes {
        if !valid_scopes.contains(s) {
            return Err(Error::user_input(format!(
                "Invalid scope '{s}'. Valid scopes: {}",
                valid_scopes.join(", ")
            )));
        }
    }

    if scopes.is_empty() {
        return Err(Error::user_input(
            "At least one scope is required.".to_string(),
        ));
    }
    // Same delivery contract as every other credential this server mints: a secret
    // that only ever needed to travel from GitLab to GitLab's own CI variables should
    // not pass through a logged channel on the way.
    if let Some(err) = delivery_error(store_as_ci_variable, reveal_token) {
        return Err(Error::user_input(err));
    }

    let path = format!(
        "/projects/{}/deploy_tokens",
        urlencoding::encode(project_id)
    );

    let mut body = serde_json::json!({
        "name": name,
        "scopes": scopes,
    });
    if !expires_at.is_empty() {
        body["expires_at"] = serde_json::json!(expires_at);
    }
    if !username.is_empty() {
        body["username"] = serde_json::json!(username);
    }

    let t: Value = client.post(&path, &body).await?;

    let id = t["id"].as_u64().unwrap_or(0);
    let token_name = t["name"].as_str().unwrap_or(name);
    let token_username = t["username"].as_str().unwrap_or("?");
    let token_value = t["token"].as_str().unwrap_or("");
    let token_expires = t["expires_at"].as_str().unwrap_or("never");
    let token_scopes: Vec<&str> = t["scopes"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();

    let meta = vec![
        format!("**ID:** {id}"),
        format!("**Username:** {token_username}"),
        format!("**Scopes:** {}", token_scopes.join(", ")),
        format!("**Expires:** {token_expires}"),
    ];

    if !store_as_ci_variable.is_empty() {
        if let Err(msg) = store_secret_or_revoke(
            client,
            project_id,
            store_as_ci_variable,
            token_value,
            variable_protected,
            &format!(
                "/projects/{}/deploy_tokens/{id}",
                urlencoding::encode(project_id)
            ),
            id,
        )
        .await
        {
            return Err(msg);
        }
        return Ok(render_credential(
            "Deploy token",
            token_name,
            project_id,
            &meta,
            &CredentialDelivery::Stored {
                key: store_as_ci_variable,
                protected: variable_protected,
            },
        ));
    }

    Ok(render_credential(
        "Deploy token",
        token_name,
        project_id,
        &meta,
        &CredentialDelivery::Revealed { value: token_value },
    ))
}

/// Scopes accepted for a project access token.
const PAT_SCOPES: &[&str] = &[
    "api",
    "read_api",
    "read_repository",
    "write_repository",
    "read_registry",
    "write_registry",
    "create_runner",
    "manage_runner",
    "k8s_proxy",
    "ai_features",
    "read_observability",
    "write_observability",
    "self_rotate",
];

/// How a freshly minted credential reaches whatever consumes it.
///
/// Modelled as an enum rather than an `Option<&str>` on purpose: in the `Stored` arm
/// the secret is **not in scope at all**, so no later edit to the renderer can leak it
/// by accident, and a test can assert exactly that. A convention that is merely
/// documented gets broken; one the type system enforces does not.
pub(crate) enum CredentialDelivery<'a> {
    /// Written straight into a masked CI/CD variable. The value never reaches output.
    Stored { key: &'a str, protected: bool },
    /// Handed back in the response — and therefore into the transcript and the
    /// model's context, both of which are retained.
    Revealed { value: &'a str },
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

/// Refuse a request whose delivery route is unstated or unusable.
///
/// Shared by every tool that mints a credential, so the safe default cannot drift
/// apart between them — which is precisely what had happened: one tool asked how the
/// secret should travel while its neighbour simply printed it.
pub(crate) fn delivery_error(store_as_ci_variable: &str, reveal_token: bool) -> Option<String> {
    let storing = !store_as_ci_variable.is_empty();
    if !storing && !reveal_token {
        return Some(
            "choose how the credential is delivered before it is created.\n\n\
- `store_as_ci_variable: \"MY_KEY\"` — written into a masked CI/CD variable; only \
metadata is returned. Prefer this.\n\
- `reveal_token: true` — returned in the response, which places a live credential in \
this conversation's transcript and the model's context. Use only when something \
outside CI must consume the value.\n\n\
Nothing was created."
                .to_string(),
        );
    }
    if storing
        && !store_as_ci_variable
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Some(format!(
            "`{store_as_ci_variable}` is not a valid CI variable key (letters, digits and underscore only). Nothing was created."
        ));
    }
    None
}

/// Write the secret into a masked CI variable, or undo the credential entirely.
///
/// A credential that was created but could not be delivered is pure liability: it
/// grants access, nobody holds it, and nothing records that it exists. Rolling back
/// is the only outcome that leaves the project as it was found.
async fn store_secret_or_revoke(
    client: &GitLabClient,
    project_id: &str,
    key: &str,
    value: &str,
    protected: bool,
    revoke_path: &str,
    id: u64,
) -> Result<()> {
    let enc = urlencoding::encode(project_id);
    let body = serde_json::json!({
        "key": key,
        "value": value,
        "masked": true,
        "protected": protected,
        "variable_type": "env_var",
    });
    match client
        .post::<Value>(&format!("/projects/{enc}/variables"), &body)
        .await
    {
        Ok(_) => Ok(()),
        Err(e) => {
            let head =
                format!("the credential was created but writing CI variable `{key}` failed: {e}");
            // Classified by outcome, not wording: a clean rollback is the caller's to fix;
            // a failed rollback leaves a live credential nobody holds, and must alert.
            if client.delete(revoke_path).await.is_ok() {
                Err(Error::user_input(format!(
                    "{head}\n\nIt has been **revoked**, so nothing is left dangling and no value was disclosed. A masked value must be at least 8 characters with no whitespace — fix the key or the constraint and run this again."
                )))
            } else {
                Err(Error::other(format!(
                    "{head}\n\n⚠️ Revoking it also failed — id **{id}** still exists on {project_id} and must be removed manually."
                )))
            }
        }
    }
}

/// Reject a malformed request **before** a credential exists.
///
/// Every check here is deliberately pre-flight: a token that is created and then found
/// to be undeliverable has already been minted, and cleaning that up is strictly worse
/// than never issuing it.
pub(crate) fn pat_request_error(
    scopes: &[&str],
    access_level: u32,
    store_as_ci_variable: &str,
    reveal_token: bool,
) -> Option<String> {
    if scopes.is_empty() {
        return Some(format!(
            "At least one scope is required. Valid: {}",
            PAT_SCOPES.join(", ")
        ));
    }
    for s in scopes {
        if !PAT_SCOPES.contains(s) {
            return Some(format!(
                "Invalid scope '{s}'. Valid: {}",
                PAT_SCOPES.join(", ")
            ));
        }
    }
    if !(10..=50).contains(&access_level) || access_level % 10 != 0 {
        return Some("access_level must be 10 (guest), 20 (reporter), 30 (developer), 40 (maintainer) or 50 (owner).".to_string());
    }
    delivery_error(store_as_ci_variable, reveal_token)
}

/// Create a project access token.
///
/// Unlike a deploy token — which has no `write_repository` scope at all — this can
/// carry the permission a push from CI actually needs, which is where automated
/// workflows otherwise break to the UI at the one step that matters.
///
/// **The value is not returned by default.** Output from an MCP server lands in a
/// model's context and in the conversation transcript, both retained and logged; a
/// credential that arrives there has to be considered disclosed. So delivery is an
/// explicit choice: either the value is written straight into a masked CI/CD variable
/// and only metadata comes back, or the caller asks for it in the clear. Choosing
/// neither is refused *before* the token is created — minting a credential nobody can
/// reach only leaves litter to clean up.
///
/// If the variable write fails, the token is **revoked** rather than left orphaned: a
/// credential created but not delivered is pure liability.
#[allow(clippy::too_many_arguments)]
pub async fn create_project_access_token(
    client: &GitLabClient,
    project_id: &str,
    name: &str,
    scopes: &[&str],
    expires_at: &str,
    access_level: u32,
    store_as_ci_variable: &str,
    reveal_token: bool,
    variable_protected: bool,
) -> Result<String> {
    if let Some(err) = pat_request_error(scopes, access_level, store_as_ci_variable, reveal_token) {
        return Err(Error::user_input(err));
    }
    let storing = !store_as_ci_variable.is_empty();

    let enc = urlencoding::encode(project_id);
    let mut body = serde_json::json!({
        "name": name,
        "scopes": scopes,
        "access_level": access_level,
    });
    if !expires_at.is_empty() {
        body["expires_at"] = serde_json::json!(expires_at);
    }
    let t: Value = client
        .post(&format!("/projects/{enc}/access_tokens"), &body)
        .await?;

    let id = t["id"].as_u64().unwrap_or(0);
    let token_name = t["name"].as_str().unwrap_or(name);
    let expires = t["expires_at"].as_str().unwrap_or("never");
    let granted: Vec<&str> = t["scopes"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let value = t["token"].as_str().unwrap_or("");

    let meta = vec![
        format!("**ID:** {id}"),
        format!("**Scopes:** {}", granted.join(", ")),
        format!("**Access level:** {access_level}"),
        format!("**Expires:** {expires}"),
    ];

    if storing {
        if let Err(msg) = store_secret_or_revoke(
            client,
            project_id,
            store_as_ci_variable,
            value,
            variable_protected,
            &format!("/projects/{enc}/access_tokens/{id}"),
            id,
        )
        .await
        {
            return Err(msg);
        }
        Ok(render_credential(
            "Project access token",
            token_name,
            project_id,
            &meta,
            &CredentialDelivery::Stored {
                key: store_as_ci_variable,
                protected: variable_protected,
            },
        ))
    } else {
        Ok(render_credential(
            "Project access token",
            token_name,
            project_id,
            &meta,
            &CredentialDelivery::Revealed { value },
        ))
    }
}

/// List deploy tokens for a project (token values are never returned by GitLab).
pub async fn list_deploy_tokens(client: &GitLabClient, project_id: &str) -> Result<String> {
    let path = format!(
        "/projects/{}/deploy_tokens",
        urlencoding::encode(project_id)
    );

    let tokens: Vec<Value> = client.get(&path, &[("per_page", "100")]).await?;

    Ok(render_list_deploy_tokens(tokens))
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

/// Find stale branches: merged but not deleted, or inactive for N days.
pub async fn get_stale_branches(
    client: &GitLabClient,
    project_id: &str,
    inactive_days: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let cutoff = chrono::Utc::now() - chrono::Duration::days(inactive_days as i64);
    let cutoff_ts = cutoff.timestamp();

    // Fetch all branches (paginate)
    let mut all_branches: Vec<Value> = Vec::new();
    let mut page = 1u32;
    loop {
        let page_str = page.to_string();
        let branches: Vec<Value> = client
            .get(
                &format!("/projects/{encoded}/repository/branches"),
                &[("per_page", "100"), ("page", &page_str)],
            )
            .await?;
        if branches.is_empty() {
            break;
        }
        let count = branches.len();
        all_branches.extend(branches);
        if count < 100 {
            break;
        }
        page += 1;
        if page > 10 {
            break;
        } // cap at 1000 branches
    }

    if all_branches.is_empty() {
        return Ok(format!("No branches found for {project_id}."));
    }

    let total = all_branches.len();
    let mut stale: Vec<(String, String, String, bool)> = Vec::new(); // (name, last_commit_date, author, is_merged)

    for b in &all_branches {
        let name = b["name"].as_str().unwrap_or("?");
        let is_default = b["default"].as_bool().unwrap_or(false);
        let is_protected = b["protected"].as_bool().unwrap_or(false);
        let merged = b["merged"].as_bool().unwrap_or(false);

        // Skip default and protected branches
        if is_default || is_protected {
            continue;
        }

        let committed_date = b["commit"]["committed_date"]
            .as_str()
            .or(b["commit"]["created_at"].as_str())
            .unwrap_or("");

        let is_old = chrono::DateTime::parse_from_rfc3339(committed_date)
            .ok()
            .map(|dt| dt.timestamp() < cutoff_ts)
            .unwrap_or(false);

        if merged || is_old {
            let date_short = committed_date.get(..10).unwrap_or(committed_date);
            let author = b["commit"]["author_name"].as_str().unwrap_or("?");
            stale.push((
                name.to_string(),
                date_short.to_string(),
                author.to_string(),
                merged,
            ));
        }
    }

    if stale.is_empty() {
        return Ok(format!(
            "No stale branches in {project_id} ({total} branches, cutoff: {inactive_days} days)."
        ));
    }

    let merged_count = stale.iter().filter(|s| s.3).count();
    let inactive_count = stale.iter().filter(|s| !s.3).count();

    let mut lines = vec![
        format!(
            "**Stale Branches: {project_id}** ({} stale / {total} total)\n",
            stale.len()
        ),
        format!("| Type | Count |"),
        format!("|------|-------|"),
        format!("| Merged (safe to delete) | {merged_count} |"),
        format!("| Inactive (>{inactive_days}d, not merged) | {inactive_count} |"),
    ];

    // List merged first (safe to delete)
    if merged_count > 0 {
        lines.push(String::new());
        lines.push("**Merged (safe to delete):**".to_string());
        for (name, date, author, merged) in &stale {
            if *merged {
                lines.push(format!("- `{name}` last: {date} by {author}"));
            }
        }
    }

    if inactive_count > 0 {
        lines.push(String::new());
        lines.push(format!("**Inactive (>{inactive_days}d, NOT merged):**"));
        for (name, date, author, merged) in &stale {
            if !*merged {
                lines.push(format!("- `{name}` last: {date} by {author}"));
            }
        }
    }

    Ok(lines.join("\n"))
}

/// What a project's runners mean for a job that is sitting `pending`.
///
/// GitLab renders all four of these as `pending (0s)` — byte-identical output for a
/// missing runner, a sleeping runner, a tag typo and a genuinely busy queue. They are
/// four different problems with four different fixes, and collapsing them into
/// "waiting" is what makes a stuck job unreadable.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RunnerVerdict {
    /// Nothing is attached to the project at all.
    NoRunners,
    /// Runners exist, but every one of them is offline.
    AllOffline,
    /// Runners are online, but none accepts this job's tags.
    NoTagMatch,
    /// At least one online runner can take the job — a pending job here really is
    /// just queued.
    Eligible,
    /// No runner is known to match, but some online runner's tag settings could not
    /// be read — saying "no match" here would be a guess.
    Unknown,
}

pub(crate) struct RunnerFacts {
    /// Online and not paused: able to take a job right now.
    pub online: bool,
    pub tags: Vec<String>,
    /// `None` when neither the list nor the runner's own record said.
    pub run_untagged: Option<bool>,
}

/// String list from a JSON array field (`tag_list`, `scopes`); empty when absent.
pub(crate) fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Runner facts from `GET /projects/:id/runners`, after [`with_runner_details`].
pub(crate) fn runner_facts(raw: &[Value]) -> Vec<RunnerFacts> {
    raw.iter()
        .map(|r| RunnerFacts {
            online: (r["online"].as_bool().unwrap_or(false)
                || r["status"].as_str() == Some("online"))
                && !r["paused"].as_bool().unwrap_or(false),
            tags: str_list(&r["tag_list"]),
            run_untagged: r["run_untagged"].as_bool(),
        })
        .collect()
}

/// The project runner list omits `tag_list` and `run_untagged`, the two fields that
/// decide whether a job can be picked up. Fill them in from each runner's own record
/// (`GET /runners/:id`). A record the token may not read stays incomplete, and the
/// verdict then says it cannot tell instead of assuming the defaults.
pub(crate) async fn with_runner_details(client: &GitLabClient, mut raw: Vec<Value>) -> Vec<Value> {
    const MAX_DETAILS: usize = 25;
    let ids: Vec<(usize, u64)> = raw
        .iter()
        .enumerate()
        .filter(|(_, r)| r.get("run_untagged").is_none() || r.get("tag_list").is_none())
        .filter_map(|(i, r)| r["id"].as_u64().map(|id| (i, id)))
        .take(MAX_DETAILS)
        .collect();
    let paths: Vec<String> = ids.iter().map(|(_, id)| format!("/runners/{id}")).collect();
    let details =
        futures::future::join_all(paths.iter().map(|p| client.get::<Value>(p, &[]))).await;
    for ((i, _), d) in ids.into_iter().zip(details) {
        let Ok(d) = d else { continue };
        for key in ["tag_list", "run_untagged", "paused"] {
            if !d[key].is_null() {
                raw[i][key] = d[key].clone();
            }
        }
    }
    raw
}

impl RunnerVerdict {
    /// One-line diagnosis for a pending job.
    pub(crate) fn pending_note(&self) -> &'static str {
        match self {
            Self::NoRunners => {
                "no runner is attached to this project — it will wait forever, not fail"
            }
            Self::AllOffline => "every attached runner is offline",
            Self::NoTagMatch => "no online runner accepts this job's tags",
            Self::Eligible => "an online runner matches — genuinely queued",
            Self::Unknown => {
                "no runner is known to match, but the tag settings of some online runners are not visible to this token — cannot tell queued from unrunnable"
            }
        }
    }
}

/// Decide whether a job carrying `job_tags` can be picked up at all.
pub(crate) fn runner_verdict(runners: &[RunnerFacts], job_tags: &[String]) -> RunnerVerdict {
    if runners.is_empty() {
        return RunnerVerdict::NoRunners;
    }
    let online: Vec<&RunnerFacts> = runners.iter().filter(|r| r.online).collect();
    if online.is_empty() {
        return RunnerVerdict::AllOffline;
    }
    // An untagged job needs a runner willing to take untagged work; a tagged job
    // needs every one of its tags present on one runner. A runner whose settings
    // were not readable is never counted as a match, and never as a mismatch.
    let mut unknown = false;
    let eligible = online.iter().any(|r| match r.run_untagged {
        None => {
            unknown = true;
            false
        }
        Some(untagged) if job_tags.is_empty() => untagged,
        Some(_) => job_tags.iter().all(|t| r.tags.iter().any(|rt| rt == t)),
    });
    if eligible {
        RunnerVerdict::Eligible
    } else if unknown {
        RunnerVerdict::Unknown
    } else {
        RunnerVerdict::NoTagMatch
    }
}

/// One runner (or runner machine) for the instance-wide inventory.
#[derive(Debug, Clone, Default)]
pub(crate) struct RunnerRow {
    pub id: u64,
    pub description: String,
    pub kind: String,
    pub state: String,
    pub version: String,
    pub platform: String,
    pub contacted: String,
    pub tags: Vec<String>,
    pub scope: String,
    pub jobs_30d: Option<usize>,
}

/// "N.M" from a version string.
fn minor_of(v: &str) -> Option<(u32, u32)> {
    let mut it = v.split('.');
    Some((
        it.next()?.trim_start_matches('v').parse().ok()?,
        it.next()?.parse().ok()?,
    ))
}

/// How far a runner is behind the instance: GitLab supports runners on the
/// instance's own major.minor; a runner on an older major is unsupported.
pub(crate) fn runner_lag(runner: &str, instance: &str) -> String {
    match (minor_of(runner), minor_of(instance)) {
        (Some((rm, rn)), Some((im, inn))) if (rm, rn) == (im, inn) => "current".into(),
        (Some((rm, _)), Some((im, _))) if rm < im => format!("⚠️ {} major behind", im - rm),
        (Some((rm, rn)), Some((im, inn))) if rm == im && rn < inn => {
            format!("{} minor behind", inn - rn)
        }
        (Some(_), Some(_)) => "ahead".into(),
        _ => "?".into(),
    }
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

/// Every runner on the instance (admin token), or the token's own runners
/// otherwise, with version per runner machine, lag behind the instance, platform,
/// last contact, tags and scope; optionally jobs over the last 30 days.
pub async fn list_runners(
    client: &GitLabClient,
    status: Option<&str>,
    include_activity: bool,
) -> Result<String> {
    const MAX_RUNNERS: usize = 200;
    let mut params: Vec<(&str, &str)> = Vec::new();
    if let Some(st) = status.filter(|s| !s.is_empty()) {
        params.push(("status", st));
    }
    let (runners, owned_only): (Vec<Value>, bool) =
        match client.get_all_pages("/runners/all", &params, 4).await {
            Ok(r) => (r, false),
            Err(Error::GitLab { status, .. }) if status.as_u16() == 403 => {
                (client.get_all_pages("/runners", &params, 4).await?, true)
            }
            Err(e) => return Err(e),
        };
    let version: Value = client.get("/version", &[]).await.unwrap_or(Value::Null);
    let instance_version = version["version"]
        .as_str()
        .unwrap_or("?")
        .split('-')
        .next()
        .unwrap_or("?")
        .to_string();
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(30)).to_rfc3339();
    let cutoff = cutoff.as_str();

    let mut rows = Vec::new();
    for chunk in runners
        .iter()
        .take(MAX_RUNNERS)
        .collect::<Vec<_>>()
        .chunks(8)
    {
        let fetched = futures::future::join_all(chunk.iter().map(|r| async move {
            let id = r["id"].as_u64().unwrap_or(0);
            let detail: Value = client
                .get(&format!("/runners/{id}"), &[])
                .await
                .unwrap_or(Value::Null);
            let managers: Vec<Value> = client
                .get(&format!("/runners/{id}/managers"), &[])
                .await
                .unwrap_or_default();
            let jobs = if include_activity {
                client
                    .get::<Vec<Value>>(
                        &format!("/runners/{id}/jobs"),
                        &[("per_page", "100"), ("order_by", "id"), ("sort", "desc")],
                    )
                    .await
                    .ok()
                    .map(|j| {
                        j.iter()
                            .filter(|x| x["created_at"].as_str().unwrap_or("") >= cutoff)
                            .count()
                    })
            } else {
                None
            };
            (r, detail, managers, jobs)
        }))
        .await;
        for (r, d, managers, jobs) in fetched {
            let paused = d["paused"]
                .as_bool()
                .or(r["paused"].as_bool())
                .unwrap_or(false);
            let state = if paused {
                "paused".to_string()
            } else {
                r["status"].as_str().unwrap_or("?").to_string()
            };
            let mut scope: Vec<String> = str_list_paths(&d["projects"], "path_with_namespace");
            scope.extend(str_list_paths(&d["groups"], "full_path"));
            let scope = match scope.len() {
                0 => String::new(),
                1..=2 => scope.join(", "),
                n => format!("{}, {} +{}", scope[0], scope[1], n - 2),
            };
            let base = RunnerRow {
                id: r["id"].as_u64().unwrap_or(0),
                description: r["description"].as_str().unwrap_or("").to_string(),
                kind: r["runner_type"].as_str().unwrap_or("?").to_string(),
                state,
                tags: str_list(&d["tag_list"]),
                scope,
                jobs_30d: jobs,
                ..Default::default()
            };
            if managers.is_empty() {
                rows.push(RunnerRow {
                    version: d["version"].as_str().unwrap_or("").to_string(),
                    platform: d["platform"].as_str().unwrap_or("").to_string(),
                    contacted: d["contacted_at"]
                        .as_str()
                        .unwrap_or("")
                        .get(..10)
                        .unwrap_or("")
                        .to_string(),
                    ..base.clone()
                });
            }
            for m in &managers {
                rows.push(RunnerRow {
                    version: m["version"].as_str().unwrap_or("").to_string(),
                    platform: format!(
                        "{} {}",
                        m["platform"].as_str().unwrap_or(""),
                        m["architecture"].as_str().unwrap_or("")
                    )
                    .trim()
                    .to_string(),
                    contacted: m["contacted_at"]
                        .as_str()
                        .unwrap_or("")
                        .get(..10)
                        .unwrap_or("")
                        .to_string(),
                    ..base.clone()
                });
            }
        }
    }
    if rows.is_empty() {
        return Ok(if owned_only {
            "No runners visible to this token (not an admin token: only its own runners are listed).".into()
        } else {
            "No runners on this instance.".into()
        });
    }
    let mut out = render_runner_inventory(&instance_version, &rows, owned_only, include_activity);
    if runners.len() > MAX_RUNNERS {
        let _ = write!(
            out,
            "\n\n_Showing the first {MAX_RUNNERS} of {} runners._",
            runners.len()
        );
    }
    Ok(out)
}

/// Values of `key` in an array of objects (runner projects/groups).
fn str_list_paths(v: &Value, key: &str) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x[key].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// List the runners that can take this project's jobs, and answer the question that
/// actually gets asked: *can anything here run my job?*
pub async fn list_project_runners(
    client: &GitLabClient,
    project_id: &str,
    job_tags: &[String],
) -> Result<String> {
    let enc = urlencoding::encode(project_id);
    let raw: Vec<Value> = client
        .get(&format!("/projects/{enc}/runners"), &[("per_page", "100")])
        .await?;
    let raw = with_runner_details(client, raw).await;

    let facts = runner_facts(&raw);

    let verdict = runner_verdict(&facts, job_tags);
    let scope = if job_tags.is_empty() {
        "an untagged job".to_string()
    } else {
        format!("a job tagged `{}`", job_tags.join("`, `"))
    };

    let mut lines = vec![format!(
        "**Runners for {project_id}: {} attached, {} online**\n",
        facts.len(),
        facts.iter().filter(|f| f.online).count()
    )];

    lines.push(match verdict {
        RunnerVerdict::NoRunners => format!(
            "❌ **No runner is attached at all** — {scope} will sit `pending` forever, not fail. Enable inherited runners via `update_project` (`shared_runners_enabled` / `group_runners_enabled`), or register one."
        ),
        RunnerVerdict::AllOffline => format!(
            "❌ **Every attached runner is offline** — {scope} cannot start. This is a host/agent problem, not a configuration one."
        ),
        RunnerVerdict::NoTagMatch => format!(
            "❌ **No online runner accepts {scope}** — the tags do not match any runner's tag list. Fix the job's tags or the runner's, rather than waiting."
        ),
        RunnerVerdict::Eligible => format!(
            "✅ **{scope} can be picked up** — at least one online runner matches. A pending job here is genuinely queued."
        ),
        RunnerVerdict::Unknown => format!(
            "❓ **Cannot tell whether {scope} can be picked up** — no runner is known to match, and the tag settings of some online runners are not visible to this token (`?` below). Check them in the runner settings before assuming the job is just queued."
        ),
    });
    lines.push(String::new());

    if raw.is_empty() {
        return Ok(lines.join("\n"));
    }

    lines.push("| Runner | Type | Online | Tags | Untagged jobs |".to_string());
    lines.push("|--------|------|--------|------|---------------|".to_string());
    for (r, f) in raw.iter().zip(facts.iter()) {
        let desc = r["description"].as_str().unwrap_or("?");
        let rtype = r["runner_type"].as_str().unwrap_or("?");
        let tags = if f.tags.is_empty() {
            "_none_".to_string()
        } else {
            f.tags.join(", ")
        };
        lines.push(format!(
            "| {desc} | {rtype} | {} | {tags} | {} |",
            if f.online { "✅" } else { "❌" },
            match f.run_untagged {
                Some(true) => "yes",
                Some(false) => "no",
                None => "?",
            }
        ));
    }

    Ok(lines.join("\n"))
}

/// Update project settings.
///
/// Deliberately covers the CI toggles first: without them a project created through
/// this server cannot be made able to run anything, which leaves the automation one
/// step short of working.
#[allow(clippy::too_many_arguments)]
pub async fn update_project(
    client: &GitLabClient,
    project_id: &str,
    shared_runners_enabled: Option<bool>,
    group_runners_enabled: Option<bool>,
    default_branch: &str,
    visibility: &str,
    merge_method: &str,
    description: &str,
) -> Result<String> {
    let mut body = serde_json::Map::new();
    if let Some(v) = shared_runners_enabled {
        body.insert("shared_runners_enabled".into(), serde_json::json!(v));
    }
    if let Some(v) = group_runners_enabled {
        body.insert("group_runners_enabled".into(), serde_json::json!(v));
    }
    if !default_branch.is_empty() {
        body.insert("default_branch".into(), serde_json::json!(default_branch));
    }
    if !visibility.is_empty() {
        if !["private", "internal", "public"].contains(&visibility) {
            return Err(Error::user_input(format!(
                "invalid visibility '{visibility}'. Use private, internal or public."
            )));
        }
        body.insert("visibility".into(), serde_json::json!(visibility));
    }
    if !merge_method.is_empty() {
        if !["merge", "rebase_merge", "ff"].contains(&merge_method) {
            return Err(Error::user_input(format!(
                "invalid merge_method '{merge_method}'. Use merge, rebase_merge or ff."
            )));
        }
        body.insert("merge_method".into(), serde_json::json!(merge_method));
    }
    if !description.is_empty() {
        body.insert("description".into(), serde_json::json!(description));
    }
    if body.is_empty() {
        return Err(Error::user_input(
            "nothing to update — pass at least one setting.".to_string(),
        ));
    }

    let changed: Vec<String> = body.keys().cloned().collect();
    let p: Value = client
        .put(
            &format!("/projects/{}", urlencoding::encode(project_id)),
            &Value::Object(body),
        )
        .await?;

    let full_path = p["path_with_namespace"].as_str().unwrap_or(project_id);
    let mut lines = vec![
        format!("Project **{full_path}** updated ({}).", changed.join(", ")),
        String::new(),
    ];
    for k in &changed {
        lines.push(format!("**{k}:** {}", p[k.as_str()]));
    }
    Ok(lines.join("\n"))
}

/// List a project's access tokens — metadata only; GitLab never returns the value again.
pub async fn list_project_access_tokens(client: &GitLabClient, project_id: &str) -> Result<String> {
    let enc = urlencoding::encode(project_id);
    let tokens: Vec<Value> = client
        .get(
            &format!("/projects/{enc}/access_tokens"),
            &[("per_page", "100")],
        )
        .await?;
    Ok(render_access_tokens(
        project_id,
        &tokens,
        chrono::Utc::now().date_naive(),
    ))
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

/// Revoke a project access token, guarded by its exact name.
///
/// Revocation cannot be undone and breaks whatever holds the token, so the caller must
/// name the token it means — an id typo must not silently revoke a neighbour.
pub async fn revoke_project_access_token(
    client: &GitLabClient,
    project_id: &str,
    token_id: u64,
    confirm_name: &str,
) -> Result<String> {
    let path = format!(
        "/projects/{}/access_tokens/{token_id}",
        urlencoding::encode(project_id)
    );
    let token: Value = client.get(&path, &[]).await?;
    let name = token["name"].as_str().unwrap_or("");
    if name != confirm_name {
        return Err(Error::user_input(format!(
            "token {token_id} on {project_id} is named `{name}`, not `{confirm_name}`. Nothing was revoked."
        )));
    }
    if token["revoked"].as_bool().unwrap_or(false) {
        return Err(Error::user_input(format!(
            "token {token_id} (`{name}`) is already revoked."
        )));
    }
    client.delete(&path).await?;
    Ok(format!(
        "Access token **{name}** (id {token_id}) on **{project_id}** revoked.\n\n_Anything still using it will now fail authentication — including CI variables it was stored in; delete or replace those too._"
    ))
}

#[cfg(test)]
mod pat_tests {
    use super::{
        CredentialDelivery, RunnerFacts, RunnerRow, RunnerVerdict, pat_request_error,
        render_access_tokens, render_credential, render_runner_inventory, runner_facts, runner_lag,
        runner_verdict,
    };

    /// Key-shaped literals never live in the repo, not even fake ones — assembled here.
    fn fake_secret() -> String {
        format!("{}{}", "glpat-", "NOTAREALTOKEN000000000")
    }

    #[test]
    fn a_stored_credential_never_appears_in_the_response() {
        // The whole point of the Stored path: the value is not in scope for the
        // renderer, so the response cannot contain it however the text changes.
        let secret = fake_secret();
        let meta = vec!["**ID:** 42".to_string(), "**Scopes:** api".to_string()];
        let out = render_credential(
            "Project access token",
            "ci-push",
            "group/proj",
            &meta,
            &CredentialDelivery::Stored {
                key: "CI_PUSH_TOKEN",
                protected: false,
            },
        );
        assert!(
            !out.contains(&secret),
            "value leaked into a stored response: {out}"
        );
        assert!(
            !out.contains("glpat-"),
            "even the prefix must not appear: {out}"
        );
        assert!(
            out.contains("CI_PUSH_TOKEN"),
            "the variable key is the useful part: {out}"
        );
        assert!(out.contains("**ID:** 42"), "metadata must survive: {out}");
    }

    #[test]
    fn a_revealed_credential_says_it_is_disclosed() {
        // The unsafe path stays available, but it must not look routine.
        let secret = fake_secret();
        let out = render_credential(
            "Deploy token",
            "reader",
            "group/proj",
            &[],
            &CredentialDelivery::Revealed { value: &secret },
        );
        assert!(out.contains(&secret));
        assert!(
            out.contains("disclosed"),
            "the reveal path must name the consequence: {out}"
        );
    }

    #[test]
    fn runner_states_that_look_identical_are_told_apart() {
        let tagged = |t: &[&str], online: bool| RunnerFacts {
            online,
            tags: t.iter().map(|s| s.to_string()).collect(),
            run_untagged: Some(false),
        };
        let untagged_ok = RunnerFacts {
            online: true,
            tags: vec![],
            run_untagged: Some(true),
        };
        let docker = vec!["docker".to_string()];

        // Four situations GitLab renders as the same `pending (0s)`.
        assert_eq!(runner_verdict(&[], &docker), RunnerVerdict::NoRunners);
        assert_eq!(
            runner_verdict(&[tagged(&["docker"], false)], &docker),
            RunnerVerdict::AllOffline
        );
        assert_eq!(
            runner_verdict(&[tagged(&["arm64"], true)], &docker),
            RunnerVerdict::NoTagMatch
        );
        assert_eq!(
            runner_verdict(&[tagged(&["docker"], true)], &docker),
            RunnerVerdict::Eligible
        );

        // An untagged job needs a runner that accepts untagged work — a tagged-only
        // runner sitting online is not eligibility.
        assert_eq!(runner_verdict(&[untagged_ok], &[]), RunnerVerdict::Eligible);
        assert_eq!(
            runner_verdict(&[tagged(&["docker"], true)], &[]),
            RunnerVerdict::NoTagMatch
        );

        // Every tag must be present on one runner, not spread across two.
        let both = vec!["docker".to_string(), "arm64".to_string()];
        assert_eq!(
            runner_verdict(
                &[tagged(&["docker"], true), tagged(&["arm64"], true)],
                &both
            ),
            RunnerVerdict::NoTagMatch
        );
        assert_eq!(
            runner_verdict(&[tagged(&["docker", "arm64"], true)], &both),
            RunnerVerdict::Eligible
        );
    }

    #[test]
    fn delivery_must_be_chosen_before_a_token_exists() {
        // Neither route chosen: refuse up front. Minting a credential nobody can read
        // leaves litter that has to be hunted down later.
        let err = pat_request_error(&["api"], 30, "", false).expect("must refuse");
        assert!(
            err.contains("choose how the credential is delivered"),
            "{err}"
        );
        assert!(err.contains("Nothing was created"), "{err}");

        // Either route on its own is enough.
        assert!(pat_request_error(&["api"], 30, "MY_KEY", false).is_none());
        assert!(pat_request_error(&["api"], 30, "", true).is_none());
    }

    #[test]
    fn scope_and_level_are_validated_up_front() {
        assert!(
            pat_request_error(&[], 30, "K", false).is_some(),
            "empty scopes"
        );
        let err = pat_request_error(&["write_everything"], 30, "K", false).expect("bad scope");
        assert!(err.contains("Invalid scope"), "{err}");
        // write_repository is the whole reason this exists alongside deploy tokens.
        assert!(pat_request_error(&["write_repository"], 40, "K", false).is_none());
        assert!(
            pat_request_error(&["api"], 35, "K", false).is_some(),
            "35 is not a level"
        );
        assert!(
            pat_request_error(&["api"], 0, "K", false).is_some(),
            "0 is not a level"
        );
    }

    #[test]
    fn variable_key_shape_is_checked_before_creation() {
        // GitLab rejects these keys, and finding out afterwards means the token
        // already exists with nowhere to put it.
        let err = pat_request_error(&["api"], 30, "my-key", false).expect("dash is invalid");
        assert!(err.contains("Nothing was created"), "{err}");
        assert!(pat_request_error(&["api"], 30, "MY KEY", false).is_some());
        assert!(pat_request_error(&["api"], 30, "CI_PUSH_TOKEN", false).is_none());
    }

    #[test]
    fn access_tokens_sort_active_by_expiry_and_flag_the_imminent() {
        use serde_json::json;
        let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 10).unwrap();
        let tokens = vec![
            json!({"id": 1, "name": "old", "active": false, "revoked": true, "access_level": 30, "scopes": ["api"], "expires_at": "2026-01-01"}),
            json!({"id": 2, "name": "later", "active": true, "revoked": false, "access_level": 40, "scopes": ["read_api"], "expires_at": "2026-06-01", "last_used_at": "2026-01-09T08:00:00Z"}),
            json!({"id": 3, "name": "soon", "active": true, "revoked": false, "access_level": 30, "scopes": ["write_repository"], "expires_at": "2026-01-15"}),
            json!({"id": 4, "name": "lapsed", "active": false, "revoked": false, "access_level": 30, "scopes": [], "expires_at": "2026-01-05"}),
        ];
        let out = render_access_tokens("g/p", &tokens, today);
        assert!(out.contains("4 (2 active)"));
        let pos = |n: &str| out.find(&format!("| {n} |")).unwrap();
        assert!(pos("soon") < pos("later"), "active, soonest expiry first");
        assert!(
            pos("later") < pos("old") && pos("later") < pos("lapsed"),
            "inactive last"
        );
        assert!(
            out.contains("2026-01-15 ⚠️ 5d"),
            "expiry within 7 days flagged"
        );
        assert!(!out.contains("2026-06-01 ⚠️"));
        assert!(
            !out.contains("2026-01-05 ⚠️"),
            "an inactive token is not flagged as expiring"
        );
        assert!(out.contains("| revoked |") && out.contains("| expired |"));
        assert!(out.contains("Maintainer") && out.contains("| 2026-01-09 |"));
        assert_eq!(
            render_access_tokens("g/p", &[], today),
            "No access tokens on **g/p**."
        );
    }

    #[test]
    fn runner_facts_read_tags_and_status_forms() {
        use serde_json::json;
        let f = runner_facts(&[
            json!({"status": "online", "tag_list": ["docker", "linux"], "run_untagged": false}),
            json!({"online": false, "tag_list": []}),
        ]);
        assert!(
            f[0].online && f[0].tags == ["docker", "linux"] && f[0].run_untagged == Some(false)
        );
        assert!(
            !f[1].online && f[1].run_untagged.is_none(),
            "an absent run_untagged is unknown, never assumed true"
        );
        let paused = runner_facts(&[json!({"status": "online", "paused": true})]);
        assert!(!paused[0].online, "a paused runner takes no jobs");
    }

    #[test]
    fn runner_inventory_orders_by_version_and_flags_unsupported_majors() {
        assert_eq!(runner_lag("19.2.4", "19.2.9"), "current");
        assert_eq!(runner_lag("19.0.1", "19.2.9"), "2 minor behind");
        assert_eq!(runner_lag("15.9.1", "19.2.9"), "⚠️ 4 major behind");
        assert_eq!(runner_lag("", "19.2.9"), "?");
        let row = |id, v: &str, state: &str| RunnerRow {
            id,
            version: v.into(),
            state: state.into(),
            kind: "instance_type".into(),
            ..Default::default()
        };
        let out = render_runner_inventory(
            "19.2.9",
            &[
                row(2, "19.2.4", "online"),
                row(1, "15.9.1", "online"),
                row(3, "18.11.3", "paused"),
            ],
            false,
            false,
        );
        assert!(out.starts_with(
            "**Runners: 3** (2 online) · instance GitLab 19.2.9 · ⚠️ 2 on an older major"
        ));
        let ids: Vec<&str> = out
            .lines()
            .filter(|l| l.starts_with("| ") && !l.starts_with("| ID"))
            .map(|l| l.split('|').nth(1).unwrap().trim())
            .collect();
        assert_eq!(ids, ["1", "3", "2"], "oldest version first");
        assert!(out.contains("| instance |") && out.contains("_untagged only_"));
    }

    #[test]
    fn unreadable_runner_settings_are_unknown_not_a_match() {
        use serde_json::json;
        // The project runner list as GitLab returns it: no tag_list, no run_untagged.
        let listed =
            runner_facts(&[json!({"id": 2, "status": "online", "runner_type": "instance_type"})]);
        assert_eq!(runner_verdict(&listed, &[]), RunnerVerdict::Unknown);
        assert_eq!(
            runner_verdict(&listed, &["docker".to_string()]),
            RunnerVerdict::Unknown
        );
        // Once the runner's own record is merged in, the verdict is definite.
        let detailed = runner_facts(&[
            json!({"status": "online", "tag_list": ["docker", "dind"], "run_untagged": false}),
        ]);
        assert_eq!(runner_verdict(&detailed, &[]), RunnerVerdict::NoTagMatch);
        assert_eq!(
            runner_verdict(&detailed, &["docker".to_string()]),
            RunnerVerdict::Eligible
        );
    }
}
