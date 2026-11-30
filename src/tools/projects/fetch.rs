//! projects: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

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

/// Get detailed info about a single project.
pub async fn get_project(client: &GitLabClient, project_id: &str) -> Result<String> {
    let path = format!("/projects/{}", urlencoding::encode(project_id));
    let p: Value = client.get(&path, &[]).await?;

    Ok(render_get_project(p))
}

/// List project members.
pub async fn list_members(client: &GitLabClient, project_id: &str) -> Result<String> {
    let path = format!("/projects/{}/members/all", urlencoding::encode(project_id));
    let members: Vec<Value> = client.get(&path, &[("per_page", "100")]).await?;

    Ok(render_list_members(members))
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

    let parts = [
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

    let lines = [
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
pub(super) async fn resolve_namespace(client: &GitLabClient, ns: &str) -> Result<(u64, String)> {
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
        store_secret_or_revoke(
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
        .await?;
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

/// Write the secret into a masked CI variable, or undo the credential entirely.
///
/// A credential that was created but could not be delivered is pure liability: it
/// grants access, nobody holds it, and nothing records that it exists. Rolling back
/// is the only outcome that leaves the project as it was found.
pub(super) async fn store_secret_or_revoke(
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
        store_secret_or_revoke(
            client,
            project_id,
            store_as_ci_variable,
            value,
            variable_protected,
            &format!("/projects/{enc}/access_tokens/{id}"),
            id,
        )
        .await?;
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
        "| Type | Count |".to_string(),
        "|------|-------|".to_string(),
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
