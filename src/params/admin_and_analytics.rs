//! Tool parameters: Close MR, MR Discussions, Project Events, Labels, Milestones, CI Variables, Create Project, Deploy Tokens, Code Hotspots, Branch Protection, Commit Refs / Revert, Reviewer Velocity / Review Load / MR Size Trend / Team Timezone, Project Report, AI Adoption (ADR 085).

#[allow(unused_imports)]
use super::*;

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
        description = "Group path (e.g., 'my-org') — scans all projects including subgroups. A single project path also works, to report on just that repo. A GitHub repository link (https://github.com/owner/repo) scans that repo on GitHub."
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
    #[schemars(
        description = "Only count commits and MRs/PRs by this person: case-insensitive match on author name, email or username"
    )]
    pub author: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetAiAdoptionParams {
    #[schemars(
        description = "Group path (e.g., 'my-org') — scans all projects including subgroups. A single project path also works, to scan just that repo. A GitHub repository link (https://github.com/owner/repo) scans that repo on GitHub."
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
    #[schemars(
        description = "Only count commits and MRs/PRs by this person: case-insensitive match on author name, email or username"
    )]
    pub author: Option<String>,
    #[schemars(description = "GitLab instance name (optional)")]
    pub instance: Option<String>,
}
