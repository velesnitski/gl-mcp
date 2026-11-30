//! Tool parameters: Commits & Diffs, Teams, Repository, Developer Comparison, Team Report, Lint, Search Users, Group Members, Merge MR, Rebase MR (ADR 085).

#[allow(unused_imports)]
use super::*;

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
