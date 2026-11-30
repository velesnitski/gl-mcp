//! GitLab commit and diff tools with smart filtering and token compression.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;

// ─── Smart filtering ───

const SKIP_FILES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "composer.lock",
    "go.sum",
    "Cargo.lock",
    "Gemfile.lock",
    "pnpm-lock.yaml",
    "poetry.lock",
    "Pipfile.lock",
];

const SKIP_PATTERNS: &[&str] = &[
    ".min.js",
    ".min.css",
    ".map",
    "vendor/",
    "node_modules/",
    "__generated__",
    ".pb.go",
    "dist/",
    "build/",
];

fn should_skip_file(path: &str) -> bool {
    SKIP_FILES.iter().any(|f| path.ends_with(f)) || SKIP_PATTERNS.iter().any(|p| path.contains(p))
}

pub fn detect_language(path: &str) -> &str {
    match path.rsplit('.').next() {
        Some("php") => "PHP",
        Some("go") => "Go",
        Some("kt" | "kts") => "Kotlin",
        Some("java") => "Java",
        Some("swift") => "Swift",
        Some("ts" | "tsx") => "TypeScript",
        Some("js" | "jsx") => "JavaScript",
        Some("yml" | "yaml") => "YAML/Ansible",
        Some("rs") => "Rust",
        Some("py") => "Python",
        Some("rb") => "Ruby",
        Some("sh" | "bash") => "Shell",
        Some("sql") => "SQL",
        Some("vue") => "Vue",
        Some("css" | "scss" | "less") => "CSS",
        Some("html" | "twig") => "HTML",
        Some("json") => "JSON",
        Some("toml") => "TOML",
        Some("xml") => "XML",
        Some("md") => "Markdown",
        Some("gradle") => "Gradle",
        Some("j2") => "Jinja2/Ansible",
        Some("cfg" | "ini" | "conf") => "Config",
        Some("csv") => "CSV",
        Some("tf" | "tfvars") => "Terraform",
        Some("hcl") => "HCL",
        _ if path.contains("Dockerfile") => "Docker",
        _ if path.contains("Makefile") => "Make",
        _ if path.contains(".github/") || path.contains(".gitlab-ci") => "CI/CD",
        _ if path.contains("inventory/") => "Ansible/Inventory",
        _ if path.contains("ansible/") && !path.contains('.') => "Ansible/Inventory",
        _ if path.contains("ansible/") => "YAML/Ansible",
        _ => "Other",
    }
}

fn count_diff_lines(diff: &str) -> (usize, usize) {
    let mut additions = 0;
    let mut deletions = 0;
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            additions += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            deletions += 1;
        }
    }
    (additions, deletions)
}

fn truncate_diff(diff: &str, max_lines: usize) -> (String, usize) {
    let lines: Vec<&str> = diff.lines().collect();
    if lines.len() <= max_lines {
        return (diff.to_string(), 0);
    }
    let truncated = lines[..max_lines].join("\n");
    let remaining = lines.len() - max_lines;
    (truncated, remaining)
}

/// Shared diff processing: parse diffs into language-grouped structure.
struct DiffFile {
    path: String,
    lang: String,
    status: &'static str,
    additions: usize,
    deletions: usize,
    diff_text: String,
}

fn process_diffs(
    diffs: &[Value],
    skip_generated: bool,
    file_filter: &str,
) -> (Vec<DiffFile>, Vec<(String, usize, usize)>) {
    let mut files = Vec::new();
    let mut skipped = Vec::new();

    for diff in diffs {
        let new_path = diff["new_path"].as_str().unwrap_or("?");
        let old_path = diff["old_path"].as_str().unwrap_or(new_path);
        let diff_text = diff["diff"].as_str().unwrap_or("");
        let is_new = diff["new_file"].as_bool().unwrap_or(false);
        let is_deleted = diff["deleted_file"].as_bool().unwrap_or(false);
        let is_renamed = diff["renamed_file"].as_bool().unwrap_or(false);

        let display_path = if is_renamed && old_path != new_path {
            format!("{old_path} → {new_path}")
        } else {
            new_path.to_string()
        };

        // File filter: only include matching file
        if !file_filter.is_empty()
            && !new_path.contains(file_filter)
            && !old_path.contains(file_filter)
        {
            continue;
        }

        let (additions, deletions) = count_diff_lines(diff_text);

        if skip_generated && should_skip_file(new_path) {
            skipped.push((display_path, additions, deletions));
            continue;
        }

        let status = if is_new {
            " (new)"
        } else if is_deleted {
            " (deleted)"
        } else if is_renamed {
            " (renamed)"
        } else {
            ""
        };

        files.push(DiffFile {
            path: display_path,
            lang: detect_language(new_path).to_string(),
            status,
            additions,
            deletions,
            diff_text: diff_text.to_string(),
        });
    }
    (files, skipped)
}

/// Format files as summary only (no diff content) — minimal tokens.
fn format_summary(files: &[DiffFile], skipped: &[(String, usize, usize)]) -> Vec<String> {
    let mut by_lang: BTreeMap<&str, (usize, usize, usize)> = BTreeMap::new();
    for f in files {
        let e = by_lang.entry(&f.lang).or_default();
        e.0 += 1;
        e.1 += f.additions;
        e.2 += f.deletions;
    }

    let mut parts = Vec::new();
    // Language breakdown
    for (lang, (count, add, del)) in &by_lang {
        parts.push(format!("- **{lang}**: {count} files (+{add} -{del})"));
    }

    // File list (compact, no diffs)
    parts.push(String::new());
    for f in files {
        parts.push(format!(
            "  {}{} +{} -{} [{}]",
            f.path, f.status, f.additions, f.deletions, f.lang
        ));
    }

    if !skipped.is_empty() {
        let total_add: usize = skipped.iter().map(|(_, a, _)| a).sum();
        let total_del: usize = skipped.iter().map(|(_, _, d)| d).sum();
        parts.push(format!(
            "\n*Skipped {} generated/lock files (+{total_add} -{total_del})*",
            skipped.len()
        ));
    }
    parts
}

/// Format files with full diffs grouped by language.
fn format_full_diffs(
    files: &[DiffFile],
    skipped: &[(String, usize, usize)],
    max_lines_per_file: usize,
    compact: bool,
) -> Vec<String> {
    let mut by_language: BTreeMap<&str, Vec<&DiffFile>> = BTreeMap::new();
    for f in files {
        by_language.entry(&f.lang).or_default().push(f);
    }

    let mut parts = Vec::new();

    for (lang, lang_files) in &by_language {
        let total_add: usize = lang_files.iter().map(|f| f.additions).sum();
        let total_del: usize = lang_files.iter().map(|f| f.deletions).sum();

        if compact {
            parts.push(format!(
                "{lang}|{}f|+{total_add}|-{total_del}",
                lang_files.len()
            ));
        } else {
            parts.push(format!(
                "### {} ({} files, +{} -{})",
                lang,
                lang_files.len(),
                total_add,
                total_del,
            ));
        }
        parts.push(String::new());

        for f in lang_files {
            let (display_diff, truncated) = truncate_diff(&f.diff_text, max_lines_per_file);

            if compact {
                parts.push(format!(
                    "{}{}|+{}|-{}",
                    f.path, f.status, f.additions, f.deletions
                ));
                if !display_diff.is_empty() {
                    parts.push(display_diff);
                }
            } else {
                parts.push(format!(
                    "**{}{}** (+{} -{})",
                    f.path, f.status, f.additions, f.deletions
                ));
                if !display_diff.is_empty() {
                    parts.push(format!("```diff\n{display_diff}\n```"));
                }
            }

            if truncated > 0 {
                parts.push(format!("*...{truncated} more lines truncated*"));
            }
            parts.push(String::new());
        }
    }

    if !skipped.is_empty() {
        let total_add: usize = skipped.iter().map(|(_, a, _)| a).sum();
        let total_del: usize = skipped.iter().map(|(_, _, d)| d).sum();
        if compact {
            parts.push(format!(
                "Skipped|{}f|+{total_add}|-{total_del}",
                skipped.len()
            ));
        } else {
            parts.push(format!(
                "### Skipped ({} files, +{} -{})",
                skipped.len(),
                total_add,
                total_del,
            ));
        }
        for (path, add, del) in skipped {
            parts.push(format!("- {path} (+{add} -{del})"));
        }
    }
    parts
}

// ─── Tool implementations ───

/// List commits for a project.
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn list_commits(
    client: &GitLabClient,
    project_id: &str,
    branch: &str,
    all_branches: bool,
    author: &str,
    since: &str,
    until: &str,
    per_page: u32,
    summary_only: bool,
) -> Result<String> {
    let per_page_str = per_page.to_string();
    let path = format!(
        "/projects/{}/repository/commits",
        urlencoding::encode(project_id)
    );

    // Don't send author to API — GitLab does exact match which breaks on
    // Cyrillic names (a transliterated surname won't match its Cyrillic form).
    // Fetch all commits and filter client-side with fuzzy contains.
    let mut params: Vec<(&str, &str)> = vec![("per_page", &per_page_str)];
    if all_branches {
        // Scan all branches — catches feature-branch work mobile teams
        // do before merging. Mutually exclusive with branch (branch wins if both set).
        params.push(("all", "true"));
    } else if !branch.is_empty() {
        params.push(("ref_name", branch));
    }
    if !since.is_empty() {
        params.push(("since", since));
    }
    if !until.is_empty() {
        params.push(("until", until));
    }

    let all_commits: Vec<Value> = client.get(&path, &params).await?;

    Ok(render_list_commits(author, summary_only, all_commits))
}

/// Rendering half of [`list_commits`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_commits(
    author: &str,
    summary_only: bool,
    all_commits: Vec<Value>,
) -> String {
    // Client-side author filter: case-insensitive contains on name AND email
    let commits: Vec<&Value> = if author.is_empty() {
        all_commits.iter().collect()
    } else {
        let query = author.to_lowercase();
        all_commits
            .iter()
            .filter(|c| {
                let name = c["author_name"].as_str().unwrap_or("").to_lowercase();
                let email = c["author_email"].as_str().unwrap_or("").to_lowercase();
                name.contains(&query) || email.contains(&query)
            })
            .collect()
    };

    if commits.is_empty() {
        return "No commits found.".to_string();
    }

    if summary_only {
        // Compact: one line per commit
        let mut lines = vec![format!("{} commits (sha|date|author|title)", commits.len())];
        for c in &commits {
            let sha = c["short_id"].as_str().unwrap_or("?");
            let title = c["title"].as_str().unwrap_or("?");
            let author = c["author_name"].as_str().unwrap_or("?");
            // Date is what a scan is usually ordered and filtered by — without it every
            // interesting commit needs a second call just to place it in time.
            let date = c["committed_date"]
                .as_str()
                .and_then(|d| d.get(..10))
                .unwrap_or("?");
            lines.push(format!("{sha}|{date}|{author}|{title}"));
        }
        return lines.join("\n");
    }

    let mut by_author: BTreeMap<String, Vec<&&Value>> = BTreeMap::new();
    for c in &commits {
        let author = c["author_name"].as_str().unwrap_or("Unknown").to_string();
        by_author.entry(author).or_default().push(c);
    }

    let mut lines = vec![format!("**Found: {} commits**\n", commits.len())];
    lines.push("### By author".to_string());
    for (author, author_commits) in &by_author {
        lines.push(format!(
            "- **{}**: {} commits",
            author,
            author_commits.len()
        ));
    }
    lines.push(String::new());
    lines.push("### Commits".to_string());
    for c in &commits {
        let sha = c["short_id"].as_str().unwrap_or("?");
        let title = c["title"].as_str().unwrap_or("?");
        let author = c["author_name"].as_str().unwrap_or("?");
        let date = c["created_at"].as_str().unwrap_or("?");
        let date_short = date.get(..16).unwrap_or(date);
        lines.push(format!("- `{sha}` {title} — @{author} ({date_short})"));
    }
    lines.join("\n")
}

/// Get commit diff with smart filtering.
///
/// Modes:
/// - summary_only=true: file list + stats, no diff content (~10x smaller)
/// - file="path": only show diff for matching file
/// - compact=true: strip markdown formatting
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn get_commit_diff(
    client: &GitLabClient,
    project_id: &str,
    sha: &str,
    max_lines_per_file: usize,
    skip_generated: bool,
    summary_only: bool,
    file_filter: &str,
    compact: bool,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let commit: Value = client
        .get(
            &format!("/projects/{encoded}/repository/commits/{sha}"),
            &[],
        )
        .await?;

    let _title = commit["title"].as_str().unwrap_or("?");
    let author = commit["author_name"].as_str().unwrap_or("?");
    let date = commit["created_at"].as_str().unwrap_or("?");
    let message = commit["message"].as_str().unwrap_or("");
    let stats_add = commit["stats"]["additions"].as_u64().unwrap_or(0);
    let stats_del = commit["stats"]["deletions"].as_u64().unwrap_or(0);

    let diffs: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/repository/commits/{sha}/diff"),
            &[],
        )
        .await?;

    let (files, skipped) = process_diffs(&diffs, skip_generated, file_filter);

    let mut parts = if compact {
        vec![
            format!("{project_id}|{sha}|{author}|{date}"),
            message.to_string(),
            format!("+{stats_add}|-{stats_del}|{}f", diffs.len()),
            String::new(),
        ]
    } else {
        vec![
            format!("## Commit `{sha}` in {project_id}"),
            format!("**Author:** {author} | **Date:** {date}"),
            format!("**Message:** {message}"),
            format!(
                "**Stats:** +{stats_add} -{stats_del} in {} files",
                diffs.len()
            ),
            String::new(),
        ]
    };

    if summary_only {
        parts.extend(format_summary(&files, &skipped));
    } else {
        parts.extend(format_full_diffs(
            &files,
            &skipped,
            max_lines_per_file,
            compact,
        ));
    }

    let result = parts.join("\n");
    Ok(result)
}

/// Get MR changes (aggregated diff across all commits).
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn get_mr_changes(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
    max_lines_per_file: usize,
    skip_generated: bool,
    summary_only: bool,
    file_filter: &str,
    compact: bool,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let mr: Value = client
        .get(&format!("/projects/{encoded}/merge_requests/{mr_iid}"), &[])
        .await?;

    let title = mr["title"].as_str().unwrap_or("?");
    let author = mr["author"]["username"].as_str().unwrap_or("?");
    let source = mr["source_branch"].as_str().unwrap_or("?");
    let target = mr["target_branch"].as_str().unwrap_or("?");
    let state = mr["state"].as_str().unwrap_or("?");

    let changes_data: Value = client
        .get(
            &format!("/projects/{encoded}/merge_requests/{mr_iid}/changes"),
            &[],
        )
        .await?;

    let changes = changes_data["changes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let (files, skipped) = process_diffs(&changes, skip_generated, file_filter);

    let mut parts = if compact {
        vec![
            format!("{project_id}|!{mr_iid}|{title}|{state}"),
            format!("{author}|{source}→{target}|{}f", changes.len()),
            String::new(),
        ]
    } else {
        vec![
            format!("## {project_id} !{mr_iid}: {title}"),
            format!("**Author:** @{author} | **State:** {state}"),
            format!("**Branch:** {source} → {target}"),
            format!("**Files changed:** {}", changes.len()),
            String::new(),
        ]
    };

    if summary_only {
        parts.extend(format_summary(&files, &skipped));
    } else {
        parts.extend(format_full_diffs(
            &files,
            &skipped,
            max_lines_per_file,
            compact,
        ));
    }

    let result = parts.join("\n");
    Ok(result)
}

/// Fetch a file's decoded raw content at a ref, no formatting. Returns None on
/// any error (missing file, bad ref). Used by tooling that needs to parse the
/// file rather than display it.
pub(crate) async fn get_file_raw(
    client: &GitLabClient,
    project_id: &str,
    file_path: &str,
    ref_name: &str,
) -> Option<String> {
    let encoded_project = urlencoding::encode(project_id);
    let encoded_file = urlencoding::encode(file_path);
    let data: Value = client
        .get(
            &format!("/projects/{encoded_project}/repository/files/{encoded_file}"),
            &[("ref", ref_name)],
        )
        .await
        .ok()?;
    crate::tools::encoding::file_text(&data).ok()
}

/// Selected lines with their 1-based numbers, and the file's total line count.
type NumberedLines<'a> = (Vec<(usize, &'a str)>, usize);
/// Get file content at a specific ref.
/// Pick a 1-indexed, inclusive line window out of `content`.
///
/// Returns the selected lines with their original numbers plus the file's true line
/// count — the caller must always be able to say what it did **not** show. A window
/// past the end of the file is an error rather than an empty success: silently
/// returning nothing for line 900 of a 200-line file is the same
/// absence-reads-as-a-value failure this server keeps having to fix.
pub(crate) fn select_lines(
    content: &str,
    start: Option<usize>,
    end: Option<usize>,
) -> std::result::Result<NumberedLines<'_>, String> {
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    if start.is_none() && end.is_none() {
        return Ok((
            lines
                .into_iter()
                .enumerate()
                .map(|(i, l)| (i + 1, l))
                .collect(),
            total,
        ));
    }
    let s = start.unwrap_or(1);
    if s == 0 {
        return Err("`start_line` is 1-indexed; 0 is not a line.".to_string());
    }
    if s > total {
        return Err(format!(
            "`start_line` {s} is past the end of the file, which has {total} lines."
        ));
    }
    let e = end.unwrap_or(total).min(total);
    if e < s {
        return Err(format!("`end_line` {e} is before `start_line` {s}."));
    }
    Ok((
        lines[s - 1..e]
            .iter()
            .enumerate()
            .map(|(i, l)| (s + i, *l))
            .collect(),
        total,
    ))
}

#[allow(clippy::too_many_arguments)]
pub async fn get_file_content(
    client: &GitLabClient,
    project_id: &str,
    file_path: &str,
    ref_name: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
    pattern: &str,
) -> Result<String> {
    let encoded_project = urlencoding::encode(project_id);
    let encoded_file = urlencoding::encode(file_path);

    let data: Value = client
        .get(
            &format!("/projects/{encoded_project}/repository/files/{encoded_file}"),
            &[("ref", ref_name)],
        )
        .await?;

    let size = data["size"].as_u64().unwrap_or(0);
    let lang = detect_language(file_path);

    let content = crate::tools::encoding::file_text(&data)?;

    let total_lines = content.lines().count();
    let head = |note: String| {
        vec![
            format!("## {file_path}"),
            format!(
                "**Ref:** {ref_name} | **Size:** {size} bytes | **Lines:** {total_lines} | **Language:** {lang}"
            ),
            note,
        ]
    };

    // A pattern answers "where is X"; a line window answers "show me here". When
    // both are given the search wins, since a window would silently constrain it.
    if !pattern.is_empty() {
        let re = match regex::RegexBuilder::new(pattern)
            .case_insensitive(true)
            .build()
        {
            Ok(re) => re,
            Err(e) => {
                return Err(Error::user_input(format!(
                    "invalid pattern `{pattern}`: {e}"
                )));
            }
        };
        let (found, hits) = crate::tools::pipelines::grep_lines(&content, &re, 400);
        if found == 0 {
            return Ok(format!(
                "## {file_path}\n\n*No line matches `{pattern}` ({total_lines} lines searched).*"
            ));
        }
        let note = if hits.len() < found {
            format!(
                "*`{pattern}`: {found} matching lines of {total_lines}, showing {}*",
                hits.len()
            )
        } else {
            format!("*`{pattern}`: {found} matching lines of {total_lines}*")
        };
        let mut parts = head(note);
        parts.push(String::new());
        parts.push(format!("```{}", lang.to_lowercase()));
        for (n, l) in hits {
            parts.push(format!("{n}: {l}"));
        }
        parts.push("```".to_string());
        return Ok(parts.join("\n"));
    }

    let (selected, total) = match select_lines(&content, start_line, end_line) {
        Ok(v) => v,
        Err(msg) => return Err(Error::user_input(msg)),
    };
    let windowed = selected.len() < total;
    let note = if windowed {
        format!(
            "*Showing lines {}–{} of {total}.*",
            selected[0].0,
            selected[selected.len() - 1].0
        )
    } else {
        String::new()
    };

    let mut parts = head(note);
    parts.push(String::new());
    parts.push(format!("```{}", lang.to_lowercase()));
    if windowed {
        // Numbered, so a windowed read can be quoted by line without re-fetching.
        for (n, l) in &selected {
            parts.push(format!("{n}: {l}"));
        }
    } else {
        parts.push(content.clone());
    }
    parts.push("```".to_string());

    Ok(parts.join("\n"))
}

/// Get user activity (events) for the last N hours.
/// Fetch user events for a time window. Shared by get_user_activity and get_user_daily_report.
pub async fn fetch_user_events(
    client: &GitLabClient,
    user_id: u64,
    since_ts: i64,
) -> Result<Vec<Value>> {
    let all_events: Vec<Value> = client
        .get_all_pages(&format!("/users/{user_id}/events"), &[("sort", "desc")], 10)
        .await?;

    Ok(all_events
        .into_iter()
        .filter(|e| {
            e["created_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp() >= since_ts)
                .unwrap_or(false)
        })
        .collect())
}

/// Resolve project IDs to names via concurrent batch lookup.
pub async fn resolve_project_names(
    client: &GitLabClient,
    project_ids: &std::collections::BTreeSet<u64>,
) -> BTreeMap<u64, String> {
    use futures::future::join_all;

    let futures: Vec<_> = project_ids
        .iter()
        .map(|&pid| {
            let client = client.clone();
            async move {
                let cache_key = format!("project:{pid}");
                let name = client
                    .get_cached::<Value>(
                        &cache_key,
                        &format!("/projects/{pid}"),
                        &[("simple", "true")],
                        60,
                    )
                    .await
                    .ok()
                    .and_then(|proj| proj["path_with_namespace"].as_str().map(|s| s.to_string()))
                    .unwrap_or_else(|| "?".to_string());
                (pid, name)
            }
        })
        .collect();

    join_all(futures).await.into_iter().collect()
}

/// Per-day, per-project activity struct.
struct DayProjectStats {
    pushes: u64,
    commits: u64,
    merges: u64,
    mr_opened: u64,
    mr_merged: u64,
    mr_approved: u64,
    other_events: u64,
}

impl DayProjectStats {
    fn new() -> Self {
        Self {
            pushes: 0,
            commits: 0,
            merges: 0,
            mr_opened: 0,
            mr_merged: 0,
            mr_approved: 0,
            other_events: 0,
        }
    }
    fn total(&self) -> u64 {
        self.pushes + self.mr_opened + self.mr_merged + self.mr_approved + self.other_events
    }
}

/// Get developer activity with per-day, per-project breakdown.
pub async fn get_user_activity(
    client: &GitLabClient,
    username: &str,
    hours: u32,
) -> Result<String> {
    let cache_key = format!("user:{username}");
    let users: Vec<Value> = client
        .get_cached(&cache_key, "/users", &[("username", username)], 60)
        .await?;

    let user = users
        .first()
        .ok_or_else(|| Error::NotFound(format!("User @{username} not found")))?;
    let user_id = user["id"]
        .as_u64()
        .ok_or(Error::UserInput("User has no ID".into()))?;
    let display_name = user["name"].as_str().unwrap_or(username);

    let since = chrono::Utc::now() - chrono::Duration::hours(hours as i64);
    let events = fetch_user_events(client, user_id, since.timestamp()).await?;

    if events.is_empty() {
        return Ok(format!(
            "## @{username} ({display_name})\n**Period:** last {hours}h\n\nNo activity."
        ));
    }

    // Collect unique project IDs
    let mut project_ids: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    for e in &events {
        if let Some(pid) = e["project_id"].as_u64() {
            project_ids.insert(pid);
        }
    }

    // Resolve project names
    let project_names = resolve_project_names(client, &project_ids).await;

    // Aggregate: day → project → stats
    // Also aggregate totals
    let mut by_day: BTreeMap<String, BTreeMap<u64, DayProjectStats>> = BTreeMap::new();
    let mut total = DayProjectStats::new();

    for event in &events {
        let date = event["created_at"]
            .as_str()
            .and_then(|s| s.get(..10))
            .unwrap_or("?")
            .to_string();
        let pid = event["project_id"].as_u64().unwrap_or(0);
        let action = event["action_name"].as_str().unwrap_or("");
        let target_type = event["target_type"].as_str().unwrap_or("");

        let stats = by_day
            .entry(date)
            .or_default()
            .entry(pid)
            .or_insert_with(DayProjectStats::new);

        if action == "pushed to" || action == "pushed new" {
            let raw_count = event["push_data"]["commit_count"].as_u64().unwrap_or(1);
            // Detect merge commits: >20 commits in a single push is almost certainly a branch merge
            let is_merge = raw_count > 20;
            let display_count = if is_merge { 1 } else { raw_count };
            stats.pushes += 1;
            stats.commits += display_count;
            if is_merge {
                stats.merges += 1;
            }
            total.pushes += 1;
            total.commits += display_count;
            if is_merge {
                total.merges += 1;
            }
        } else if target_type == "MergeRequest" {
            match action {
                "opened" => {
                    stats.mr_opened += 1;
                    total.mr_opened += 1;
                }
                "accepted" => {
                    stats.mr_merged += 1;
                    total.mr_merged += 1;
                }
                "approved" => {
                    stats.mr_approved += 1;
                    total.mr_approved += 1;
                }
                _ => {
                    stats.other_events += 1;
                    total.other_events += 1;
                }
            }
        } else {
            stats.other_events += 1;
            total.other_events += 1;
        }
    }

    // Format output
    let mut lines = vec![
        format!("## @{username} ({display_name})"),
        format!(
            "**Period:** last {hours}h | **Events:** {} | **Projects:** {}",
            events.len(),
            project_ids.len()
        ),
        format!(
            "**Totals:** {} pushes ({} commits, {} branch merges), {} MRs opened, {} merged, {} approved",
            total.pushes,
            total.commits,
            total.merges,
            total.mr_opened,
            total.mr_merged,
            total.mr_approved
        ),
        String::new(),
    ];

    // Per-day breakdown (newest first)
    for (day, projects) in by_day.iter().rev() {
        let day_total: u64 = projects.values().map(|s| s.total()).sum();
        let day_commits: u64 = projects.values().map(|s| s.commits).sum();
        lines.push(format!(
            "### {day} ({day_total} events, {day_commits} commits)"
        ));

        for (pid, stats) in projects {
            let proj_name = project_names
                .get(pid)
                .map(|s| s.as_str())
                .unwrap_or("unknown");
            // Short name: last 2 path segments
            let short = proj_name
                .rsplit('/')
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("/");

            let mut parts = Vec::new();
            if stats.pushes > 0 {
                let merge_note = if stats.merges > 0 {
                    format!(" + {} branch merge", stats.merges)
                } else {
                    String::new()
                };
                parts.push(format!(
                    "{} pushes ({} commits{})",
                    stats.pushes, stats.commits, merge_note
                ));
            }
            if stats.mr_opened > 0 {
                parts.push(format!("{} MR opened", stats.mr_opened));
            }
            if stats.mr_merged > 0 {
                parts.push(format!("{} MR merged", stats.mr_merged));
            }
            if stats.mr_approved > 0 {
                parts.push(format!("{} MR approved", stats.mr_approved));
            }
            if stats.other_events > 0 {
                parts.push(format!("{} other", stats.other_events));
            }

            lines.push(format!("- **{}**: {}", short, parts.join(", ")));
        }
        lines.push(String::new());
    }

    Ok(lines.join("\n"))
}

/// Get team activity — multiple users in one call.
pub async fn get_team_activity(
    client: &GitLabClient,
    usernames: &[&str],
    hours: u32,
) -> Result<String> {
    let since = chrono::Utc::now() - chrono::Duration::hours(hours as i64);
    let since_ts = since.timestamp();

    struct UserSummary {
        display_name: String,
        events: u64,
        pushes: u64,
        commits: u64,
        merges: u64,
        mr_opened: u64,
        mr_merged: u64,
        mr_approved: u64,
        projects: std::collections::BTreeSet<String>,
    }

    let mut all_project_ids: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();

    // Resolve all users and fetch events concurrently
    let user_futures: Vec<_> = usernames
        .iter()
        .map(|&username| {
            let client = client.clone();
            async move {
                let cache_key = format!("user:{username}");
                let users: Vec<serde_json::Value> = client
                    .get_cached(&cache_key, "/users", &[("username", username)], 60)
                    .await?;

                let Some(user) = users.first() else {
                    return Ok(None);
                };
                let Some(user_id) = user["id"].as_u64() else {
                    return Ok(None);
                };
                let display_name = user["name"].as_str().unwrap_or(username).to_string();

                let events = fetch_user_events(&client, user_id, since_ts).await?;

                Ok(Some((username.to_string(), display_name, events)))
            }
        })
        .collect();

    let results = futures::future::join_all(user_futures).await;

    let mut fan = crate::error::FanOut::default();
    let found: Vec<_> = results
        .into_iter()
        .filter_map(|r: Result<Option<_>>| fan.take(r).flatten())
        .collect();
    let warning = fan.finish("user lookups")?;

    let mut user_summaries: Vec<(String, UserSummary)> = Vec::new();
    for result in found {
        let (username, display_name, events) = result;
        let mut summary = UserSummary {
            display_name,
            events: events.len() as u64,
            pushes: 0,
            commits: 0,
            merges: 0,
            mr_opened: 0,
            mr_merged: 0,
            mr_approved: 0,
            projects: std::collections::BTreeSet::new(),
        };

        for event in &events {
            let action = event["action_name"].as_str().unwrap_or("");
            let target_type = event["target_type"].as_str().unwrap_or("");

            if let Some(pid) = event["project_id"].as_u64() {
                summary.projects.insert(pid.to_string());
                all_project_ids.insert(pid);
            }

            if action == "pushed to" || action == "pushed new" {
                let raw = event["push_data"]["commit_count"].as_u64().unwrap_or(1);
                let is_merge = raw > 20;
                summary.pushes += 1;
                summary.commits += if is_merge { 1 } else { raw };
                if is_merge {
                    summary.merges += 1;
                }
            } else if target_type == "MergeRequest" {
                match action {
                    "opened" => summary.mr_opened += 1,
                    "accepted" => summary.mr_merged += 1,
                    "approved" => summary.mr_approved += 1,
                    _ => {}
                }
            }
        }

        user_summaries.push((username, summary));
    }

    if user_summaries.is_empty() {
        return Ok("No users found.".to_string());
    }

    // Resolve project names
    let project_names = resolve_project_names(client, &all_project_ids).await;

    // Format
    let total_events: u64 = user_summaries.iter().map(|(_, s)| s.events).sum();
    let total_commits: u64 = user_summaries.iter().map(|(_, s)| s.commits).sum();

    let mut lines = vec![
        format!(
            "## Team Activity ({} members, last {hours}h)",
            user_summaries.len()
        ),
        format!(
            "**Total:** {total_events} events, {total_commits} commits, {} projects\n",
            all_project_ids.len()
        ),
        "| Developer | Events | Commits | MRs opened | MRs merged | Approved | Projects |"
            .to_string(),
        "|-----------|--------|---------|------------|------------|----------|----------|"
            .to_string(),
    ];

    // Sort by events descending
    user_summaries.sort_by_key(|x| std::cmp::Reverse(x.1.events));

    for (username, s) in &user_summaries {
        let proj_names: Vec<String> = s
            .projects
            .iter()
            .filter_map(|pid_str| {
                pid_str.parse::<u64>().ok().and_then(|pid| {
                    project_names
                        .get(&pid)
                        .map(|name| name.rsplit('/').next().unwrap_or(name).to_string())
                })
            })
            .collect();

        let proj_str = if proj_names.is_empty() {
            "–".to_string()
        } else {
            proj_names.join(", ")
        };

        lines.push(format!(
            "| @{} ({}) | {} | {} | {} | {} | {} | {} |",
            username,
            s.display_name,
            s.events,
            s.commits,
            s.mr_opened,
            s.mr_merged,
            s.mr_approved,
            proj_str
        ));
    }

    // Flag inactive users
    let inactive: Vec<&str> = user_summaries
        .iter()
        .filter(|(_, s)| s.events == 0)
        .map(|(u, _)| u.as_str())
        .collect();

    if !inactive.is_empty() {
        lines.push(String::new());
        lines.push(format!("**Inactive:** {}", inactive.join(", ")));
    }

    if let Some(w) = warning {
        lines.insert(0, w);
    }
    Ok(lines.join("\n"))
}

/// Get activity for all members of a GitLab group.
pub async fn get_group_activity(
    client: &GitLabClient,
    group_path: &str,
    hours: u32,
    include_commit_messages: bool,
) -> Result<String> {
    // Get group members
    let path = format!("/groups/{}/members", urlencoding::encode(group_path));
    let members: Vec<Value> = client.get(&path, &[("per_page", "100")]).await?;

    if members.is_empty() {
        return Ok(format!("No members found in group {group_path}"));
    }

    let since = chrono::Utc::now() - chrono::Duration::hours(hours as i64);
    let since_ts = since.timestamp();

    let mut lines = vec![format!(
        "**Group activity: {group_path}**\nPeriod: last {hours}h\n"
    )];
    let mut total_commits = 0u64;
    let mut total_mrs = 0u64;
    let mut active_count = 0u32;

    // Fetch all members' events concurrently (same pattern as get_team_activity).
    let member_futures: Vec<_> = members
        .iter()
        .filter_map(|member| {
            let username = member["username"].as_str()?.to_string();
            let name = member["name"].as_str().unwrap_or(&username).to_string();
            let user_id = member["id"].as_u64()?;

            // Skip bots
            if username.contains("bot") || username.starts_with("group_") {
                return None;
            }

            let client = client.clone();
            Some(async move {
                let events = fetch_user_events(&client, user_id, since_ts)
                    .await
                    .or_default_logged();
                (username, name, events)
            })
        })
        .collect();

    let results = futures::future::join_all(member_futures).await;

    for (username, name, events) in results {
        if events.is_empty() {
            lines.push(format!("- @{username} ({name}): no activity"));
            continue;
        }

        active_count += 1;
        let mut commits = 0u64;
        let mut mrs_opened = 0u64;
        let mut mrs_merged = 0u64;
        let mut project_ids: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
        // Head-commit titles from push events (already in the events payload —
        // no extra API calls). One entry per push: "branch: title".
        let mut push_titles: Vec<String> = Vec::new();

        for event in &events {
            let action = event["action_name"].as_str().unwrap_or("");
            let target_type = event["target_type"].as_str().unwrap_or("");
            let project_id = event["project_id"].as_u64().unwrap_or(0);

            if action == "pushed to" || action == "pushed new" {
                let push_commits = event["push_data"]["commit_count"].as_u64().unwrap_or(0);
                commits += push_commits;
                if include_commit_messages
                    && let Some(title) = event["push_data"]["commit_title"].as_str()
                {
                    let branch = event["push_data"]["ref"].as_str().unwrap_or("?");
                    push_titles.push(format!("{branch}: {title}"));
                }
            }
            if target_type == "MergeRequest" {
                if action == "opened" {
                    mrs_opened += 1;
                }
                if action == "accepted" {
                    mrs_merged += 1;
                }
            }
            if project_id > 0 {
                project_ids.insert(project_id);
            }
        }

        // Resolve project names
        let project_names = resolve_project_names(client, &project_ids).await;
        let proj_list: Vec<&str> = project_names.values().map(|s| s.as_str()).collect();

        total_commits += commits;
        total_mrs += mrs_opened;

        lines.push(format!(
            "- @{username} ({name}): {commits} commits, {mrs_opened} MRs opened, {mrs_merged} merged | {}",
            if proj_list.is_empty() { "\u{2013}".to_string() } else { proj_list.join(", ") }
        ));

        // Indented head-commit titles under the member line (cap 10, newest first —
        // events arrive newest-first). Enough for text correlation (issue IDs etc.)
        // without per-project commit fetches.
        if include_commit_messages && !push_titles.is_empty() {
            let total = push_titles.len();
            for t in push_titles.iter().take(10) {
                lines.push(format!("    · {t}"));
            }
            if total > 10 {
                lines.push(format!("    · … {} more pushes", total - 10));
            }
        }
    }

    lines.insert(
        1,
        format!(
            "Active: {active_count}/{} members | {total_commits} commits, {total_mrs} MRs\n",
            members
                .iter()
                .filter(|m| !m["username"].as_str().unwrap_or("").contains("bot"))
                .count()
        ),
    );

    Ok(lines.join("\n"))
}

/// List projects in a GitLab group (with subgroups).
pub async fn list_group_projects(
    client: &GitLabClient,
    group_path: &str,
    max_results: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(group_path);

    // `max_results` is a cap, not a page size — GitLab clamps per_page to 100,
    // so paginate via get_all_pages and truncate. Without this, groups with
    // >100 projects were silently cut off despite "list all projects".
    let cap = (max_results as usize).max(1);
    let max_pages = cap.div_ceil(100).min(20); // hard ceiling: 2000 projects
    let mut projects: Vec<Value> = client
        .get_all_pages(
            &format!("/groups/{encoded}/projects"),
            &[
                ("include_subgroups", "true"),
                ("order_by", "last_activity_at"),
                ("sort", "desc"),
            ],
            max_pages,
        )
        .await?;

    if projects.is_empty() {
        return Ok(format!("No projects found in group '{group_path}'."));
    }

    let capped = projects.len() > cap;
    projects.truncate(cap);
    let suffix = if capped {
        " (capped — pass a higher per_page for more)"
    } else {
        ""
    };
    let mut lines = vec![format!(
        "**Group '{group_path}': {} projects{suffix}**\n",
        projects.len()
    )];
    for p in &projects {
        let name = p["path_with_namespace"].as_str().unwrap_or("?");
        let id = p["id"].as_u64().unwrap_or(0);
        let last_activity = p["last_activity_at"].as_str().unwrap_or("?");
        let date_short = if last_activity.len() > 10 {
            &last_activity[..10]
        } else {
            last_activity
        };
        lines.push(format!("- **{name}** (id: {id}) last: {date_short}"));
    }
    Ok(lines.join("\n"))
}

/// Compare multiple developers' performance in a project over a given period.
pub async fn compare_developers(
    client: &GitLabClient,
    project_id: &str,
    usernames: &[&str],
    days: u32,
    summary_only: bool,
) -> Result<String> {
    use futures::future::join_all;

    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    // Support comma-separated project IDs
    let projects: Vec<&str> = project_id
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    struct DevStats {
        username: String,
        mrs_opened: u64,
        mrs_merged: u64,
        mrs_reviewed: u64,
        reviewed_authors: BTreeMap<String, u64>,
        approvals_given: u64,
        avg_merge_hours: f64,
        mr_comments: u64,
        commits: u64,
        additions: u64,
        deletions: u64,
        files_changed: u64,
        mr_sizes: (u64, u64, u64),
    }

    let futures: Vec<_> = usernames.iter().map(|&username| {
        let client = client.clone();
        let since = since.clone();
        let projects = projects.clone();
        async move {
            let mut fan = crate::error::FanOut::default();
            let mut total_opened: u64 = 0;
            let mut total_merged_count: u64 = 0;
            let mut total_reviewed_count: u64 = 0;
            let mut all_reviewed_authors: BTreeMap<String, u64> = BTreeMap::new();
            let mut all_merge_hours: Vec<f64> = Vec::new();
            let mut total_additions: u64 = 0;
            let mut total_deletions: u64 = 0;
            let mut total_files: u64 = 0;
            let mut mr_small: u64 = 0;
            let mut mr_medium: u64 = 0;
            let mut mr_large: u64 = 0;
            let mut total_approvals: u64 = 0;
            let mut total_comments: u64 = 0;
            let mut total_commits: u64 = 0;

            for proj in &projects {
                let encoded_project = urlencoding::encode(proj);
                let mr_path = format!("/projects/{encoded_project}/merge_requests");

                // 1) Fetch opened MRs by this author
                let opened_mrs = client.get::<Vec<Value>>(&mr_path, &[
                    ("author_username", username),
                    ("state", "opened"),
                    ("created_after", &since),
                    ("per_page", "100"),
                ]).await;
                let opened_mrs: Vec<Value> = fan.take(opened_mrs).unwrap_or_default();
                total_opened += opened_mrs.len() as u64;

                // 2) Fetch merged MRs by this author
                let merged_mrs = client.get::<Vec<Value>>(&mr_path, &[
                    ("author_username", username),
                    ("state", "merged"),
                    ("created_after", &since),
                    ("per_page", "100"),
                ]).await;
                let merged_mrs: Vec<Value> = fan.take(merged_mrs).unwrap_or_default();
                total_merged_count += merged_mrs.len() as u64;

                // 3) Fetch MRs where this user is reviewer (merged)
                let reviewed_mrs = client.get::<Vec<Value>>(&mr_path, &[
                    ("reviewer_username", username),
                    ("state", "merged"),
                    ("created_after", &since),
                    ("per_page", "100"),
                ]).await;
                let reviewed_mrs: Vec<Value> = fan.take(reviewed_mrs).unwrap_or_default();
                total_reviewed_count += reviewed_mrs.len() as u64;

                // 4) Calculate avg merge time + LOC/files from merged MRs
                for mr in &merged_mrs {
                    let created = mr["created_at"].as_str().unwrap_or("");
                    let merged = mr["merged_at"].as_str().unwrap_or("");
                    let created_dt = chrono::DateTime::parse_from_rfc3339(created).ok();
                    let merged_dt = chrono::DateTime::parse_from_rfc3339(merged).ok();
                    if let (Some(c), Some(m)) = (created_dt, merged_dt) {
                        all_merge_hours.push((m - c).num_minutes() as f64 / 60.0);
                    }

                    let mr_iid = mr["iid"].as_u64().unwrap_or(0);
                    if mr_iid > 0 {
                        let changes: std::result::Result<Value, _> = client
                            .get(
                                &format!("/projects/{encoded_project}/merge_requests/{mr_iid}/changes"),
                                &[("access_raw_diffs", "true")],
                            )
                            .await;
                        if let Ok(detail) = changes
                            && let Some(files) = detail["changes"].as_array() {
                                let file_count = files.len() as u64;
                                total_files += file_count;
                                match file_count {
                                    0..=9 => mr_small += 1,
                                    10..=50 => mr_medium += 1,
                                    _ => mr_large += 1,
                                }
                                for f in files {
                                    let diff = f["diff"].as_str().unwrap_or("");
                                    for line in diff.lines() {
                                        if line.starts_with('+') && !line.starts_with("+++") {
                                            total_additions += 1;
                                        } else if line.starts_with('-') && !line.starts_with("---") {
                                            total_deletions += 1;
                                        }
                                    }
                                }
                            }
                    }
                }

                // 5) Build review matrix
                for mr in &reviewed_mrs {
                    let author = mr["author"]["username"].as_str().unwrap_or("?").to_string();
                    *all_reviewed_authors.entry(author).or_insert(0) += 1;
                }

                // 6) Count approvals/comments/commits via events API
                // Only fetch events once (for the first project), then filter across all projects
                if proj == projects.first().unwrap() {
                    let cache_key = format!("user:{username}");
                    let users: Vec<Value> = client
                        .get_cached(&cache_key, "/users", &[("username", username)], 60)
                        .await
                        .or_default_logged();

                    let user_id = users.first().and_then(|u| u["id"].as_u64()).unwrap_or(0);
                    let since_ts = (chrono::Utc::now() - chrono::Duration::days(days as i64)).timestamp();
                    let events = if user_id > 0 {
                        fetch_user_events(&client, user_id, since_ts).await.or_default_logged()
                    } else {
                        Vec::new()
                    };

                    // Resolve all project numeric IDs for filtering
                    let mut project_numeric_ids: Vec<u64> = Vec::new();
                    for p in &projects {
                        let enc = urlencoding::encode(p);
                        let info: Option<Value> = client
                            .get_cached(
                                &format!("project_info:{enc}"),
                                &format!("/projects/{enc}"),
                                &[("simple", "true")],
                                60,
                            )
                            .await
                            .ok();
                        if let Some(id) = info.as_ref().and_then(|v| v["id"].as_u64()) {
                            project_numeric_ids.push(id);
                        }
                    }

                    for event in &events {
                        let event_pid = event["project_id"].as_u64();
                        if !project_numeric_ids.is_empty()
                            && let Some(epid) = event_pid
                                && !project_numeric_ids.contains(&epid) {
                                    continue;
                                }

                        let action = event["action_name"].as_str().unwrap_or("");
                        let target_type = event["target_type"].as_str().unwrap_or("");

                        match (action, target_type) {
                            ("approved", "MergeRequest") => total_approvals += 1,
                            ("commented on", "MergeRequest") => total_comments += 1,
                            ("pushed to", _) | ("pushed new", _) => {
                                let raw = event["push_data"]["commit_count"].as_u64().unwrap_or(1);
                                let count = if raw > 20 { 1 } else { raw };
                                total_commits += count;
                            }
                            _ => {}
                        }
                    }
                }
            }

            let avg_merge = if all_merge_hours.is_empty() {
                0.0
            } else {
                all_merge_hours.iter().sum::<f64>() / all_merge_hours.len() as f64
            };

            (fan, DevStats {
                username: username.to_string(),
                mrs_opened: total_opened,
                mrs_merged: total_merged_count,
                mrs_reviewed: total_reviewed_count,
                reviewed_authors: all_reviewed_authors,
                approvals_given: total_approvals,
                avg_merge_hours: avg_merge,
                mr_comments: total_comments,
                commits: total_commits,
                additions: total_additions,
                deletions: total_deletions,
                files_changed: total_files,
                mr_sizes: (mr_small, mr_medium, mr_large),
            })
        }
    }).collect();

    let mut fan = crate::error::FanOut::default();
    let results: Vec<DevStats> = join_all(futures)
        .await
        .into_iter()
        .map(|(f, stats)| {
            fan.absorb(f);
            stats
        })
        .collect();
    let warning = fan.finish("merge-request lookups")?.unwrap_or_default();

    if summary_only {
        let mut lines: Vec<String> = Vec::new();
        for s in &results {
            let merge_str = if s.mrs_merged == 0 {
                "–".to_string()
            } else {
                format!("{:.1}h avg merge", s.avg_merge_hours)
            };
            lines.push(format!(
                "@{}: {} commits, +{}/-{} LOC, {} MRs merged, {} reviewed, {}",
                s.username,
                s.commits,
                s.additions,
                s.deletions,
                s.mrs_merged,
                s.mrs_reviewed,
                merge_str
            ));
        }
        return Ok(format!("{warning}{}", lines.join("\n")));
    }

    // Resolve project display name(s)
    let project_label = if projects.len() == 1 {
        let encoded_project = urlencoding::encode(projects[0]);
        client
            .get_cached::<Value>(
                &format!("project_info:{encoded_project}"),
                &format!("/projects/{encoded_project}"),
                &[("simple", "true")],
                60,
            )
            .await
            .ok()
            .and_then(|p| p["path_with_namespace"].as_str().map(|s| s.to_string()))
            .unwrap_or_else(|| project_id.to_string())
    } else {
        format!("{} projects", projects.len())
    };

    // Build markdown table
    let mut header = "| Metric".to_string();
    for stats in &results {
        let _ = write!(header, " | @{}", stats.username);
    }
    header.push_str(" |");

    let mut separator = "|--------".to_string();
    for _ in &results {
        separator.push_str("|-------");
    }
    separator.push('|');

    type Metric = (&'static str, Box<dyn Fn(&DevStats) -> String>);
    let metrics: Vec<Metric> = vec![
        ("Commits", Box::new(|s: &DevStats| s.commits.to_string())),
        (
            "Lines added",
            Box::new(|s: &DevStats| format!("+{}", s.additions)),
        ),
        (
            "Lines deleted",
            Box::new(|s: &DevStats| format!("-{}", s.deletions)),
        ),
        (
            "Files changed",
            Box::new(|s: &DevStats| s.files_changed.to_string()),
        ),
        (
            "MRs opened",
            Box::new(|s: &DevStats| s.mrs_opened.to_string()),
        ),
        (
            "MRs merged",
            Box::new(|s: &DevStats| s.mrs_merged.to_string()),
        ),
        (
            "MR sizes (S/M/L)",
            Box::new(|s: &DevStats| format!("{}/{}/{}", s.mr_sizes.0, s.mr_sizes.1, s.mr_sizes.2)),
        ),
        (
            "MRs reviewed",
            Box::new(|s: &DevStats| s.mrs_reviewed.to_string()),
        ),
        (
            "Approvals given",
            Box::new(|s: &DevStats| s.approvals_given.to_string()),
        ),
        (
            "Avg merge time",
            Box::new(|s: &DevStats| {
                if s.mrs_merged == 0 {
                    "–".to_string()
                } else {
                    format!("{:.1}h", s.avg_merge_hours)
                }
            }),
        ),
        (
            "Comments on MRs",
            Box::new(|s: &DevStats| s.mr_comments.to_string()),
        ),
    ];

    let mut lines = vec![
        format!(
            "## Developer Comparison: {} (last {} days)\n",
            project_label, days
        ),
        header,
        separator,
    ];

    for (metric_name, formatter) in &metrics {
        let mut row = format!("| {metric_name}");
        for stats in &results {
            let _ = write!(row, " | {}", formatter(stats));
        }
        row.push_str(" |");
        lines.push(row);
    }

    // Review matrix
    let all_usernames: Vec<&str> = results.iter().map(|s| s.username.as_str()).collect();
    let has_reviews = results.iter().any(|s| !s.reviewed_authors.is_empty());
    if has_reviews {
        lines.push(String::new());
        lines.push("### Review Matrix (who reviewed whom)\n".to_string());
        let mut matrix_header = "| Reviewer \\ Author".to_string();
        for u in &all_usernames {
            let _ = write!(matrix_header, " | @{u}");
        }
        matrix_header.push_str(" |");
        lines.push(matrix_header);

        let mut matrix_sep = "|---".to_string();
        for _ in &all_usernames {
            matrix_sep.push_str("|---");
        }
        matrix_sep.push('|');
        lines.push(matrix_sep);

        for reviewer in &results {
            let mut row = format!("| @{}", reviewer.username);
            for author_name in &all_usernames {
                let count = reviewer.reviewed_authors.get(*author_name).unwrap_or(&0);
                let cell = if *count == 0 {
                    "–".to_string()
                } else {
                    count.to_string()
                };
                let _ = write!(row, " | {cell}");
            }
            row.push_str(" |");
            lines.push(row);
        }
    }

    Ok(format!("{warning}{}", lines.join("\n")))
}

/// Identify code hotspots: files that change most frequently in recent history.
pub async fn get_code_hotspots(
    client: &GitLabClient,
    project_id: &str,
    days: u32,
    branch: &str,
    summary_only: bool,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let mut params: Vec<(&str, &str)> = vec![("since", &since)];
    if !branch.is_empty() {
        params.push(("ref_name", branch));
    }

    // Fetch recent commits
    let commits: Vec<Value> = client
        .get_all_pages(
            &format!("/projects/{encoded}/repository/commits"),
            &params,
            5, // max 5 pages = 500 commits
        )
        .await?;

    if commits.is_empty() {
        return Ok(format!("No commits found in the last {days} days."));
    }

    // For each commit, get the diff stats and count file changes.
    // Fetch diffs concurrently in batches of 10 to parallelize I/O.
    let mut file_changes: BTreeMap<String, (u32, String)> = BTreeMap::new(); // path -> (count, last_author)

    // Pre-extract (sha, author) pairs from commits that have an id.
    let commit_meta: Vec<(String, String)> = commits
        .iter()
        .filter_map(|c| {
            let sha = c["id"].as_str()?.to_string();
            let author = c["author_name"].as_str().unwrap_or("?").to_string();
            Some((sha, author))
        })
        .collect();

    for chunk in commit_meta.chunks(10) {
        let futs: Vec<_> = chunk
            .iter()
            .map(|(sha, author)| {
                let client = client.clone();
                let encoded = encoded.to_string();
                let sha = sha.clone();
                let author = author.clone();
                async move {
                    let diff_path = format!("/projects/{encoded}/repository/commits/{sha}/diff");
                    let diffs: std::result::Result<Vec<Value>, _> =
                        client.get(&diff_path, &[("per_page", "100")]).await;
                    (author, diffs)
                }
            })
            .collect();

        let results = futures::future::join_all(futs).await;

        for (author, diffs) in results {
            if let Ok(diffs) = diffs {
                for d in &diffs {
                    let file_path = d["new_path"]
                        .as_str()
                        .or(d["old_path"].as_str())
                        .unwrap_or("?");

                    // Skip generated/lock files
                    if should_skip_file(file_path) {
                        continue;
                    }

                    let entry = file_changes
                        .entry(file_path.to_string())
                        .or_insert((0, String::new()));
                    entry.0 += 1;
                    entry.1 = author.clone(); // last modifier
                }
            }
        }
    }

    if file_changes.is_empty() {
        return Ok(format!(
            "No file changes found in {days} days ({} commits scanned).",
            commits.len()
        ));
    }

    // Sort by change count descending
    let mut sorted: Vec<(String, u32, String)> = file_changes
        .into_iter()
        .map(|(path, (count, author))| (path, count, author))
        .collect();
    sorted.sort_by_key(|x| std::cmp::Reverse(x.1));

    // Take top 20
    let top = sorted.into_iter().take(20).collect::<Vec<_>>();

    if summary_only {
        let hot_count = top.iter().filter(|(_, count, _)| *count > 5).count();
        let top_str = top
            .first()
            .map(|(path, count, _)| format!("top hotspot {path} ({count} changes)"))
            .unwrap_or_else(|| "no hotspots".to_string());
        return Ok(format!(
            "{project_id}: {top_str}. {hot_count} files changed >5 times."
        ));
    }

    let mut lines = vec![
        format!(
            "**Code Hotspots** — {project_id} (last {days} days, {} commits)\n",
            commits.len()
        ),
        "| # | File | Changes | Last Modified By |".to_string(),
        "|---|------|---------|------------------|".to_string(),
    ];

    for (i, (path, count, author)) in top.iter().enumerate() {
        lines.push(format!("| {} | `{path}` | {count} | @{author} |", i + 1));
    }

    Ok(lines.join("\n"))
}

/// Get the branches and tags that contain a specific commit.
/// Lines of blame shown at most; a window keeps the answer readable and cheap.
const BLAME_MAX_LINES: usize = 300;
/// Window used when only a start line is given.
const BLAME_DEFAULT_WINDOW: u32 = 100;

/// Who last changed each line of a file, and in which commit — over the API, so
/// answering "why is this line like this" needs no local clone.
pub async fn get_blame(
    client: &GitLabClient,
    project_id: &str,
    file_path: &str,
    ref_name: &str,
    start_line: Option<u32>,
    end_line: Option<u32>,
) -> Result<String> {
    let range = blame_range(start_line, end_line)?;
    let ref_param = if ref_name.is_empty() {
        "HEAD"
    } else {
        ref_name
    };
    let (start_s, end_s);
    let mut params: Vec<(&str, &str)> = vec![("ref", ref_param)];
    if let Some((start, end)) = range {
        start_s = start.to_string();
        end_s = end.to_string();
        params.push(("range[start]", &start_s));
        params.push(("range[end]", &end_s));
    }
    let chunks: Vec<Value> = client
        .get(
            &format!(
                "/projects/{}/repository/files/{}/blame",
                urlencoding::encode(project_id),
                urlencoding::encode(file_path)
            ),
            &params,
        )
        .await?;
    let first_line = range.map_or(1, |(start, _)| start as usize);
    Ok(render_blame(file_path, ref_param, first_line, &chunks))
}

/// Validate the requested window. Only a start → a default-size window from it.
pub(crate) fn blame_range(start: Option<u32>, end: Option<u32>) -> Result<Option<(u32, u32)>> {
    match (start, end) {
        (None, None) => Ok(None),
        (Some(0), _) | (_, Some(0)) => Err(Error::user_input("line numbers start at 1.")),
        (Some(s), None) => Ok(Some((s, s + BLAME_DEFAULT_WINDOW - 1))),
        (None, Some(e)) => Ok(Some((1, e))),
        (Some(s), Some(e)) if e < s => Err(Error::user_input(format!(
            "end_line {e} is before start_line {s}."
        ))),
        (Some(s), Some(e)) => Ok(Some((s, e))),
    }
}

/// Blame chunks as returned by GitLab, rendered with line numbers and an author roll-up.
pub(crate) fn render_blame(
    file_path: &str,
    ref_name: &str,
    first_line: usize,
    chunks: &[Value],
) -> String {
    if chunks.is_empty() {
        return format!(
            "No blame for `{file_path}` at `{ref_name}` — empty file or a range past its end."
        );
    }
    let mut per_author: BTreeMap<String, usize> = BTreeMap::new();
    let mut body: Vec<String> = Vec::new();
    let mut line_no = first_line;
    let mut shown = 0usize;
    let mut total = 0usize;
    for chunk in chunks {
        let commit = &chunk["commit"];
        let lines: Vec<&str> = chunk["lines"]
            .as_array()
            .map(|a| a.iter().map(|l| l.as_str().unwrap_or("")).collect())
            .unwrap_or_default();
        let author = commit["author_name"].as_str().unwrap_or("?");
        *per_author.entry(author.to_string()).or_default() += lines.len();
        total += lines.len();
        if shown < BLAME_MAX_LINES {
            let sha = commit["id"].as_str().unwrap_or("?");
            let date = commit["authored_date"]
                .as_str()
                .and_then(|d| d.get(..10))
                .unwrap_or("?");
            let subject = commit["message"]
                .as_str()
                .unwrap_or("")
                .lines()
                .next()
                .unwrap_or("");
            body.push(format!(
                "`{}` {date} {author} — {subject}",
                sha.get(..8).unwrap_or(sha)
            ));
            for l in &lines {
                if shown < BLAME_MAX_LINES {
                    body.push(format!("{line_no:>5} │ {l}"));
                    shown += 1;
                }
                line_no += 1;
            }
        } else {
            line_no += lines.len();
        }
    }
    let last_line = line_no - 1;
    let mut authors: Vec<(String, usize)> = per_author.into_iter().collect();
    authors.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let roll_up = authors
        .iter()
        .map(|(a, n)| format!("{a} {n} ({:.0}%)", *n as f64 / total.max(1) as f64 * 100.0))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = vec![
        format!("**Blame `{file_path}`** at `{ref_name}` — lines {first_line}–{last_line}"),
        format!("Authors: {roll_up}"),
        String::new(),
    ];
    out.extend(body);
    if shown < total {
        out.push(format!(
            "\n_Showing {shown} of {total} lines — pass start_line/end_line for the rest._"
        ));
    }
    out.join("\n")
}

/// The common ancestor of two or more refs — where they diverged.
pub async fn get_merge_base(
    client: &GitLabClient,
    project_id: &str,
    refs: &[String],
) -> Result<String> {
    if refs.len() < 2 {
        return Err(Error::user_input(
            "a merge base needs at least two refs (comma-separated).",
        ));
    }
    let params: Vec<(&str, &str)> = refs.iter().map(|r| ("refs[]", r.as_str())).collect();
    let commit: Value = client
        .get(
            &format!(
                "/projects/{}/repository/merge_base",
                urlencoding::encode(project_id)
            ),
            &params,
        )
        .await?;
    Ok(render_merge_base(refs, &commit))
}

pub(crate) fn render_merge_base(refs: &[String], commit: &Value) -> String {
    let sha = commit["id"].as_str().unwrap_or("?");
    format!(
        "**Merge base of {}:** `{}` ({}) by {} — {}\n\n_Changes since then: `compare_branches` from this commit to each ref._",
        refs.iter()
            .map(|r| format!("`{r}`"))
            .collect::<Vec<_>>()
            .join(", "),
        sha.get(..8).unwrap_or(sha),
        commit["committed_date"]
            .as_str()
            .and_then(|d| d.get(..10))
            .unwrap_or("?"),
        commit["author_name"].as_str().unwrap_or("?"),
        commit["title"].as_str().unwrap_or(""),
    )
}

pub async fn get_commit_refs(client: &GitLabClient, project_id: &str, sha: &str) -> Result<String> {
    let path = format!(
        "/projects/{}/repository/commits/{}/refs",
        urlencoding::encode(project_id),
        urlencoding::encode(sha)
    );

    let refs: Vec<Value> = client
        .get(&path, &[("type", "all"), ("per_page", "100")])
        .await?;

    if refs.is_empty() {
        return Ok(format!("No refs contain commit `{sha}` in {project_id}."));
    }

    let mut branches: Vec<&str> = Vec::new();
    let mut tags: Vec<&str> = Vec::new();

    for r in &refs {
        let kind = r["type"].as_str().unwrap_or("");
        let name = r["name"].as_str().unwrap_or("");
        if name.is_empty() {
            continue;
        }
        match kind {
            "branch" => branches.push(name),
            "tag" => tags.push(name),
            _ => {}
        }
    }

    branches.sort();
    tags.sort();

    let mut lines = vec![
        format!("**Refs containing `{sha}`** in {project_id}"),
        format!("Branches: {} | Tags: {}", branches.len(), tags.len()),
        String::new(),
    ];

    if !branches.is_empty() {
        lines.push("### Branches".to_string());
        for b in &branches {
            lines.push(format!("- `{b}`"));
        }
        lines.push(String::new());
    }

    if !tags.is_empty() {
        lines.push("### Tags".to_string());
        for t in &tags {
            lines.push(format!("- `{t}`"));
        }
    }

    Ok(lines.join("\n"))
}

/// Revert a commit on a target branch (creates a new revert commit).
pub async fn revert_commit(
    client: &GitLabClient,
    project_id: &str,
    sha: &str,
    branch: &str,
) -> Result<String> {
    let path = format!(
        "/projects/{}/repository/commits/{}/revert",
        urlencoding::encode(project_id),
        urlencoding::encode(sha)
    );

    let body = serde_json::json!({ "branch": branch });
    let result: Value = client.post(&path, &body).await?;

    let new_sha = result["short_id"]
        .as_str()
        .or(result["id"].as_str())
        .unwrap_or("?");
    let title = result["title"].as_str().unwrap_or("");
    let message = result["message"].as_str().unwrap_or(title);
    let author = result["author_name"].as_str().unwrap_or("?");
    let web_url = result["web_url"].as_str().unwrap_or("");

    let mut lines = vec![
        format!("Reverted `{sha}` on `{branch}` in **{project_id}**"),
        String::new(),
        format!("**New commit:** `{new_sha}`"),
        format!("**Author:** @{author}"),
    ];
    if !title.is_empty() {
        lines.push(format!("**Title:** {title}"));
    }
    if !message.is_empty() && message != title {
        lines.push(format!("**Message:** {message}"));
    }
    if !web_url.is_empty() {
        lines.push(format!("**URL:** {web_url}"));
    }

    Ok(lines.join("\n"))
}

/// Analyze team timezone distribution based on event activity.
pub async fn get_team_timezone(
    client: &GitLabClient,
    usernames: &[&str],
    days: u32,
    summary_only: bool,
) -> Result<String> {
    use futures::future::join_all;

    if usernames.is_empty() {
        return Ok("No usernames provided.".to_string());
    }

    let since = chrono::Utc::now() - chrono::Duration::days(days as i64);
    let since_ts = since.timestamp();

    // Resolve user IDs
    let user_lookups: Vec<_> = usernames
        .iter()
        .map(|&u| {
            let client = client.clone();
            let username = u.to_string();
            async move {
                let cache_key = format!("user:{username}");
                let users: Result<Vec<Value>> = client
                    .get_cached(&cache_key, "/users", &[("username", &username)], 60)
                    .await;
                users.map(|list| list.into_iter().next().map(|u| (username, u)))
            }
        })
        .collect();

    let mut fan = crate::error::FanOut::default();
    let resolved: Vec<(String, Value)> = join_all(user_lookups)
        .await
        .into_iter()
        .filter_map(|r| fan.take(r).flatten())
        .collect();

    if resolved.is_empty() {
        fan.finish("user lookups")?;
        return Ok("No users found.".to_string());
    }

    struct UserTz {
        username: String,
        display_name: String,
        hour_buckets: [u32; 24],
        weekday_total: u32,
        weekend_total: u32,
        total_events: u32,
    }

    let mut results: Vec<UserTz> = Vec::new();

    for (username, user) in &resolved {
        let user_id = match user["id"].as_u64() {
            Some(id) => id,
            None => continue,
        };
        let display_name = user["name"].as_str().unwrap_or(username).to_string();

        let Some(events) = fan.take(fetch_user_events(client, user_id, since_ts).await) else {
            continue;
        };

        let mut hour_buckets = [0u32; 24];
        let mut weekday_total = 0u32;
        let mut weekend_total = 0u32;

        for ev in &events {
            let created = match ev["created_at"].as_str() {
                Some(s) => s,
                None => continue,
            };
            let dt = match chrono::DateTime::parse_from_rfc3339(created) {
                Ok(d) => d.with_timezone(&chrono::Utc),
                Err(_) => continue,
            };

            use chrono::{Datelike, Timelike};
            let hour = dt.hour() as usize;
            hour_buckets[hour] += 1;

            let weekday = dt.weekday().num_days_from_monday();
            if weekday >= 5 {
                weekend_total += 1;
            } else {
                weekday_total += 1;
            }
        }

        let total_events: u32 = hour_buckets.iter().sum();
        results.push(UserTz {
            username: username.clone(),
            display_name,
            hour_buckets,
            weekday_total,
            weekend_total,
            total_events,
        });
    }

    let warning = fan.finish("user lookups")?.unwrap_or_default();

    if results.iter().all(|r| r.total_events == 0) {
        return Ok(format!(
            "{warning}No activity for any of the {} users in the last {days} days.",
            usernames.len()
        ));
    }

    // Find peak window per user: 10-hour rolling window with max activity
    fn find_peak_window(buckets: &[u32; 24]) -> (usize, usize) {
        let window_size = 10usize;
        let mut best_start = 0usize;
        let mut best_sum = 0u32;
        // Wrap-around so peaks crossing midnight are detected
        for start in 0..24 {
            let sum: u32 = (0..window_size).map(|i| buckets[(start + i) % 24]).sum();
            if sum > best_sum {
                best_sum = sum;
                best_start = start;
            }
        }
        let end = (best_start + window_size) % 24;
        (best_start, end)
    }

    fn likely_tz(peak_start: usize) -> String {
        // Assume people work roughly 9am local. peak_start in UTC ≈ 9 local.
        // local = UTC + offset → offset = peak_start - 9 (where peak_start is "9 local")
        // We treat the window start (e.g., 6 UTC) as ~9am local so offset = 9 - peak_start.
        let offset_i = 9i32 - peak_start as i32;
        // Normalize to [-11, 12]
        let offset = ((offset_i + 11).rem_euclid(24)) - 11;
        let label = match offset {
            -8 => " (Pacific)",
            -5 => " (Eastern)",
            0 => " (UTC)",
            1 => " (Central Europe)",
            2 => " (Eastern Europe)",
            3 => " (Moscow)",
            4 => " (Caucasus)",
            5 => " (Pakistan)",
            6 => " (Bangladesh)",
            7 => " (SE Asia)",
            8 => " (China)",
            9 => " (Japan)",
            _ => "",
        };
        let sign = if offset >= 0 { "+" } else { "" };
        format!("UTC{sign}{offset}{label}")
    }

    // Sort by total events desc
    results.sort_by_key(|x| std::cmp::Reverse(x.total_events));

    if summary_only {
        let active_devs = results.iter().filter(|r| r.total_events > 0).count();
        // Compute most common TZ across active devs
        let mut tz_counts: BTreeMap<String, u32> = BTreeMap::new();
        let mut weekend_pcts: Vec<f64> = Vec::new();
        for r in &results {
            if r.total_events == 0 {
                continue;
            }
            let (start, _) = find_peak_window(&r.hour_buckets);
            let tz = likely_tz(start);
            *tz_counts.entry(tz).or_default() += 1;
            let weekend_pct = (r.weekend_total as f64 / r.total_events as f64) * 100.0;
            weekend_pcts.push(weekend_pct);
        }
        let common_tz = tz_counts
            .iter()
            .max_by_key(|(_, c)| *c)
            .map(|(tz, count)| format!("{tz} ({count} devs)"))
            .unwrap_or_else(|| "–".to_string());
        let avg_weekend = if weekend_pcts.is_empty() {
            0.0
        } else {
            weekend_pcts.iter().sum::<f64>() / weekend_pcts.len() as f64
        };
        return Ok(format!(
            "{warning}{active_devs} developers analyzed. Common TZ: {common_tz}. Weekend work: avg {:.0}%",
            avg_weekend
        ));
    }

    let mut lines = vec![
        format!("## Team Timezone Analysis (last {days} days, UTC)"),
        String::new(),
        "| Developer | Peak Hours (UTC) | Likely TZ | Weekend Work |".to_string(),
        "|-----------|------------------|-----------|--------------|".to_string(),
    ];

    for r in &results {
        if r.total_events == 0 {
            lines.push(format!("| @{} | – | – | – |", r.username));
            continue;
        }
        let (start, end) = find_peak_window(&r.hour_buckets);
        let tz = likely_tz(start);
        let weekend_pct = if r.total_events > 0 {
            (r.weekend_total as f64 / r.total_events as f64) * 100.0
        } else {
            0.0
        };
        lines.push(format!(
            "| @{} | {:02}:00-{:02}:00 | {tz} | {:.0}% |",
            r.username, start, end, weekend_pct
        ));
    }

    let active = results.iter().filter(|r| r.total_events > 0).count();
    lines.push(String::new());
    lines.push(format!(
        "**Analyzed:** {active}/{} developers with activity. Total events: {}.",
        results.len(),
        results.iter().map(|r| r.total_events).sum::<u32>()
    ));

    // Suppress unused-field warning
    let _ = (
        results.first().map(|r| r.display_name.as_str()),
        results.first().map(|r| r.weekday_total),
    );

    Ok(format!("{warning}{}", lines.join("\n")))
}

#[cfg(test)]
mod file_window_tests {
    use super::select_lines;

    const SRC: &str = "one\ntwo\nthree\nfour\nfive";

    #[test]
    fn no_window_returns_everything_with_true_numbering() {
        let (lines, total) = select_lines(SRC, None, None).unwrap();
        assert_eq!(total, 5);
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], (1, "one"), "numbering is 1-indexed");
        assert_eq!(lines[4], (5, "five"));
    }

    #[test]
    fn a_window_keeps_original_line_numbers_and_reports_the_true_total() {
        // The numbers must survive the slice, otherwise a windowed read cannot be
        // quoted back without re-fetching the file.
        let (lines, total) = select_lines(SRC, Some(2), Some(4)).unwrap();
        assert_eq!(total, 5, "total is the file's, not the window's");
        assert_eq!(lines, vec![(2, "two"), (3, "three"), (4, "four")]);

        // Open-ended windows.
        let (lines, _) = select_lines(SRC, Some(4), None).unwrap();
        assert_eq!(lines, vec![(4, "four"), (5, "five")]);
        let (lines, _) = select_lines(SRC, None, Some(2)).unwrap();
        assert_eq!(lines, vec![(1, "one"), (2, "two")]);
    }

    #[test]
    fn an_end_past_the_file_clamps_but_a_start_past_it_is_an_error() {
        // Clamping the end is helpful; silently returning nothing for a start past
        // the end would read as "these lines are empty" rather than "no such lines".
        let (lines, _) = select_lines(SRC, Some(4), Some(999)).unwrap();
        assert_eq!(lines.len(), 2);

        let err = select_lines(SRC, Some(900), None).unwrap_err();
        assert!(err.contains("900"), "{err}");
        assert!(
            err.contains("5 lines"),
            "the error must state the real size: {err}"
        );
    }

    #[test]
    fn inverted_and_zero_windows_are_refused() {
        assert!(
            select_lines(SRC, Some(4), Some(2)).is_err(),
            "end before start"
        );
        assert!(select_lines(SRC, Some(0), None).is_err(), "0 is not a line");
    }

    #[test]
    fn blame_windows_are_validated_and_default_to_a_hundred_lines() {
        assert_eq!(super::blame_range(None, None).unwrap(), None);
        assert_eq!(super::blame_range(Some(10), None).unwrap(), Some((10, 109)));
        assert_eq!(super::blame_range(None, Some(40)).unwrap(), Some((1, 40)));
        assert_eq!(super::blame_range(Some(5), Some(5)).unwrap(), Some((5, 5)));
        assert!(
            super::blame_range(Some(9), Some(3))
                .unwrap_err()
                .is_user_error()
        );
        assert!(
            super::blame_range(Some(0), None)
                .unwrap_err()
                .is_user_error()
        );
    }

    fn blame_chunk(
        sha: &str,
        author: &str,
        date: &str,
        msg: &str,
        lines: &[&str],
    ) -> serde_json::Value {
        serde_json::json!({
            "commit": {"id": sha, "author_name": author, "authored_date": date, "message": msg},
            "lines": lines,
        })
    }

    #[test]
    fn golden_blame_numbers_lines_across_chunks_and_rolls_up_authors() {
        let chunks = vec![
            blame_chunk(
                "a1b2c3d4e5f6",
                "Ada",
                "2026-01-02T10:00:00Z",
                "feat: parser\n\nlong body",
                &["fn parse() {", "    todo!()"],
            ),
            blame_chunk(
                "0011223344",
                "Lin",
                "2026-01-05T10:00:00Z",
                "fix: empty input",
                &["    if s.is_empty() { return None; }"],
            ),
            blame_chunk(
                "a1b2c3d4e5f6",
                "Ada",
                "2026-01-02T10:00:00Z",
                "feat: parser",
                &["}"],
            ),
        ];
        let out = super::render_blame("src/parser.rs", "main", 40, &chunks);
        crate::golden::assert_golden("render/blame.md", &out);
        assert!(out.contains("lines 40–43"));
        assert!(out.contains("Authors: Ada 3 (75%), Lin 1 (25%)"));
        assert!(
            out.contains("   42 │     if s.is_empty()"),
            "numbering continues across chunks"
        );
        assert!(!out.contains("long body"), "only the subject line");
    }

    #[test]
    fn blame_output_is_capped_and_says_so() {
        let many: Vec<String> = (0..350).map(|i| format!("line {i}")).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        let out = super::render_blame(
            "big.rs",
            "main",
            1,
            &[blame_chunk("abc", "Ada", "2026-01-01", "x", &refs)],
        );
        assert!(
            out.contains("lines 1–350"),
            "the header states the full range"
        );
        assert!(out.contains("Showing 300 of 350 lines"));
        assert!(!out.contains("line 300"), "nothing past the cap is printed");
        assert!(super::render_blame("x", "main", 1, &[]).starts_with("No blame"));
    }

    #[test]
    fn merge_base_names_every_ref_and_the_commit() {
        let refs = vec!["main".to_string(), "feature/x".to_string()];
        let out = super::render_merge_base(
            &refs,
            &serde_json::json!({
                "id": "a1b2c3d4e5f6", "committed_date": "2026-01-03T09:00:00Z", "author_name": "Ada", "title": "chore: bump"
            }),
        );
        assert!(out.starts_with("**Merge base of `main`, `feature/x`:** `a1b2c3d4` (2026-01-03) by Ada — chore: bump"), "{out}");
    }
}
