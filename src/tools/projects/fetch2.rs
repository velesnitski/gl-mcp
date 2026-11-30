//! projects: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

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
