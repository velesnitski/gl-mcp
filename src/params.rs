//! MCP tool parameter structs.
//!
//! Each struct maps to one tool's input schema (JSON → Rust via serde + schemars).

// Flexible number deserializer: accepts both "20" and 20 from JSON.
// MCP clients sometimes send numbers as strings.
mod flex {
    use serde::{self, Deserialize, Deserializer};
    use std::str::FromStr;

    fn deserialize_opt_num<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: FromStr + Deserialize<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum StringOrNum<T> {
            Str(String),
            Num(T),
        }
        let v = Option::<StringOrNum<T>>::deserialize(deserializer)?;
        Ok(match v {
            Some(StringOrNum::Num(n)) => Some(n),
            Some(StringOrNum::Str(s)) => s.parse().ok(),
            None => None,
        })
    }

    pub fn deserialize_opt_u32<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserialize_opt_num(deserializer)
    }

    pub fn deserialize_opt_usize<'de, D>(deserializer: D) -> Result<Option<usize>, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserialize_opt_num(deserializer)
    }
}

use schemars::JsonSchema;
use serde::Deserialize;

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

// ─── Commits & Diffs ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListCommitsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(
        description = "Branch or tag name (empty = default branch). Mutually exclusive with all_branches. Accepts `ref_name` as an alias — the name sibling tools (search_code, list_pipelines) and the GitLab API itself use — so a caller who passes `ref_name` is honoured rather than silently dropped."
    )]
    #[serde(alias = "ref_name")]
    pub branch: Option<String>,
    #[schemars(
        description = "When true, returns commits from all branches, not just the default. Useful for catching work-in-progress on feature branches. Mutually exclusive with branch."
    )]
    pub all_branches: Option<bool>,
    #[schemars(description = "Filter by author name or email")]
    pub author: Option<String>,
    #[schemars(description = "ISO date: commits after this date (e.g., '2026-03-24T00:00:00Z')")]
    pub since: Option<String>,
    #[schemars(description = "ISO date: commits before this date")]
    pub until: Option<String>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(
        description = "Return compact one-line-per-commit summary (~3x smaller). Use first to scan, then get_commit_diff to drill in."
    )]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetCommitDiffParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Commit SHA (full or short)")]
    pub sha: String,
    #[schemars(description = "Max diff lines per file (default: 200)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_usize")]
    pub max_lines_per_file: Option<usize>,
    #[schemars(description = "Skip lockfiles and generated code (default: true)")]
    pub skip_generated: Option<bool>,
    #[schemars(
        description = "Return only file list + stats, no diff content. ~10x smaller response."
    )]
    pub summary_only: Option<bool>,
    #[schemars(description = "Only show diff for files matching this path substring")]
    pub file: Option<String>,
    #[schemars(description = "Strip markdown formatting for smaller responses")]
    pub compact: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrChangesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID")]
    pub mr_iid: u64,
    #[schemars(description = "Max diff lines per file (default: 200)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_usize")]
    pub max_lines_per_file: Option<usize>,
    #[schemars(description = "Skip lockfiles and generated code (default: true)")]
    pub skip_generated: Option<bool>,
    #[schemars(description = "Return only file list + stats, no diff content")]
    pub summary_only: Option<bool>,
    #[schemars(description = "Only show diff for files matching this path substring")]
    pub file: Option<String>,
    #[schemars(description = "Strip markdown formatting for smaller responses")]
    pub compact: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetFileContentParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "File path within the repository")]
    pub file_path: String,
    #[schemars(
        description = "First line to return (1-indexed, inclusive). Pair with end_line to read one window of a large file instead of all of it — the response always states the file's true line count, so a window is never mistaken for the whole file."
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_usize")]
    pub start_line: Option<usize>,
    #[schemars(
        description = "Last line to return (1-indexed, inclusive). Defaults to end of file."
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_usize")]
    pub end_line: Option<usize>,
    #[schemars(
        description = "Case-insensitive regex; when set, returns only matching lines (numbered) from the whole file, with the match count. Takes precedence over start_line/end_line. Use to locate something in a large file without pulling all of it."
    )]
    pub pattern: Option<String>,
    #[schemars(description = "Branch, tag, or commit SHA (default: default branch)")]
    pub ref_name: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetUserActivityParams {
    #[schemars(description = "GitLab username")]
    pub username: String,
    #[schemars(
        description = "Period: 'today', 'yesterday', 'week' (since Monday), '3d', or hours as number (default: 24)"
    )]
    pub period: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetTeamActivityParams {
    #[schemars(
        description = "Team key from teams.json (e.g., 'devops', 'backend') OR comma-separated usernames"
    )]
    pub team: String,
    #[schemars(description = "Period: 'today', 'yesterday', 'week', '3d', or hours (default: 24)")]
    pub period: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetGroupActivityParams {
    #[schemars(description = "Group path (e.g., 'my-org/backend')")]
    pub group_path: String,
    #[schemars(description = "Period: 'today', 'yesterday', 'week', '3d', or hours (default: 24)")]
    pub period: Option<String>,
    #[schemars(
        description = "Include head-commit titles per push under each member (from push events; enables text correlation, e.g. issue IDs). Default: false"
    )]
    pub include_commit_messages: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuditReadmesParams {
    #[schemars(
        description = "Group path to scan, including subgroups (e.g. 'my-org' or 'my-org/backend')"
    )]
    pub group_path: String,
    #[schemars(
        description = "READMEs smaller than this many bytes are flagged as 'small' stubs (default: 300)"
    )]
    pub small_bytes: Option<usize>,
    #[schemars(
        description = "READMEs whose alphabetic characters are at least this % Cyrillic are flagged as Russian/non-English (default: 20)"
    )]
    pub cyrillic_pct: Option<u8>,
    #[schemars(
        description = "Also list repos with an OK README (default: false — only problems are listed)"
    )]
    pub include_ok: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Teams ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListTeamsParams {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveTeamParams {
    #[schemars(description = "Team key (e.g., 'devops')")]
    pub key: String,
    #[schemars(description = "Team display name")]
    pub name: String,
    #[schemars(description = "Comma-separated GitLab usernames")]
    pub usernames: String,
    #[schemars(description = "Comma-separated project paths (optional)")]
    pub projects: Option<String>,
    #[schemars(
        description = "Comma-separated instance names per user (optional, matches usernames order)"
    )]
    pub instances: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateDevReportParams {
    #[schemars(description = "GitLab username")]
    pub username: String,
    #[schemars(
        description = "Period: 'today', 'yesterday', 'week', '3d', or hours (default: today)"
    )]
    pub period: Option<String>,
    #[schemars(description = "Filter to specific project path substring (optional)")]
    pub project: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Repository ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchCodeParams {
    #[schemars(description = "Project ID or path. Omit when using group_path.")]
    #[serde(default)]
    pub project_id: Option<String>,
    #[schemars(
        description = "Group path — search every (non-archived) project in the group instead of one repo. Use for org-wide sweeps (renames, leaked strings)."
    )]
    pub group_path: Option<String>,
    #[schemars(
        description = "Search terms. NOT a regex — GitLab matches substrings/terms, so `foo|bar` is searched literally. If an alternation query returns nothing, the tool re-runs each alternative separately and says so, because an empty result must never be mistaken for proof of absence."
    )]
    pub query: String,
    #[schemars(description = "Branch/tag to search in (optional)")]
    pub ref_name: Option<String>,
    #[schemars(
        description = "Group sweeps only: skip this many repos (ordered by last activity) to continue a partial sweep. When repos remain, the response prints the exact offset to use next."
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_usize")]
    pub offset: Option<usize>,
    #[schemars(
        description = "Group sweeps only: cover every repo in one call instead of the default window. Costs one API call per repo — use when an empty result must actually mean absence."
    )]
    pub full_sweep: Option<bool>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetLanguagesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetTreeParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Directory path (empty = root)")]
    pub path: Option<String>,
    #[schemars(description = "Branch/tag/SHA (optional)")]
    pub ref_name: Option<String>,
    #[schemars(description = "Include subdirectories recursively (default: false)")]
    pub recursive: Option<bool>,
    #[schemars(description = "Max results (default: 100)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareBranchesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Base branch/tag/SHA")]
    pub from: String,
    #[schemars(description = "Head branch/tag/SHA")]
    pub to: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListTagsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Search tag name")]
    pub search: Option<String>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrApprovalsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID")]
    pub mr_iid: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateFileParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "File path in the repository (e.g., 'README.md')")]
    pub file_path: String,
    #[schemars(description = "File content")]
    pub content: String,
    #[schemars(description = "Branch name to commit to (must NOT be main/master/develop)")]
    pub branch: String,
    #[schemars(description = "Commit message")]
    pub commit_message: String,
    #[schemars(description = "Source branch to create from (default: main)")]
    pub source_branch: Option<String>,
    #[schemars(description = "Create a merge request after commit (default: true)")]
    pub create_mr: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FileChange {
    #[schemars(description = "File path in the repository")]
    pub file_path: String,
    #[schemars(description = "New file content (omit only when delete is true)")]
    #[serde(default)]
    pub content: Option<String>,
    #[schemars(description = "Delete this file instead of writing it (default: false)")]
    #[serde(default)]
    pub delete: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommitFilesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(
        description = "Branch to commit to (must NOT be main/master/develop/release/production); created from source_branch when missing"
    )]
    pub branch: String,
    #[schemars(description = "Commit message (first line becomes the MR title)")]
    pub commit_message: String,
    #[schemars(
        description = "Files to create, update or delete — all in one commit. Create vs update is decided per file."
    )]
    pub files: Vec<FileChange>,
    #[schemars(description = "Source branch to create from (default: main)")]
    pub source_branch: Option<String>,
    #[schemars(description = "Create a merge request after commit (default: true)")]
    pub create_mr: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LintCiConfigParams {
    #[schemars(
        description = "Project ID or path (lint runs with this project's context: includes, variables)"
    )]
    pub project_id: String,
    #[schemars(
        description = "Branch, tag or SHA whose .gitlab-ci.yml to lint (default: the default branch). Ignored when content is given."
    )]
    pub ref_name: Option<String>,
    #[schemars(
        description = "YAML to lint instead of a committed file — check a change before committing it"
    )]
    pub content: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRunnersParams {
    #[schemars(description = "Filter: online, offline, stale, never_contacted (default: all)")]
    pub status: Option<String>,
    #[schemars(
        description = "Also count each runner's jobs over the last 30 days — one extra call per runner (default: false)"
    )]
    pub include_activity: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListEnvironmentsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetContributorsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetApprovalRulesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetDeployFrequencyParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Filter by environment name (e.g., 'production')")]
    pub environment: Option<String>,
    #[schemars(description = "Number of days to analyze (default: 30)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Developer Comparison ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareDevelopersParams {
    #[schemars(
        description = "Comma-separated project IDs or paths for cross-project comparison (e.g. 'group/project1,group/project2')"
    )]
    pub project_id: String,
    #[schemars(description = "Comma-separated GitLab usernames to compare")]
    pub usernames: String,
    #[schemars(description = "Number of days to analyze (default: 14)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(
        description = "Return compact one-line-per-developer summary (~5x smaller). Use first to scan."
    )]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Team Report ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateTeamReportParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Comma-separated GitLab usernames")]
    pub usernames: String,
    #[schemars(description = "Number of days to analyze (default: 14)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Lint ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateCommitParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Commit SHA")]
    pub sha: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateMrParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID")]
    pub mr_iid: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateMrChangesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID")]
    pub mr_iid: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnalyzeFileParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "File path in the repository (e.g., 'app/Services/UserService.php')")]
    pub file_path: String,
    #[schemars(description = "Branch, tag, or SHA (default: HEAD)")]
    pub ref_name: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnalyzeProjectParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Branch or tag (default: HEAD)")]
    pub ref_name: Option<String>,
    #[schemars(description = "Max files to analyze (default: 50)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_usize")]
    pub max_files: Option<usize>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetProjectStatsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateProjectCommitsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Number of days to look back (default: 14)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "Branch name (default: default branch)")]
    pub branch: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRulesParams {
    #[schemars(description = "Language filter: PHP, Kotlin, TypeScript, Ansible (empty = all)")]
    pub language: Option<String>,
}

// ─── Search Users ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchUsersParams {
    #[schemars(description = "Search query (name, username, or email)")]
    pub query: String,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Group Members ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetGroupMembersParams {
    #[schemars(description = "Group ID or path (e.g., 'my-org/backend')")]
    pub group_id: String,
    #[schemars(description = "Max results (default: 100)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Merge MR ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MergeMrParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID (the ! number)")]
    pub mr_iid: u64,
    #[schemars(description = "Squash commits on merge (optional)")]
    pub squash: Option<bool>,
    #[schemars(description = "Delete source branch after merge (optional)")]
    pub should_remove_source_branch: Option<bool>,
    #[schemars(description = "Custom merge commit message (optional)")]
    pub merge_commit_message: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Rebase MR ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RebaseMrParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID (the ! number)")]
    pub mr_iid: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Close MR ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CloseMrParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID (the ! number)")]
    pub mr_iid: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── MR Discussions ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrDiscussionsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Merge request IID (the ! number)")]
    pub mr_iid: u64,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Project Events ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetProjectEventsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(
        description = "Filter by action: pushed, merged, commented, joined, left, etc. (optional)"
    )]
    pub action: Option<String>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Labels ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListLabelsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateLabelParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Label name")]
    pub name: String,
    #[schemars(description = "Label color in hex format (e.g., '#FF0000')")]
    pub color: String,
    #[schemars(description = "Label description (optional)")]
    pub description: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Milestones ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMilestonesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Filter by state: active, closed, all (default: all)")]
    pub state: Option<String>,
    #[schemars(description = "Max results (default: 20)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub per_page: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── CI Variables ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetCiVariablesParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetCiVariableParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Variable key (uppercase letters, digits, underscores)")]
    pub key: String,
    #[schemars(description = "Variable value")]
    pub value: String,
    #[schemars(
        description = "Protected variable: only exposed to protected branches/tags (default: false)"
    )]
    pub protected: Option<bool>,
    #[schemars(description = "Masked variable: hidden in job logs (default: false)")]
    pub masked: Option<bool>,
    #[schemars(description = "Environment scope (default: '*' for all environments)")]
    pub environment_scope: Option<String>,
    #[schemars(description = "Variable type: 'env_var' or 'file' (default: 'env_var')")]
    pub variable_type: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateCiVariableParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Variable key to update")]
    pub key: String,
    #[schemars(description = "New variable value")]
    pub value: String,
    #[schemars(description = "Protected variable: only exposed to protected branches/tags")]
    pub protected: Option<bool>,
    #[schemars(description = "Masked variable: hidden in job logs")]
    pub masked: Option<bool>,
    #[schemars(description = "Environment scope (e.g., '*', 'production')")]
    pub environment_scope: Option<String>,
    #[schemars(description = "Variable type: 'env_var' or 'file'")]
    pub variable_type: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteCiVariableParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Variable key to delete")]
    pub key: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Create Project ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateProjectParams {
    #[schemars(description = "Project name")]
    pub name: String,
    #[schemars(description = "Project path/slug (default: derived from name)")]
    pub path: Option<String>,
    #[schemars(description = "Namespace (group) ID for project placement (numeric)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub namespace_id: Option<u32>,
    #[schemars(
        description = "Namespace as a full group path (e.g. 'my-org/devops') or numeric id — resolved and validated. Preferred over namespace_id; avoids having to look up the subgroup's numeric id."
    )]
    pub namespace: Option<String>,
    #[schemars(
        description = "Visibility: 'private', 'internal', or 'public' (default: 'private')"
    )]
    pub visibility: Option<String>,
    #[schemars(description = "Default branch name (default: 'main')")]
    pub default_branch: Option<String>,
    #[schemars(description = "Project description")]
    pub description: Option<String>,
    #[schemars(description = "Initialize repository with a README (default: true)")]
    pub initialize_with_readme: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TransferProjectParams {
    #[schemars(description = "Project ID or URL-encoded path (e.g. 'group/project')")]
    pub project_id: String,
    #[schemars(
        description = "Target namespace: a full group path like 'my-org/devops' or a numeric group id. Resolved and validated before the move."
    )]
    pub namespace: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteProjectParams {
    #[schemars(description = "Project ID or URL-encoded path (e.g. 'group/project')")]
    pub project_id: String,
    #[schemars(
        description = "Safety confirmation: must EXACTLY equal the project's full path (path_with_namespace), e.g. 'my-org/my-project'. Deletion is refused if it does not match."
    )]
    pub confirm_full_path: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddMemberParams {
    #[schemars(description = "Project ID or URL-encoded path (e.g. 'group/project')")]
    pub project_id: String,
    #[schemars(
        description = "User to add: a username (leading '@' optional) or a numeric user id"
    )]
    pub user: String,
    #[schemars(
        description = "Role: guest, reporter, developer, maintainer, or owner (or the numeric level 10/20/30/40/50)"
    )]
    pub access_level: String,
    #[schemars(description = "Optional membership expiry date, YYYY-MM-DD")]
    pub expires_at: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddGroupMemberParams {
    #[schemars(
        description = "Group ID or full path (e.g. 'my-org/devops'). Grants access to all projects in the group."
    )]
    pub group_id: String,
    #[schemars(
        description = "User to add: a username (leading '@' optional) or a numeric user id"
    )]
    pub user: String,
    #[schemars(
        description = "Role: guest, reporter, developer, maintainer, or owner (or the numeric level 10/20/30/40/50)"
    )]
    pub access_level: String,
    #[schemars(description = "Optional membership expiry date, YYYY-MM-DD")]
    pub expires_at: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Deploy Tokens ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateProjectAccessTokenParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Token name")]
    pub name: String,
    #[schemars(
        description = "Comma-separated scopes: api, read_api, read_repository, write_repository, read_registry, write_registry, create_runner, manage_runner, k8s_proxy, ai_features, read_observability, write_observability, self_rotate. Unlike a deploy token, this can carry write_repository."
    )]
    pub scopes: String,
    #[schemars(description = "Expiry date YYYY-MM-DD (GitLab requires one; max 1 year)")]
    pub expires_at: Option<String>,
    #[schemars(
        description = "Access level: 10 guest, 20 reporter, 30 developer (default), 40 maintainer, 50 owner"
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub access_level: Option<u32>,
    #[schemars(
        description = "PREFERRED: CI/CD variable key to write the token into (masked). Only metadata is returned — the value is never surfaced to the model or the transcript. If the write fails the token is revoked rather than left orphaned."
    )]
    pub store_as_ci_variable: Option<String>,
    #[schemars(
        description = "Return the token value in the response. Defaults to false. This puts a live credential into the conversation transcript and the model's context, so use it only when something outside CI must consume the value."
    )]
    pub reveal_token: Option<bool>,
    #[schemars(description = "Mark the stored CI variable as protected (default: false)")]
    pub variable_protected: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreatePipelineScheduleParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Human-readable description")]
    pub description: String,
    #[schemars(
        description = "Branch or tag the schedule runs on — validated to resolve before the schedule is created"
    )]
    pub ref_name: String,
    #[schemars(description = "5-field cron expression, e.g. `0 3 * * *`")]
    pub cron: String,
    #[schemars(description = "Cron timezone (default: UTC)")]
    pub cron_timezone: Option<String>,
    #[schemars(description = "Active on creation (default: true)")]
    pub active: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreatePipelineParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Branch or tag to run the pipeline on")]
    pub ref_name: String,
    #[schemars(
        description = "Pipeline variables as {KEY: value}, e.g. {\"DEPLOY_ENV\": \"staging\"}. Values are never echoed back."
    )]
    pub variables: Option<std::collections::BTreeMap<String, String>>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlayPipelineScheduleParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Schedule ID")]
    pub schedule_id: u64,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateDeployTokenParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Deploy token name")]
    pub name: String,
    #[schemars(
        description = "Comma-separated scopes: read_repository, read_registry, write_registry, read_package_registry, write_package_registry"
    )]
    pub scopes: String,
    #[schemars(
        description = "Expiration as ISO date (e.g., '2026-12-31T23:59:59Z'). Optional, omit for no expiry."
    )]
    pub expires_at: Option<String>,
    #[schemars(description = "Custom username for the token (optional)")]
    pub username: Option<String>,
    #[schemars(
        description = "PREFERRED: CI/CD variable key to write the token into (masked). Only metadata is returned — the value is never surfaced. If the write fails the token is revoked rather than left orphaned."
    )]
    pub store_as_ci_variable: Option<String>,
    #[schemars(
        description = "Return the token value in the response. Defaults to false. This places a live credential in the conversation transcript and the model's context."
    )]
    pub reveal_token: Option<bool>,
    #[schemars(description = "Mark the stored CI variable as protected (default: false)")]
    pub variable_protected: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListProjectRunnersParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(
        description = "Comma-separated job tags to test eligibility against. Omit for an untagged job. The verdict distinguishes no runners, all offline, and no tag match — three different fixes that GitLab renders identically as a pending job."
    )]
    pub job_tags: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateProjectParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Enable instance-wide shared runners for this project")]
    pub shared_runners_enabled: Option<bool>,
    #[schemars(description = "Enable group runners for this project")]
    pub group_runners_enabled: Option<bool>,
    #[schemars(description = "Default branch name")]
    pub default_branch: Option<String>,
    #[schemars(description = "Visibility: private, internal or public")]
    pub visibility: Option<String>,
    #[schemars(description = "Merge method: merge, rebase_merge or ff")]
    pub merge_method: Option<String>,
    #[schemars(description = "Project description")]
    pub description: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDeployTokensParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Code Hotspots ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetCodeHotspotsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Number of days to analyze (default: 30)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "Branch name (default: default branch)")]
    pub branch: Option<String>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Branch Protection ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CheckBranchProtectionParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Branch name to check (e.g., 'main')")]
    pub branch: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateBranchProtectionParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Branch name to protect (e.g., 'main')")]
    pub branch: String,
    #[schemars(
        description = "Push access level: 0=No access, 30=Developer, 40=Maintainer, 60=Admin"
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub push_access_level: Option<u32>,
    #[schemars(
        description = "Merge access level: 0=No access, 30=Developer, 40=Maintainer, 60=Admin"
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub merge_access_level: Option<u32>,
    #[schemars(description = "Allow force push (default: false)")]
    pub allow_force_push: Option<bool>,
    #[schemars(description = "Require code owner approval (default: false)")]
    pub code_owner_approval_required: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Commit Refs / Revert ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetCommitRefsParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Commit SHA (full or short)")]
    pub sha: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RevertCommitParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Commit SHA to revert (full or short)")]
    pub sha: String,
    #[schemars(description = "Target branch where the revert commit should be created")]
    pub branch: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Reviewer Velocity / Review Load / MR Size Trend / Team Timezone ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetReviewerVelocityParams {
    #[schemars(description = "Project ID or path (optional if group_id set)")]
    pub project_id: Option<String>,
    #[schemars(description = "Group path for cross-project stats (e.g., 'my-org/backend')")]
    pub group_id: Option<String>,
    #[schemars(description = "Number of days to analyze (default: 14)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetReviewLoadParams {
    #[schemars(description = "Project ID or path (optional if group_id set)")]
    pub project_id: Option<String>,
    #[schemars(description = "Group path for cross-project stats (e.g., 'my-org/backend')")]
    pub group_id: Option<String>,
    #[schemars(description = "Number of days to analyze (default: 14)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMrSizeTrendParams {
    #[schemars(description = "Project ID or path (optional if group_id set)")]
    pub project_id: Option<String>,
    #[schemars(description = "Group path for cross-project stats (e.g., 'my-org/backend')")]
    pub group_id: Option<String>,
    #[schemars(description = "Number of days to analyze (default: 30)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetTeamTimezoneParams {
    #[schemars(description = "Comma-separated GitLab usernames")]
    pub usernames: String,
    #[schemars(description = "Number of days to analyze (default: 14)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── Project Report ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateProjectReportParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Branch or tag (default: default branch)")]
    pub ref_name: Option<String>,
    #[schemars(description = "Max files to analyze (default: 50)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_usize")]
    pub max_files: Option<usize>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

// ─── AI Adoption ───

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateAiAdoptionReportParams {
    #[schemars(
        description = "Group path (e.g., 'my-org') — scans all projects including subgroups. A single project path also works, to report on just that repo."
    )]
    pub group_path: String,
    #[schemars(description = "Days of commit history to scan for AI co-authorship (default: 30)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(
        description = "Days of inactivity before a repo is skipped as dormant (default: 180)"
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub dormant_days: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetAiAdoptionParams {
    #[schemars(
        description = "Group path (e.g., 'my-org') — scans all projects including subgroups. A single project path also works, to scan just that repo."
    )]
    pub group_path: String,
    #[schemars(description = "Days of commit history to scan for AI co-authorship (default: 30)")]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub days: Option<u32>,
    #[schemars(
        description = "Days of inactivity before a repo is skipped as dormant (default: 180)"
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_u32")]
    pub dormant_days: Option<u32>,
    #[schemars(description = "Return compact one-line summary (~5x smaller). Use first to scan.")]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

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

#[cfg(test)]
mod param_alias_tests {
    use super::ListCommitsParams;

    #[test]
    fn ref_name_is_accepted_as_an_alias_for_branch() {
        // The failure this guards against: a caller passes `ref_name` (what
        // search_code, list_pipelines and the GitLab API all call it), serde drops
        // the unknown field, and the call silently falls back to the default branch —
        // returning a plausible wrong list with no error.
        let p: ListCommitsParams = serde_json::from_value(serde_json::json!({
            "project_id": "group/proj",
            "ref_name": "feat/x",
        }))
        .expect("ref_name must deserialize");
        assert_eq!(p.branch.as_deref(), Some("feat/x"));

        // The canonical name still works.
        let p: ListCommitsParams = serde_json::from_value(serde_json::json!({
            "project_id": "group/proj",
            "branch": "feat/y",
        }))
        .expect("branch must deserialize");
        assert_eq!(p.branch.as_deref(), Some("feat/y"));
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuditCiSecurityParams {
    #[schemars(description = "Project ID or path. Omit when using group_path.")]
    #[serde(default)]
    pub project_id: Option<String>,
    #[schemars(
        description = "Group path: audit every non-archived project in the group (with subgroups). Several groups: comma-separated (\"a,b\"). \"*\" = every top-level group the token can see; \"-name\" excludes one (\"*,-sandbox\")"
    )]
    pub group_path: Option<String>,
    #[schemars(
        description = "Max projects to audit in a group sweep (default: 60). A clean result over a subset is not a clean group, and the response says so."
    )]
    #[serde(default, deserialize_with = "flex::deserialize_opt_usize")]
    pub max_projects: Option<usize>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectOnlyParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RevokeProjectAccessTokenParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Token ID (from list_project_access_tokens)")]
    pub token_id: u64,
    #[schemars(
        description = "Safety confirmation: must EXACTLY equal the token's name. Revocation is refused if it does not match."
    )]
    pub confirm_name: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdatePipelineScheduleParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Schedule ID")]
    pub schedule_id: u64,
    #[schemars(description = "New description")]
    pub description: Option<String>,
    #[schemars(description = "New branch or tag — validated to resolve before the update")]
    pub ref_name: Option<String>,
    #[schemars(description = "New 5-field cron expression")]
    pub cron: Option<String>,
    #[schemars(description = "New cron timezone")]
    pub cron_timezone: Option<String>,
    #[schemars(description = "Activate or deactivate")]
    pub active: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetPipelineScheduleVariableParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Schedule ID")]
    pub schedule_id: u64,
    #[schemars(description = "Variable key")]
    pub key: String,
    #[schemars(description = "Variable value (never echoed back)")]
    pub value: String,
    #[schemars(description = "env_var (default) or file")]
    pub variable_type: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeletePipelineScheduleVariableParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Schedule ID")]
    pub schedule_id: u64,
    #[schemars(description = "Variable key")]
    pub key: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetBlameParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "File path within the repository")]
    pub file_path: String,
    #[schemars(description = "Branch, tag, or commit SHA (default: HEAD)")]
    pub ref_name: Option<String>,
    #[schemars(
        description = "First line (1-indexed). With no end_line, a 100-line window from here."
    )]
    pub start_line: Option<u32>,
    #[schemars(description = "Last line (inclusive)")]
    pub end_line: Option<u32>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetMergeBaseParams {
    #[schemars(description = "Project ID or path")]
    pub project_id: String,
    #[schemars(description = "Two or more branches, tags or SHAs, comma-separated")]
    pub refs: String,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AuditDependenciesParams {
    #[schemars(description = "Project ID or path. Omit when using group_path.")]
    #[serde(default)]
    pub project_id: Option<String>,
    #[schemars(
        description = "Group path: audit every non-archived project in the group (with subgroups). Several groups: comma-separated (\"a,b\"), one report. \"*\" = every top-level group the token can see; \"-name\" excludes one (\"*,-sandbox\")"
    )]
    #[serde(default)]
    pub group_path: Option<String>,
    #[schemars(
        description = "Group sweeps: audit at most this many most recently active projects (default: 30)"
    )]
    pub max_projects: Option<usize>,
    #[schemars(
        description = "Only list packages whose worst advisory is at least this severe: critical, high, medium or low (default: all). Totals still count everything."
    )]
    #[serde(default)]
    pub min_severity: Option<String>,
    #[schemars(
        description = "One line: counts and the five packages to fix first (default: false)"
    )]
    #[serde(default)]
    pub summary_only: Option<bool>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetVulnerabilityParams {
    #[schemars(description = "Advisory id: CVE-…, GHSA-…, RUSTSEC-…, GO-…, PYSEC-…")]
    pub id: String,
}
