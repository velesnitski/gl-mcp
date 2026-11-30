//! Tool parameters: Spec Drift Audit (ADR 085).

#[allow(unused_imports)]
use super::*;

// ─── Spec Drift Audit ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuditSpecDriftParams {
    #[schemars(description = "Project ID or path to audit against the spec")]
    pub project_id: String,
    #[schemars(
        description = "The spec document as markdown/text (e.g. a knowledge-base app-spec article). Documented routes and version are extracted from it and cross-referenced against the codebase."
    )]
    pub spec: String,
    #[schemars(description = "Branch or tag to search in (default: default branch)")]
    pub ref_name: Option<String>,
    #[schemars(
        description = "Optional path(s) to the route-defining source for precise reverse-drift: a file, a comma-separated list of files, or a directory (every code file under it, recursively — e.g. 'routes/api' for a Laravel app). Without it, reverse-drift is search-harvested within documented namespaces."
    )]
    pub routes_file: Option<String>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateSpecAuditReportParams {
    #[schemars(description = "Project ID or path to audit against the spec")]
    pub project_id: String,
    #[schemars(
        description = "The spec document as markdown/text (e.g. a knowledge-base app-spec article). Documented routes and version are extracted from it and cross-referenced against the codebase."
    )]
    pub spec: String,
    #[schemars(description = "Branch or tag to search in (default: default branch)")]
    pub ref_name: Option<String>,
    #[schemars(
        description = "Optional route-defining source for precise reverse-drift: a file, comma-separated files, or a directory (recursive)."
    )]
    pub routes_file: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SpecAuditTarget {
    #[schemars(description = "Project ID or path for this platform")]
    pub project_id: String,
    #[schemars(description = "The spec document for this platform, as markdown/text")]
    pub spec: String,
    #[schemars(
        description = "Display label for the rollup (e.g. 'iOS'). Defaults to the project path."
    )]
    pub label: Option<String>,
    #[schemars(description = "Branch or tag to search in (default: default branch)")]
    pub ref_name: Option<String>,
    #[schemars(
        description = "Optional route-defining source for precise reverse-drift: a file, comma-separated files, or a directory (recursive)"
    )]
    pub routes_file: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SweepSpecAuditParams {
    #[schemars(
        description = "Platforms to audit. Each is audited independently (and concurrently); results roll up into one cross-platform table."
    )]
    pub targets: Vec<SpecAuditTarget>,
    #[schemars(description = "Return only the rollup table (no needs-attention / totals detail).")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateSweepReportParams {
    #[schemars(
        description = "Teams/platforms to audit. Each is audited independently (and concurrently); results roll up into one clickable cross-team HTML report."
    )]
    pub targets: Vec<SpecAuditTarget>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateMergeRequestParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID (the ! number)")]
    pub mr_iid: u64,
    #[schemars(description = "New title (optional)")]
    pub title: Option<String>,
    #[schemars(description = "New description / body in markdown (optional)")]
    pub description: Option<String>,
    #[schemars(description = "Comma-separated labels to set, replacing existing (optional)")]
    pub labels: Option<String>,
    #[schemars(description = "New target branch (optional)")]
    pub target_branch: Option<String>,
    #[schemars(
        description = "Assignee: username (leading @ optional) or numeric user id. Use 'none' to unassign. Unknown username errors (optional)"
    )]
    pub assignee: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateBranchParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "New branch name")]
    pub branch: String,
    #[schemars(description = "Source ref (branch/tag/SHA) to branch from (default: main)")]
    pub ref_name: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}
