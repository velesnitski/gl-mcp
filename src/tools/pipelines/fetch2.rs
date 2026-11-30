//! pipelines: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// List pipelines for a merge request.
pub async fn get_mr_pipelines(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
) -> Result<String> {
    let path = format!(
        "/projects/{}/merge_requests/{}/pipelines",
        urlencoding::encode(project_id),
        mr_iid
    );

    let pipelines: Vec<Value> = client.get(&path, &[]).await?;

    Ok(render_get_mr_pipelines(mr_iid, pipelines))
}

/// Retry a pipeline.
pub async fn retry_pipeline(
    client: &GitLabClient,
    project_id: &str,
    pipeline_id: u64,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let p: serde_json::Value = client
        .post(
            &format!("/projects/{encoded}/pipelines/{pipeline_id}/retry"),
            &serde_json::json!({}),
        )
        .await?;

    let status = p["status"].as_str().unwrap_or("?");
    let web_url = p["web_url"].as_str().unwrap_or("");
    Ok(format!(
        "Pipeline #{pipeline_id} retried. **Status:** {status}\n**URL:** {web_url}"
    ))
}

/// Cancel a pipeline.
pub async fn cancel_pipeline(
    client: &GitLabClient,
    project_id: &str,
    pipeline_id: u64,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let p: serde_json::Value = client
        .post(
            &format!("/projects/{encoded}/pipelines/{pipeline_id}/cancel"),
            &serde_json::json!({}),
        )
        .await?;

    let status = p["status"].as_str().unwrap_or("?");
    Ok(format!(
        "Pipeline #{pipeline_id} canceled. **Status:** {status}"
    ))
}

/// Create a new CI/CD variable for a project. NEVER echoes the value back.
#[allow(clippy::too_many_arguments)]
pub async fn set_ci_variable(
    client: &GitLabClient,
    project_id: &str,
    key: &str,
    value: &str,
    protected: bool,
    masked: bool,
    environment_scope: &str,
    variable_type: &str,
) -> Result<String> {
    let valid_types = ["env_var", "file"];
    if !valid_types.contains(&variable_type) {
        return Err(Error::user_input(format!(
            "Invalid variable_type '{variable_type}'. Use 'env_var' or 'file'."
        )));
    }

    let path = format!("/projects/{}/variables", urlencoding::encode(project_id));

    let body = serde_json::json!({
        "key": key,
        "value": value,
        "protected": protected,
        "masked": masked,
        "environment_scope": environment_scope,
        "variable_type": variable_type,
    });

    let _: Value = client.post(&path, &body).await?;

    Ok(format!(
        "CI variable `{key}` set on **{project_id}** (masked: {masked}, protected: {protected}, scope: {environment_scope}, type: {variable_type}). Value not shown."
    ))
}

/// Update an existing CI/CD variable. NEVER echoes the value back.
#[allow(clippy::too_many_arguments)]
pub async fn update_ci_variable(
    client: &GitLabClient,
    project_id: &str,
    key: &str,
    value: &str,
    protected: Option<bool>,
    masked: Option<bool>,
    environment_scope: Option<&str>,
    variable_type: Option<&str>,
) -> Result<String> {
    if let Some(vt) = variable_type {
        let valid_types = ["env_var", "file"];
        if !valid_types.contains(&vt) {
            return Err(Error::user_input(format!(
                "Invalid variable_type '{vt}'. Use 'env_var' or 'file'."
            )));
        }
    }

    let path = format!(
        "/projects/{}/variables/{}",
        urlencoding::encode(project_id),
        urlencoding::encode(key)
    );

    let mut body = serde_json::json!({ "value": value });
    if let Some(p) = protected {
        body["protected"] = serde_json::json!(p);
    }
    if let Some(m) = masked {
        body["masked"] = serde_json::json!(m);
    }
    if let Some(env) = environment_scope {
        body["environment_scope"] = serde_json::json!(env);
    }
    if let Some(vt) = variable_type {
        body["variable_type"] = serde_json::json!(vt);
    }

    let _: Value = client.put(&path, &body).await?;

    Ok(format!(
        "CI variable `{key}` updated on **{project_id}**. Value not shown."
    ))
}

/// Delete a CI/CD variable.
pub async fn delete_ci_variable(
    client: &GitLabClient,
    project_id: &str,
    key: &str,
) -> Result<String> {
    let path = format!(
        "/projects/{}/variables/{}",
        urlencoding::encode(project_id),
        urlencoding::encode(key)
    );

    client.delete(&path).await?;

    Ok(format!(
        "CI variable `{key}` deleted from **{project_id}**."
    ))
}

/// Get CI/CD variables for a project (keys and metadata only, never values).
pub async fn get_ci_variables(client: &GitLabClient, project_id: &str) -> Result<String> {
    let path = format!("/projects/{}/variables", urlencoding::encode(project_id));

    let variables: Vec<Value> = client.get(&path, &[("per_page", "100")]).await?;

    Ok(render_get_ci_variables(variables))
}

/// Why a pipeline failed without creating any job. GraphQL `failureReason` names the
/// category; for a configuration error REST's `yaml_errors` is often empty, so CI
/// Lint is run against the pipeline's own commit to name the offending keys.
/// Best effort: a failed lookup is reported in the output, never fails the tool.
pub(super) async fn zero_job_reason(client: &GitLabClient, encoded: &str, p: &Value) -> String {
    const Q: &str = "query($path: ID!, $iid: ID!) { project(fullPath: $path) { pipeline(iid: $iid) { failureReason } } }";
    let reason = async {
        let project: Value = client.get(&format!("/projects/{encoded}"), &[]).await?;
        let path = project["path_with_namespace"].as_str().unwrap_or_default();
        let iid = p["iid"].as_u64().unwrap_or_default().to_string();
        let data = client
            .graphql(Q, serde_json::json!({ "path": path, "iid": iid }))
            .await?;
        Ok::<_, crate::error::Error>(
            data["project"]["pipeline"]["failureReason"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )
    }
    .await;
    let mut out = match &reason {
        Ok(r) if !r.is_empty() => format!("**Failure reason (no jobs were created):** {r}"),
        Ok(_) => "**Failed with no jobs and no recorded reason.**".to_string(),
        Err(e) => format!("**Failed with no jobs;** reason lookup failed: {e}"),
    };
    // Lint when the reason is configuration, or unknown. Skipped for causes that
    // have nothing to do with the file (a blocked user, a missing permission).
    let lint_worthy = match &reason {
        Ok(r) => r.is_empty() || r.to_lowercase().contains("config"),
        Err(_) => true,
    };
    if let (true, Some(sha)) = (lint_worthy, p["sha"].as_str()) {
        let lint: Result<Value> = client
            .get(
                &format!("/projects/{encoded}/ci/lint"),
                &[("content_ref", sha)],
            )
            .await;
        out.push_str(&render_lint(lint.ok().as_ref()));
    }
    out
}

/// Lint a project's CI configuration: a committed ref, or YAML not yet committed.
pub async fn lint_ci_config(
    client: &GitLabClient,
    project_id: &str,
    ref_name: Option<&str>,
    content: Option<&str>,
) -> Result<String> {
    let enc = urlencoding::encode(project_id);
    if let Some(yaml) = content.filter(|c| !c.trim().is_empty()) {
        let l: Value = client
            .post(
                &format!("/projects/{enc}/ci/lint"),
                &serde_json::json!({ "content": yaml, "dry_run": false }),
            )
            .await?;
        return Ok(render_ci_lint("the given YAML", &l));
    }
    let r = match ref_name.filter(|r| !r.is_empty()) {
        Some(r) => r.to_string(),
        None => {
            let p: Value = client.get(&format!("/projects/{enc}"), &[]).await?;
            p["default_branch"].as_str().unwrap_or("main").to_string()
        }
    };
    let l: Value = client
        .get(
            &format!("/projects/{enc}/ci/lint"),
            &[("content_ref", r.as_str())],
        )
        .await?;
    Ok(render_ci_lint(&format!("`{r}`"), &l))
}
