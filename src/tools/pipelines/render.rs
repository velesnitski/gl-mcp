//! pipelines: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Rendering half of [`list_pipelines`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_pipelines(source: &str, pipelines: Vec<Value>) -> String {
    if pipelines.is_empty() {
        return "No pipelines found.".to_string();
    }

    let filter_note = if source.is_empty() {
        String::new()
    } else {
        format!(" (source={source})")
    };
    let mut lines = vec![format!(
        "**Found: {} pipelines**{filter_note}\n",
        pipelines.len()
    )];

    for p in &pipelines {
        let id = p["id"].as_u64().unwrap_or(0);
        let status = p["status"].as_str().unwrap_or("?");
        let ref_name = p["ref"].as_str().unwrap_or("?");
        let source = p["source"].as_str().unwrap_or("?");
        let created = p["created_at"].as_str().unwrap_or("?");
        let _web_url = p["web_url"].as_str().unwrap_or("");

        let status_icon = match status {
            "success" => "✅",
            "failed" => "❌",
            "running" => "🔄",
            "pending" => "⏳",
            "canceled" => "⛔",
            _ => "❓",
        };

        lines.push(format!(
            "- {status_icon} **#{id}** [{status}] ref: {ref_name} ({source}) — {created}"
        ));
    }

    lines.join("\n")
}

/// Render one pipeline variable, **default-deny** on the value.
///
/// Trigger variables routinely carry credentials next to harmless identifiers, so
/// a value is shown only when all three hold: the key is not secret-ish, it looks
/// like a plain identifier, and the value itself is short and boring. Everything
/// else shows the key with `<redacted>` — the key name alone is useful for
/// debugging and low-risk, the value is not.
pub(crate) fn render_variable(key: &str, value: &str) -> String {
    let k = key.to_ascii_uppercase();
    let secretish = SECRETISH.iter().any(|m| k.contains(m));
    let identifier_shaped = k.ends_with("_UUID")
        || k.ends_with("_ID")
        || k.ends_with("_TYPE")
        || k.ends_with("_ACTION")
        || k.ends_with("_REGION")
        || k.ends_with("_NAME")
        || k == "ENVIRONMENT"
        || k == "REGION"
        || k == "TIER";
    let value_is_boring = value.len() <= 80
        && !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'));

    if !secretish && identifier_shaped && value_is_boring {
        format!("- `{key}` = `{value}`")
    } else {
        format!("- `{key}` = `<redacted>`")
    }
}

/// Runner diagnosis for pending jobs. `None` runners means the list could not be read
/// (it needs Maintainer) — reported as unknown, never as "no runners".
pub(crate) fn render_runner_check(
    pending: &[(&str, Vec<String>)],
    runners: Option<&[Value]>,
) -> Vec<String> {
    use crate::tools::projects::{runner_facts, runner_verdict};
    let mut out = vec![
        String::new(),
        format!("## Pending jobs — runner check ({})", pending.len()),
    ];
    let Some(raw) = runners else {
        out.push("_Runner list unavailable (needs Maintainer on the project) — cannot tell queued from unrunnable._".into());
        return out;
    };
    let facts = runner_facts(raw);
    for (name, tags) in pending {
        let verdict = runner_verdict(&facts, tags);
        let icon = match verdict {
            crate::tools::projects::RunnerVerdict::Eligible => "⏳",
            crate::tools::projects::RunnerVerdict::Unknown => "❓",
            _ => "❌",
        };
        let tag_str = if tags.is_empty() {
            "untagged".to_string()
        } else {
            format!("tags `{}`", tags.join("`, `"))
        };
        out.push(format!(
            "- {icon} **{name}** ({tag_str}): {}",
            verdict.pending_note()
        ));
    }
    out
}

/// Schedule table with the states that stop a schedule from running called out.
///
/// A schedule runs as its owner; when the owner is blocked or deactivated, or the
/// schedule has no owner, it silently stops producing pipelines while still showing a
/// next-run time. That is the same "accepted, then never fires" shape as a bad ref.
pub(crate) fn render_schedules(project_id: &str, schedules: &[Value]) -> String {
    if schedules.is_empty() {
        return format!("No pipeline schedules on **{project_id}**.");
    }
    let mut lines = vec![
        format!(
            "**Pipeline schedules on {project_id}: {}**\n",
            schedules.len()
        ),
        "| ID | Description | Ref | Cron | Next run | Owner | State |".to_string(),
        "|----|-------------|-----|------|----------|-------|-------|".to_string(),
    ];
    for sc in schedules {
        let owner = &sc["owner"];
        let owner_name = owner["username"].as_str();
        let owner_state = owner["state"].as_str().unwrap_or("active");
        let state = match (
            sc["active"].as_bool().unwrap_or(false),
            owner_name,
            owner_state,
        ) {
            (false, _, _) => "inactive".to_string(),
            (true, None, _) => "⚠️ no owner — will not run".to_string(),
            (true, Some(_), "active") => "active".to_string(),
            (true, Some(_), other) => format!("⚠️ owner {other} — will not run"),
        };
        lines.push(format!(
            "| {} | {} | {} | `{}` {} | {} | {} | {state} |",
            sc["id"].as_u64().unwrap_or(0),
            sc["description"].as_str().unwrap_or(""),
            sc["ref"].as_str().unwrap_or("?"),
            sc["cron"].as_str().unwrap_or("?"),
            sc["cron_timezone"].as_str().unwrap_or("UTC"),
            sc["next_run_at"].as_str().unwrap_or("–"),
            owner_name.map_or("–".to_string(), |n| format!("@{n}")),
        ));
    }
    lines.join("\n")
}

/// Confirmation for a created pipeline. Variable keys only: a value may be a secret.
pub(crate) fn render_created_pipeline(
    project_id: &str,
    p: &Value,
    vars: &std::collections::BTreeMap<String, String>,
) -> String {
    let id = p["id"].as_u64().unwrap_or(0);
    let mut out = format!(
        "Pipeline **#{id}** created on **{project_id}** @ `{}` — status: {}",
        p["ref"].as_str().unwrap_or("?"),
        p["status"].as_str().unwrap_or("?"),
    );
    if !vars.is_empty() {
        let keys: Vec<&str> = vars.keys().map(String::as_str).collect();
        let _ = write!(
            out,
            "\nVariables: `{}` (values not shown)",
            keys.join("`, `")
        );
    }
    if let Some(url) = p["web_url"].as_str() {
        let _ = write!(out, "\nURL: {url}");
    }
    let _ = write!(
        out,
        "\n\n_Follow it with `get_pipeline` (pipeline_id {id}): a job that stays pending gets a runner check there._"
    );
    out
}

/// Rendering half of [`get_mr_pipelines`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_mr_pipelines(mr_iid: u64, pipelines: Vec<Value>) -> String {
    if pipelines.is_empty() {
        return format!("No pipelines found for MR !{mr_iid}.");
    }

    let mut lines = vec![format!(
        "**MR !{mr_iid} — {} pipelines**\n",
        pipelines.len()
    )];

    for p in &pipelines {
        let id = p["id"].as_u64().unwrap_or(0);
        let status = p["status"].as_str().unwrap_or("?");
        let ref_name = p["ref"].as_str().unwrap_or("?");
        let sha = p["sha"].as_str().unwrap_or("?");
        let sha_short = sha.get(..8).unwrap_or(sha);
        let created = p["created_at"].as_str().unwrap_or("?");

        let status_icon = match status {
            "success" => "✅",
            "failed" => "❌",
            "running" => "🔄",
            "pending" => "⏳",
            "canceled" => "⛔",
            _ => "❓",
        };

        lines.push(format!(
            "- {status_icon} **#{id}** [{status}] ref: {ref_name} sha: {sha_short} — {created}"
        ));
    }

    lines.join("\n")
}

/// Rendering half of [`get_ci_variables`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_ci_variables(variables: Vec<Value>) -> String {
    if variables.is_empty() {
        return "No CI/CD variables found.".to_string();
    }

    let mut lines = vec![format!("**CI/CD Variables: {}**\n", variables.len())];
    lines.push("| Key | Masked | Protected | Environment |".to_string());
    lines.push("|-----|--------|-----------|-------------|".to_string());

    for v in &variables {
        let key = v["key"].as_str().unwrap_or("?");
        let masked = if v["masked"].as_bool().unwrap_or(false) {
            "yes"
        } else {
            "no"
        };
        let protected = if v["protected"].as_bool().unwrap_or(false) {
            "yes"
        } else {
            "no"
        };
        let env_scope = v["environment_scope"].as_str().unwrap_or("*");

        lines.push(format!("| {key} | {masked} | {protected} | {env_scope} |"));
    }

    lines.join("\n")
}

/// CI Lint result as a short report: verdict, errors (they name the keys), warnings.
pub(crate) fn render_ci_lint(target: &str, l: &Value) -> String {
    let errors = crate::tools::projects::str_list(&l["errors"]);
    let warnings = crate::tools::projects::str_list(&l["warnings"]);
    let valid = l["valid"].as_bool() == Some(true) && errors.is_empty();
    let mut out = if valid {
        format!("**CI Lint — {target}:** valid ✅")
    } else {
        format!("**CI Lint — {target}:** ❌ {} error(s)", errors.len())
    };
    for e in &errors {
        let _ = write!(out, "\n- {e}");
    }
    for w in &warnings {
        let _ = write!(out, "\n- ⚠️ {w}");
    }
    if let Some(n) = l["includes"].as_array().map(Vec::len).filter(|n| *n > 0) {
        let _ = write!(out, "\n_{n} included file(s) resolved._");
    }
    if !valid
        && errors
            .iter()
            .any(|e| e.contains("should be a string or a nested array"))
    {
        out.push_str("\n_Hint: an unquoted script line containing `: ` (e.g. a `KEY: value` header) is read as a YAML mapping — quote the whole line._");
    }
    out
}

/// CI Lint verdict as lines appended to the zero-job reason.
pub(super) fn render_lint(lint: Option<&Value>) -> String {
    let Some(l) = lint else {
        return "\n_CI Lint unavailable for this commit._".into();
    };
    let errors = crate::tools::projects::str_list(&l["errors"]);
    let warnings = crate::tools::projects::str_list(&l["warnings"]);
    let mut out = String::new();
    if l["valid"].as_bool() == Some(true) && errors.is_empty() {
        out.push_str(
            "\n**CI Lint at this commit:** valid — the configuration itself is not the cause.",
        );
    } else if !errors.is_empty() {
        let _ = write!(
            out,
            "\n**CI Lint at this commit — {} error(s):**",
            errors.len()
        );
        for e in &errors {
            let _ = write!(out, "\n- {e}");
        }
    }
    for w in &warnings {
        let _ = write!(out, "\n- ⚠️ {w}");
    }
    out
}
