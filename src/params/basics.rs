//! Tool parameters: Projects, Issues, Merge Requests, Pipelines (ADR 085).

#[allow(unused_imports)]
use super::*;

// ─── Projects ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListProjectsParams {
    #[schemars(description = "Search query to filter projects")]
    pub search: Option<String>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetProjectParams {
    #[schemars(description = "Project ID or URL-encoded path (e.g., 'my-group/my-project')")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListMembersParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListGroupProjectsParams {
    #[schemars(description = "Group path (e.g., 'example-org/software')")]
    pub group_path: String,
    #[schemars(
        description = "Max results to return — paginated across pages (default: 200, hard ceiling 2000)"
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListBranchesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Search branch name")]
    pub search: Option<String>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetStaleBranchesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Days of inactivity to consider stale (default: 30)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub inactive_days: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteBranchParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Branch name to delete")]
    pub branch: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetUserParams {
    #[schemars(description = "GitLab username (e.g., 'john.doe')")]
    pub username: Option<String>,
    #[schemars(description = "GitLab user ID (numeric)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub user_id: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Issues ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchIssuesParams {
    #[schemars(description = "Project ID or path (empty = search all projects)")]
    pub project_id: Option<String>,
    #[schemars(
        description = "Group ID or path to search issues within a group (e.g., 'my-org/backend')"
    )]
    pub group_id: Option<String>,
    #[schemars(description = "Search text in title/description")]
    pub search: Option<String>,
    #[schemars(description = "Filter by state: opened, closed, all (default: opened)")]
    pub state: Option<String>,
    #[schemars(description = "Comma-separated label names")]
    pub labels: Option<String>,
    #[schemars(description = "Filter by assignee username")]
    pub assignee: Option<String>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetIssueParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Issue IID (the # number)")]
    pub issue_iid: u64,
    #[schemars(description = "Include comments (default: true)")]
    pub include_notes: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateIssueParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Issue title")]
    pub title: String,
    #[schemars(description = "Issue description (markdown)")]
    pub description: Option<String>,
    #[schemars(description = "Comma-separated label names")]
    pub labels: Option<String>,
    #[schemars(description = "Assignee username")]
    pub assignee: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateIssueParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Issue IID")]
    pub issue_iid: u64,
    #[schemars(description = "New title (empty = keep)")]
    pub title: Option<String>,
    #[schemars(description = "New description (empty = keep)")]
    pub description: Option<String>,
    #[schemars(description = "New state: close or reopen")]
    pub state_event: Option<String>,
    #[schemars(description = "New labels (comma-separated, replaces existing)")]
    pub labels: Option<String>,
    #[schemars(description = "Assignee username (empty = unassign)")]
    pub assignee: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddNoteParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Issue or MR IID")]
    pub iid: u64,
    #[schemars(description = "Note type: 'issue' or 'mr' (default: 'issue')")]
    pub note_type: Option<String>,
    #[schemars(description = "Comment text (markdown)")]
    pub body: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Merge Requests ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListMergeRequestsParams {
    #[schemars(description = "Project ID or path (empty = all projects)")]
    pub project_id: Option<String>,
    #[schemars(
        description = "Group path to list MRs across all group projects (e.g., 'my-org/backend')"
    )]
    pub group_id: Option<String>,
    #[schemars(description = "Filter by state: opened, closed, merged, all (default: opened)")]
    pub state: Option<String>,
    #[schemars(description = "Filter by author username")]
    pub author: Option<String>,
    #[schemars(description = "Scope: assigned_to_me, created_by_me, all (default: all)")]
    pub scope: Option<String>,
    #[schemars(description = "Only MRs created after this date (ISO, e.g., '2026-03-01')")]
    pub created_after: Option<String>,
    #[schemars(
        description = "Only MRs created before this date (ISO). Use to find stale/old MRs."
    )]
    pub opened_before: Option<String>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(
        description = "Return compact one-line-per-MR summary (~5x smaller). Use first to scan, then get_merge_request to drill in."
    )]
    pub summary_only: Option<bool>,
    #[schemars(
        description = "Include MR descriptions in output (useful for parsing ticket IDs or context). Adds ~1KB per MR."
    )]
    pub include_descriptions: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateMergeRequestParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Source branch (your feature branch)")]
    pub source_branch: String,
    #[schemars(description = "Target branch (default: project default branch)")]
    pub target_branch: Option<String>,
    #[schemars(
        description = "MR title (default: auto-generated from branch name, e.g., 'feature/PROJ-123-add-auth' → 'PROJ-123: Add auth')"
    )]
    pub title: Option<String>,
    #[schemars(description = "MR description in markdown (default: auto-generated commit list)")]
    pub description: Option<String>,
    #[schemars(description = "Comma-separated labels")]
    pub labels: Option<String>,
    #[schemars(description = "Assignee username")]
    pub assignee: Option<String>,
    #[schemars(description = "Comma-separated reviewer usernames")]
    pub reviewers: Option<String>,
    #[schemars(description = "Squash commits on merge (default: true)")]
    pub squash: Option<bool>,
    #[schemars(description = "Delete source branch after merge (default: true)")]
    pub remove_source_branch: Option<bool>,
    #[schemars(description = "Create as draft MR (default: false)")]
    pub draft: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMergeRequestParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID (the ! number)")]
    pub mr_iid: u64,
    #[schemars(description = "Include comments (default: true)")]
    pub include_notes: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrTurnaroundParams {
    #[schemars(description = "Project ID or path (optional if group_id set)")]
    pub project_id: Option<String>,
    #[schemars(description = "Group path for cross-project stats (e.g., 'my-org/backend')")]
    pub group_id: Option<String>,
    #[schemars(description = "Number of days to analyze (default: 7)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrDashboardParams {
    #[schemars(description = "Group path (e.g., 'my-org/backend')")]
    pub group_id: String,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrReviewDepthParams {
    #[schemars(description = "Project ID or path (optional if group_id set)")]
    pub project_id: Option<String>,
    #[schemars(description = "Group path for cross-project stats")]
    pub group_id: Option<String>,
    #[schemars(description = "Number of days to analyze (default: 7)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetOrgMrDashboardParams {
    #[schemars(
        description = "Comma-separated group paths (e.g., 'my-org/backend,my-org/frontend,my-org/infrastructure')"
    )]
    pub groups: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrCategoriesParams {
    #[schemars(description = "Project ID or path (optional if group_id set)")]
    pub project_id: Option<String>,
    #[schemars(description = "Group path for cross-project stats")]
    pub group_id: Option<String>,
    #[schemars(description = "Filter by state: opened, merged, closed, all (default: all)")]
    pub state: Option<String>,
    #[schemars(description = "Number of days to analyze (default: 7)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrTimelineParams {
    #[schemars(description = "Project ID or path (optional if group_id set)")]
    pub project_id: Option<String>,
    #[schemars(description = "Group path for cross-project stats")]
    pub group_id: Option<String>,
    #[schemars(description = "Number of days to analyze (default: 7)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetCrossInstanceDashboardParams {
    #[schemars(
        description = "Comma-separated 'instance:group' pairs (e.g., 'staging:my-org/backend,production:my-org/frontend'). Groups within same instance are batched."
    )]
    pub targets: String,
    #[schemars(description = "Default instance if not specified per-group")]
    pub instance: Option<String>,
}

// ─── Pipelines ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListPipelinesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Filter by status: running, pending, success, failed, canceled")]
    pub status: Option<String>,
    #[schemars(description = "Filter by git ref (branch/tag)")]
    pub ref_name: Option<String>,
    #[schemars(
        description = "Filter by trigger source: trigger, api, schedule, web, external (production runs) or push, merge_request_event (development CI), or pipeline/parent_pipeline (child pipelines). Use this to exclude child pipelines, which otherwise inflate counts."
    )]
    pub source: Option<String>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetPipelineParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Pipeline ID")]
    pub pipeline_id: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnalyzePipelineFailuresParams {
    #[schemars(description = "Project ID or path. Omit when using group_path.")]
    #[serde(default)]
    pub project_id: Option<String>,
    #[schemars(
        description = "Group path — analyze every non-archived project in the group (incl. subgroups)."
    )]
    pub group_path: Option<String>,
    #[schemars(description = "Days of pipeline history to analyze (default: 30)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(
        description = "Max failed pipelines whose job logs are fetched for root-cause clustering (default: 20)"
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub max_logs: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetJobLogParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Job ID")]
    pub job_id: u64,
    #[schemars(description = "Max lines from end of log (default: 100)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_usize")]
    pub tail: Option<usize>,
    #[schemars(
        description = "Case-insensitive regex; when set, searches the WHOLE log and returns only matching lines (numbered), capped at `tail` matches. Far cheaper than pulling a large log to find one error."
    )]
    pub pattern: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiagnoseJobParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Failed job ID (the number at the end of the job's URL)")]
    pub job_id: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FixJobRunnerParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Failed job ID (the number at the end of the job's URL)")]
    pub job_id: u64,
    #[schemars(
        description = "Also open the merge request when the fix is likely but not fully proven; what is untested is listed in it (default: false)"
    )]
    pub allow_untested: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RetryPipelineParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Pipeline ID")]
    pub pipeline_id: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrPipelinesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID (the ! number)")]
    pub mr_iid: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CancelPipelineParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Pipeline ID")]
    pub pipeline_id: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}
