//! merge_requests: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Extract the project path (e.g. `group/subgroup/project`) from an MR JSON object.
///
/// Prefers `web_url` (always present, format is stable) over `references.full`
/// which uses a `group/project!iid` notation that silently corrupts on malformed
/// input. Returns `None` if the URL cannot be parsed or does not look like an MR URL.
pub(super) fn mr_project_path(mr: &Value) -> Option<String> {
    let url = mr["web_url"].as_str()?;
    let parsed = url::Url::parse(url).ok()?;
    let path = parsed.path();
    // Path format: /group/subgroup/project/-/merge_requests/42
    // GitHub: /owner/repo/pull/42
    let idx = path
        .find("/-/merge_requests/")
        .or_else(|| path.rfind("/pull/"))?;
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
pub(super) fn mr_reference(mr: &Value, iid: u64) -> String {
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
pub(super) fn assignee_display(mr: &Value) -> String {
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

/// Smart MR title from branch name: "feature/PROJ-123-add-oauth" → "PROJ-123: Add OAuth"
pub(super) fn title_from_branch(branch: &str) -> String {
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
