//! repository: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Blob search within one project. Returns raw hits (empty on any error, so one
/// unreachable repo cannot abort a group sweep).
pub(super) async fn search_project_blobs(
    client: &GitLabClient,
    project: &str,
    query: &str,
    ref_name: &str,
    per_page: u32,
) -> Vec<Value> {
    let encoded = urlencoding::encode(project);
    let owned = blob_search_params(query, ref_name, per_page);
    let params: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
    client
        .get::<Vec<Value>>(&format!("/projects/{encoded}/search"), &params)
        .await
        .or_default_logged()
}

/// Search code across every project in a group.
///
/// Deliberately a per-project fan-out rather than GitLab's `/groups/:id/search`:
/// group-level *blob* search requires advanced search (Elasticsearch), and on an
/// instance without it the endpoint answers with an empty list — indistinguishable
/// from "no matches". A confident empty on an unsupported query is the worst
/// possible answer for a rename or leak sweep, so this walks the projects instead,
/// which works on every instance.
#[allow(clippy::too_many_arguments)]
pub(super) async fn search_code_group(
    client: &GitLabClient,
    group_path: &str,
    query: &str,
    ref_name: &str,
    per_page: u32,
    offset: usize,
    full_sweep: bool,
) -> Result<(String, usize)> {
    let encoded = urlencoding::encode(group_path);
    let projects: Vec<Value> = client
        .get_all_pages(
            &format!("/groups/{encoded}/projects"),
            &[
                ("include_subgroups", "true"),
                ("archived", "false"),
                ("order_by", "last_activity_at"),
                ("sort", "desc"),
            ],
            3,
        )
        .await?;

    if projects.is_empty() {
        return Ok((
            format!("No (non-archived) projects found in group `{group_path}`."),
            0,
        ));
    }

    let total_repos = projects.len();
    let window = if full_sweep {
        SEARCH_FULL_CEILING
    } else {
        SEARCH_MAX_REPOS
    };
    let scanned: Vec<&Value> = projects.iter().skip(offset).take(window).collect();
    let scanned_count = scanned.len();
    if scanned_count == 0 {
        return Ok((
            format!(
                "`offset={offset}` is past the end of `{group_path}`, which has {total_repos} repos. Nothing was searched."
            ),
            0,
        ));
    }

    // (repo path, hits) for repos with at least one match.
    let mut hits: Vec<(String, Vec<Value>)> = Vec::new();
    for chunk in scanned.chunks(SEARCH_CONCURRENCY) {
        let futs = chunk.iter().map(|p| async move {
            let path = p["path_with_namespace"].as_str().unwrap_or("?").to_string();
            let found = search_project_blobs(client, &path, query, ref_name, per_page).await;
            (path, found)
        });
        for (path, found) in futures::future::join_all(futs).await {
            if !found.is_empty() {
                hits.push((path, found));
            }
        }
    }

    let match_count: usize = hits.iter().map(|(_, v)| v.len()).sum();
    // "0 matches in 0 of 104 repos searched" read as "0 repos searched". The
    // two counts answer different questions and are stated apart: how many
    // repos were searched is the scope of the claim, how many held a match is
    // the finding (ADR 059).
    let mut lines = vec![format!(
        "**Search '{query}' across `{group_path}`: {scanned_count} repos searched, {match_count} match(es) in {} repo(s)**\n",
        hits.len()
    )];
    if let Some(note) = sweep_note(offset, scanned_count, total_repos, full_sweep) {
        lines.push(note);
    }
    if hits.is_empty() {
        lines.push(format!("No matches in the {scanned_count} repos searched."));
        return Ok((lines.join("\n"), 0));
    }

    hits.sort_by_key(|x| std::cmp::Reverse(x.1.len()));
    for (path, found) in &hits {
        lines.push(format!("### {path} ({} matches)", found.len()));
        for r in found.iter().take(10) {
            let file = r["path"].as_str().unwrap_or("?");
            let startline = r["startline"].as_u64().unwrap_or(0);
            lines.push(format!("- `{file}:{startline}`"));
        }
        if found.len() > 10 {
            lines.push(format!("- _…{} more in this repo_", found.len() - 10));
        }
        lines.push(String::new());
    }

    Ok((lines.join("\n"), match_count))
}

/// Search code, and refuse to let a regex-shaped query report a false absence.
///
/// The query is first run exactly as given — a literal query that works is never
/// second-guessed, since `a|b` may legitimately be the text being searched for. Only
/// when it returns **nothing** and looks like alternation is it split, each
/// alternative searched separately, and the substitution stated plainly in the
/// output. Silence is the one answer this tool must never give by accident.
#[allow(clippy::too_many_arguments)]
pub async fn search_code(
    client: &GitLabClient,
    project_id: &str,
    group_path: &str,
    query: &str,
    ref_name: &str,
    per_page: u32,
    offset: usize,
    full_sweep: bool,
) -> Result<String> {
    let (out, count) = search_code_once(
        client, project_id, group_path, query, ref_name, per_page, offset, full_sweep,
    )
    .await?;
    if count > 0 || !looks_like_alternation(query) {
        return Ok(out);
    }

    let terms: Vec<&str> = query
        .split('|')
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    let mut parts = vec![
        format!(
            "**`{query}` matched literally: 0 results — this is _not_ evidence of absence.**\n"
        ),
        format!(
            "GitLab search does not support regex alternation, so `|` was searched as a character. \
Re-ran the {} alternatives separately:\n",
            terms.len()
        ),
    ];
    let mut total = 0usize;
    for t in &terms {
        let (o, c) = search_code_once(
            client, project_id, group_path, t, ref_name, per_page, offset, full_sweep,
        )
        .await?;
        total += c;
        parts.push(format!("---\n\n### Alternative `{t}` — {c} match(es)\n"));
        parts.push(o);
    }
    parts.insert(
        2,
        format!(
            "**Combined: {total} match(es) across {} alternatives.**\n",
            terms.len()
        ),
    );
    Ok(parts.join("\n"))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn search_code_once(
    client: &GitLabClient,
    project_id: &str,
    group_path: &str,
    query: &str,
    ref_name: &str,
    per_page: u32,
    offset: usize,
    full_sweep: bool,
) -> Result<(String, usize)> {
    if !group_path.is_empty() {
        return search_code_group(
            client, group_path, query, ref_name, per_page, offset, full_sweep,
        )
        .await;
    }

    let results: Vec<Value> =
        search_project_blobs(client, project_id, query, ref_name, per_page).await;

    if results.is_empty() {
        return Ok((format!("No results for '{query}' in {project_id}."), 0));
    }

    let lines = [render_search_hits(query, project_id, &results)];

    let n = results.len();
    Ok((lines.join("\n"), n))
}

/// Get project language breakdown.
pub async fn get_languages(client: &GitLabClient, project_id: &str) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let langs: Value = client
        .get(&format!("/projects/{encoded}/languages"), &[])
        .await?;

    let obj = langs
        .as_object()
        .ok_or(Error::Other("Invalid response".into()))?;
    if obj.is_empty() {
        return Ok(format!("No language data for {project_id}."));
    }

    // Sort by percentage descending
    let mut entries: Vec<(&String, f64)> = obj
        .iter()
        .filter_map(|(k, v)| v.as_f64().map(|pct| (k, pct)))
        .collect();
    entries.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut lines = vec![format!("**{project_id} — Languages**\n")];
    for (lang, pct) in &entries {
        let bar_len = (*pct / 5.0) as usize; // 20 chars = 100%
        let bar: String = "█".repeat(bar_len);
        lines.push(format!("{:>12} {:5.1}% {}", lang, pct, bar));
    }

    Ok(lines.join("\n"))
}

/// Get repository tree (directory listing).
pub async fn get_tree(
    client: &GitLabClient,
    project_id: &str,
    path: &str,
    ref_name: &str,
    recursive: bool,
    per_page: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let per_page_str = per_page.to_string();
    let recursive_str = if recursive { "true" } else { "false" };

    let mut params: Vec<(&str, &str)> =
        vec![("per_page", &per_page_str), ("recursive", recursive_str)];
    if !path.is_empty() {
        params.push(("path", path));
    }
    if !ref_name.is_empty() {
        params.push(("ref", ref_name));
    }

    let entries: Vec<Value> = client
        .get(&format!("/projects/{encoded}/repository/tree"), &params)
        .await?;

    Ok(render_get_tree(
        project_id, path, recursive, per_page, entries,
    ))
}

/// Compare two branches/tags/commits.
pub async fn compare_branches(
    client: &GitLabClient,
    project_id: &str,
    from: &str,
    to: &str,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let data: Value = client
        .get(
            &format!("/projects/{encoded}/repository/compare"),
            &[("from", from), ("to", to)],
        )
        .await?;

    Ok(render_compare_branches(project_id, from, to, data))
}

/// List tags for a project.
pub async fn list_tags(
    client: &GitLabClient,
    project_id: &str,
    search: &str,
    per_page: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let per_page_str = per_page.to_string();

    let mut params: Vec<(&str, &str)> = vec![
        ("per_page", &per_page_str),
        ("order_by", "updated"),
        ("sort", "desc"),
    ];
    if !search.is_empty() {
        params.push(("search", search));
    }

    let tags: Vec<Value> = client
        .get(&format!("/projects/{encoded}/repository/tags"), &params)
        .await?;

    Ok(render_list_tags(tags))
}

/// Get MR approvals info.
pub async fn get_mr_approvals(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let data: Value = client
        .get(
            &format!("/projects/{encoded}/merge_requests/{mr_iid}/approvals"),
            &[],
        )
        .await?;

    Ok(render_get_mr_approvals(mr_iid, data))
}

/// Create or update a file in a GitLab repository.
/// Always creates a new branch — never writes to main/master directly.
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn update_file(
    client: &GitLabClient,
    project_id: &str,
    file_path: &str,
    content: &str,
    branch: &str,
    commit_message: &str,
    source_branch: &str,
    create_mr: bool,
) -> Result<String> {
    let encoded_project = urlencoding::encode(project_id);
    let encoded_file = urlencoding::encode(file_path);

    let from_branch = if source_branch.is_empty() {
        "main"
    } else {
        source_branch
    };

    // Is this an *empty* repo — no commits, so no default branch yet? Such a repo
    // can't be written the normal way: there is no `main` to branch a feature off,
    // and `start_branch=main` is rejected because main doesn't exist. The first
    // commit MUST create the default branch. Detect it via the project's
    // `default_branch` (null/absent ⇒ empty).
    let project: Value = client
        .get(&format!("/projects/{encoded_project}"), &[])
        .await
        .unwrap_or(Value::Null);
    let empty_repo = project.is_object()
        && project["default_branch"]
            .as_str()
            .map(|s| s.is_empty())
            .unwrap_or(true); // null default_branch ⇒ empty

    // Safety: never write to main/master/develop directly — EXCEPT when the repo
    // is empty, where creating the default branch (usually `main`) is the only way
    // to initialize it. The guard's premise (a feature branch already exists to
    // protect main from) is false for an uninitialized repo.
    let protected = ["main", "master", "develop", "release", "production"];
    if !empty_repo && protected.iter().any(|p| branch.eq_ignore_ascii_case(p)) {
        return Err(Error::UserInput(format!(
            "Cannot write directly to protected branch '{branch}'. Use a feature branch."
        )));
    }

    if empty_repo {
        // First commit into an empty repo: create the default branch (`from_branch`,
        // normally `main`) directly. No `start_branch` (there is no base), and no MR
        // (there is nothing to merge against — this IS the base).
        let payload = serde_json::json!({
            "branch": from_branch,
            "commit_message": commit_message,
            "actions": [{ "action": "create", "file_path": file_path, "content": content }]
        });
        let result: Value = client
            .post(
                &format!("/projects/{encoded_project}/repository/commits"),
                &payload,
            )
            .await?;
        let sha = result["id"].as_str().unwrap_or("?");
        let short_sha = sha.get(..8).unwrap_or(sha);
        let web_url = result["web_url"].as_str().unwrap_or("");

        let mut lines = vec![
            format!(
                "**Initialized empty repo** — created `{file_path}` on new default branch `{from_branch}`"
            ),
            format!("**Commit:** `{short_sha}` — {commit_message}"),
        ];
        if !web_url.is_empty() {
            lines.push(format!("**URL:** {web_url}"));
        }
        if create_mr {
            lines.push(
                "**Note:** MR skipped — the repo was empty, so this first commit created the \
                 default branch itself; there is no base branch to open a merge request against."
                    .to_string(),
            );
        }
        return Ok(lines.join("\n"));
    }

    // Does the target branch already exist? If so we commit straight onto it
    // (passing start_branch then makes GitLab reject with "branch already
    // exists" — which is why stacking multiple files onto one branch failed).
    let branch_exists = client
        .get::<Value>(
            &format!(
                "/projects/{encoded_project}/repository/branches/{}",
                urlencoding::encode(branch)
            ),
            &[],
        )
        .await
        .is_ok();

    // Check create vs update against the branch we're committing to — a file
    // added earlier on this branch won't exist on `from_branch` yet.
    let check_ref = if branch_exists { branch } else { from_branch };
    let action = {
        let check = client
            .get::<Value>(
                &format!("/projects/{encoded_project}/repository/files/{encoded_file}"),
                &[("ref", check_ref)],
            )
            .await;
        if check.is_ok() { "update" } else { "create" }
    };

    // Commit via the commits API. start_branch only when creating the branch.
    let mut payload = serde_json::json!({
        "branch": branch,
        "commit_message": commit_message,
        "actions": [{
            "action": action,
            "file_path": file_path,
            "content": content,
        }]
    });
    if !branch_exists {
        payload["start_branch"] = serde_json::json!(from_branch);
    }

    let result: Value = client
        .post(
            &format!("/projects/{encoded_project}/repository/commits"),
            &payload,
        )
        .await?;

    let sha = result["id"].as_str().unwrap_or("?");
    let short_sha = sha.get(..8).unwrap_or(sha);
    let web_url = result["web_url"].as_str().unwrap_or("");

    let mut lines = vec![
        format!("**{action}d** `{file_path}` on branch `{branch}`"),
        format!("**Commit:** `{short_sha}` — {commit_message}"),
    ];

    if !web_url.is_empty() {
        lines.push(format!("**URL:** {web_url}"));
    }

    if create_mr {
        let (mut title, description) = split_commit_message(commit_message);
        if title.is_empty() {
            title = format!("Update {file_path}");
        }

        let mut mr_payload = serde_json::json!({
            "source_branch": branch,
            "target_branch": from_branch,
            "title": title,
            "remove_source_branch": true,
        });
        if let Some(desc) = description {
            mr_payload["description"] = serde_json::json!(desc);
        }

        match client
            .post::<Value>(
                &format!("/projects/{encoded_project}/merge_requests"),
                &mr_payload,
            )
            .await
        {
            Ok(mr) => {
                let mr_iid = mr["iid"].as_u64().unwrap_or(0);
                let mr_url = mr["web_url"].as_str().unwrap_or("");
                lines.push(format!("**MR:** !{mr_iid} — {mr_url}"));
            }
            Err(e) => {
                lines.push(format!("**MR creation failed:** {e}"));
            }
        }
    }

    Ok(lines.join("\n"))
}

/// Several file changes in ONE commit on a feature branch (never a protected
/// branch), with an optional MR. Create vs update is decided per file against the
/// branch being committed to. When `.gitlab-ci.yml` is among the files, the new
/// branch's CI configuration is linted, so a broken pipeline shows up here rather
/// than as a failed pipeline after the merge.
pub async fn commit_files(
    client: &GitLabClient,
    project_id: &str,
    branch: &str,
    commit_message: &str,
    files: &[(String, Option<String>, bool)],
    source_branch: &str,
    create_mr: bool,
) -> Result<String> {
    const MAX_FILES: usize = 100;
    if files.is_empty() {
        return Err(Error::user_input("files is empty: nothing to commit."));
    }
    if files.len() > MAX_FILES {
        return Err(Error::user_input(format!(
            "{} files in one commit; the limit is {MAX_FILES}.",
            files.len()
        )));
    }
    let mut seen = std::collections::BTreeSet::new();
    for (path, content, delete) in files {
        if !seen.insert(path.as_str()) {
            return Err(Error::user_input(format!("`{path}` is listed twice.")));
        }
        if content.is_none() && !delete {
            return Err(Error::user_input(format!(
                "`{path}` has no content (set delete: true to remove it)."
            )));
        }
    }
    let protected = ["main", "master", "develop", "release", "production"];
    if protected.iter().any(|p| branch.eq_ignore_ascii_case(p)) {
        return Err(Error::user_input(format!(
            "Cannot write directly to protected branch '{branch}'. Use a feature branch."
        )));
    }
    let enc = urlencoding::encode(project_id);
    let from_branch = if source_branch.is_empty() {
        "main"
    } else {
        source_branch
    };
    let branch_exists = client
        .get::<Value>(
            &format!(
                "/projects/{enc}/repository/branches/{}",
                urlencoding::encode(branch)
            ),
            &[],
        )
        .await
        .is_ok();
    let check_ref = if branch_exists { branch } else { from_branch };

    let mut actions = Vec::new();
    let mut summary = Vec::new();
    for (path, content, delete) in files {
        let exists = client
            .get::<Value>(
                &format!(
                    "/projects/{enc}/repository/files/{}",
                    urlencoding::encode(path)
                ),
                &[("ref", check_ref)],
            )
            .await
            .is_ok();
        let action = match (*delete, exists) {
            (true, true) => "delete",
            (true, false) => {
                return Err(Error::user_input(format!(
                    "`{path}` does not exist on `{check_ref}`: nothing to delete."
                )));
            }
            (false, true) => "update",
            (false, false) => "create",
        };
        let mut a = serde_json::json!({ "action": action, "file_path": path });
        if let Some(c) = content.as_ref().filter(|_| !delete) {
            a["content"] = serde_json::json!(c);
        }
        actions.push(a);
        summary.push(format!("- {action} `{path}`"));
    }

    let mut payload = serde_json::json!({
        "branch": branch,
        "commit_message": commit_message,
        "actions": actions,
    });
    if !branch_exists {
        payload["start_branch"] = serde_json::json!(from_branch);
    }
    let result: Value = client
        .post(&format!("/projects/{enc}/repository/commits"), &payload)
        .await?;
    let sha = result["id"].as_str().unwrap_or("?");
    let short_sha = sha.get(..8).unwrap_or(sha);

    let origin = if branch_exists {
        String::new()
    } else {
        format!(" (new, from `{from_branch}`)")
    };
    let mut lines = vec![
        format!(
            "**Committed {} file{}** on branch `{branch}`{origin}",
            files.len(),
            if files.len() == 1 { "" } else { "s" },
        ),
        format!(
            "**Commit:** `{short_sha}` — {}",
            commit_message.lines().next().unwrap_or("")
        ),
    ];
    lines.extend(summary);
    if let Some(url) = result["web_url"].as_str() {
        lines.push(format!("**URL:** {url}"));
    }

    if files.iter().any(|(p, _, d)| p == ".gitlab-ci.yml" && !d) {
        let lint: Result<Value> = client
            .get(
                &format!("/projects/{enc}/ci/lint"),
                &[("content_ref", branch)],
            )
            .await;
        lines.push(match lint {
            Ok(l) => crate::tools::pipelines::render_ci_lint(&format!("`{branch}`"), &l),
            Err(e) => format!("**CI Lint:** unavailable ({e})"),
        });
    }

    if create_mr {
        let (mut title, description) = split_commit_message(commit_message);
        if title.is_empty() {
            title = format!("Update {} files", files.len());
        }
        let mut mr_payload = serde_json::json!({
            "source_branch": branch,
            "target_branch": from_branch,
            "title": title,
            "remove_source_branch": true,
        });
        if let Some(desc) = description {
            mr_payload["description"] = serde_json::json!(desc);
        }
        match client
            .post::<Value>(&format!("/projects/{enc}/merge_requests"), &mr_payload)
            .await
        {
            Ok(mr) => lines.push(format!(
                "**MR:** !{} — {}",
                mr["iid"].as_u64().unwrap_or(0),
                mr["web_url"].as_str().unwrap_or("")
            )),
            Err(e) => lines.push(format!("**MR creation failed:** {e}")),
        }
    }
    Ok(lines.join("\n"))
}

/// List project environments (deployments).
pub async fn list_environments(
    client: &GitLabClient,
    project_id: &str,
    per_page: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let per_page_str = per_page.to_string();

    let envs: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/environments"),
            &[("per_page", &per_page_str)],
        )
        .await?;

    if envs.is_empty() {
        return Ok(format!("No environments found for {project_id}."));
    }

    // `last_deployment` is NOT part of the environments LIST payload — only the
    // single-environment endpoint carries it. Reading it off the list made every
    // row report "no deployments", including live environments with a URL, so
    // the tool's own promise of deploy info was never kept. Resolve it from the
    // deployments feed instead: one extra request for the whole project rather
    // than one per environment (ADR 045).
    let mut latest: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    let deployments: std::result::Result<Vec<Value>, _> = client
        .get(
            &format!("/projects/{encoded}/deployments"),
            &[
                ("order_by", "created_at"),
                ("sort", "desc"),
                ("per_page", "100"),
            ],
        )
        .await;
    if let Ok(list) = deployments {
        for d in list {
            if let Some(env_name) = d["environment"]["name"].as_str() {
                // Feed is newest-first, so the first sighting per environment wins.
                latest.entry(env_name.to_string()).or_insert(d);
            }
        }
    }

    let mut lines = vec![format!("**{project_id} — {} environments**\n", envs.len())];

    for env in &envs {
        let name = env["name"].as_str().unwrap_or("?");
        let state = env["state"].as_str().unwrap_or("?");
        let url = env["external_url"].as_str().unwrap_or("");

        // Prefer the list payload if a future GitLab does include it; else the
        // deployments feed we just resolved.
        let fallback = Value::Null;
        let deploy = if env["last_deployment"].is_null() {
            latest.get(name).unwrap_or(&fallback)
        } else {
            &env["last_deployment"]
        };
        let deploy_info = if deploy.is_null() {
            "no deployments".to_string()
        } else {
            let sha = deploy["sha"].as_str().unwrap_or("?");
            let short_sha = sha.get(..8).unwrap_or(sha);
            let ref_name = deploy["ref"].as_str().unwrap_or("?");
            let status = deploy["status"].as_str().unwrap_or("?");
            let created = deploy["created_at"].as_str().unwrap_or("?");
            let date_short = created.get(..16).unwrap_or(created);
            let deployer = deploy["user"]["username"].as_str().unwrap_or("?");
            format!("`{short_sha}` on `{ref_name}` [{status}] by @{deployer} ({date_short})")
        };

        let url_str = if url.is_empty() {
            String::new()
        } else {
            format!(" — {url}")
        };
        lines.push(format!("- **{name}** [{state}]{url_str}"));
        lines.push(format!("  Last deploy: {deploy_info}"));
    }

    Ok(lines.join("\n"))
}

/// Get project contributor stats (all-time).
pub async fn get_contributors(client: &GitLabClient, project_id: &str) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let contributors: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/repository/contributors"),
            &[("order_by", "commits"), ("sort", "desc")],
        )
        .await?;

    Ok(render_get_contributors(project_id, contributors))
}

/// Get project-level MR approval rules.
pub async fn get_approval_rules(client: &GitLabClient, project_id: &str) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let rules: Vec<Value> = client
        .get(&format!("/projects/{encoded}/approval_rules"), &[])
        .await?;

    Ok(render_get_approval_rules(project_id, rules))
}
