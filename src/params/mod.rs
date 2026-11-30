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

mod admin_and_analytics;
mod basics;
mod code_and_people;
mod spec;
pub use self::admin_and_analytics::*;
pub use self::basics::*;
pub use self::code_and_people::*;
pub use self::spec::*;

#[cfg(test)]
mod param_alias_tests;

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
