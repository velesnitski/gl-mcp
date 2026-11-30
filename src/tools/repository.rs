//! GitLab repository tools: search code, tree, languages, compare, tags, stats.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use crate::tools::commits::detect_language;
use serde_json::Value;
use std::collections::BTreeMap;

/// Search code across a project (GitLab blobs search).
/// Repos searched concurrently during a group-wide sweep.
const SEARCH_CONCURRENCY: usize = 12;
/// Cap on repos visited in one group sweep. Truncation is always disclosed —
/// a partial sweep reported as complete is worse than no sweep.
const SEARCH_MAX_REPOS: usize = 60;

/// Ceiling for an explicit `full_sweep`. Still bounded: an unbounded sweep over a
/// large instance is a way to hang, not a way to be thorough.
const SEARCH_FULL_CEILING: usize = 500;

/// The repo window a group sweep actually covered, and how to reach the rest.
///
/// A sweep that silently covers part of a group is the worst shape this server can
/// take: "no matches" over an unstated subset reads as proof of absence, which is the
/// exact claim such a sweep is run to establish. So the window is always stated, and
/// when repos remain the response spells out the literal next call rather than
/// leaving the caller to work out that one exists.
fn sweep_note(offset: usize, scanned: usize, total: usize, full_sweep: bool) -> Option<String> {
    let covered = offset + scanned;
    if covered >= total {
        return None;
    }
    let remaining = total - covered;
    Some(format!(
        "> ⚠️ **Partial sweep — {remaining} of {total} repos not searched.** Covered repos {}–{} by last activity. \
This is NOT evidence of absence for the rest. Continue with `offset={covered}`, or pass `full_sweep=true` to cover all {total} in one call{}.\n",
        offset + 1,
        covered,
        if full_sweep {
            " (already raised; ceiling reached)"
        } else {
            ""
        }
    ))
}

/// Blob search within one project. Returns raw hits (empty on any error, so one
/// unreachable repo cannot abort a group sweep).
async fn search_project_blobs(
    client: &GitLabClient,
    project: &str,
    query: &str,
    ref_name: &str,
    per_page: u32,
) -> Vec<Value> {
    let encoded = urlencoding::encode(project);
    let owned = blob_search_params(query, ref_name, per_page);
    let params: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
    client
        .get::<Vec<Value>>(&format!("/projects/{encoded}/search"), &params)
        .await
        .or_default_logged()
}

/// Query for `GET /projects/:id/search`. A non-empty `ref_name` must reach GitLab as
/// `ref`: dropping it would search the default branch and return a plausible, wrong
/// answer for an audit against a deployed branch.
pub(crate) fn blob_search_params(
    query: &str,
    ref_name: &str,
    per_page: u32,
) -> Vec<(&'static str, String)> {
    let mut params = vec![
        ("scope", "blobs".to_string()),
        ("search", query.to_string()),
        ("per_page", per_page.to_string()),
    ];
    if !ref_name.is_empty() {
        params.push(("ref", ref_name.to_string()));
    }
    params
}

/// Search code across every project in a group.
///
/// Deliberately a per-project fan-out rather than GitLab's `/groups/:id/search`:
/// group-level *blob* search requires advanced search (Elasticsearch), and on an
/// instance without it the endpoint answers with an empty list — indistinguishable
/// from "no matches". A confident empty on an unsupported query is the worst
/// possible answer for a rename or leak sweep, so this walks the projects instead,
/// which works on every instance.
#[allow(clippy::too_many_arguments)]
async fn search_code_group(
    client: &GitLabClient,
    group_path: &str,
    query: &str,
    ref_name: &str,
    per_page: u32,
    offset: usize,
    full_sweep: bool,
) -> Result<(String, usize)> {
    let encoded = urlencoding::encode(group_path);
    let projects: Vec<Value> = client
        .get_all_pages(
            &format!("/groups/{encoded}/projects"),
            &[
                ("include_subgroups", "true"),
                ("archived", "false"),
                ("order_by", "last_activity_at"),
                ("sort", "desc"),
            ],
            3,
        )
        .await?;

    if projects.is_empty() {
        return Ok((
            format!("No (non-archived) projects found in group `{group_path}`."),
            0,
        ));
    }

    let total_repos = projects.len();
    let window = if full_sweep {
        SEARCH_FULL_CEILING
    } else {
        SEARCH_MAX_REPOS
    };
    let scanned: Vec<&Value> = projects.iter().skip(offset).take(window).collect();
    let scanned_count = scanned.len();
    if scanned_count == 0 {
        return Ok((
            format!(
                "`offset={offset}` is past the end of `{group_path}`, which has {total_repos} repos. Nothing was searched."
            ),
            0,
        ));
    }

    // (repo path, hits) for repos with at least one match.
    let mut hits: Vec<(String, Vec<Value>)> = Vec::new();
    for chunk in scanned.chunks(SEARCH_CONCURRENCY) {
        let futs = chunk.iter().map(|p| async move {
            let path = p["path_with_namespace"].as_str().unwrap_or("?").to_string();
            let found = search_project_blobs(client, &path, query, ref_name, per_page).await;
            (path, found)
        });
        for (path, found) in futures::future::join_all(futs).await {
            if !found.is_empty() {
                hits.push((path, found));
            }
        }
    }

    let match_count: usize = hits.iter().map(|(_, v)| v.len()).sum();
    // "0 matches in 0 of 104 repos searched" read as "0 repos searched". The
    // two counts answer different questions and are stated apart: how many
    // repos were searched is the scope of the claim, how many held a match is
    // the finding (ADR 059).
    let mut lines = vec![format!(
        "**Search '{query}' across `{group_path}`: {scanned_count} repos searched, {match_count} match(es) in {} repo(s)**\n",
        hits.len()
    )];
    if let Some(note) = sweep_note(offset, scanned_count, total_repos, full_sweep) {
        lines.push(note);
    }
    if hits.is_empty() {
        lines.push(format!("No matches in the {scanned_count} repos searched."));
        return Ok((lines.join("\n"), 0));
    }

    hits.sort_by_key(|x| std::cmp::Reverse(x.1.len()));
    for (path, found) in &hits {
        lines.push(format!("### {path} ({} matches)", found.len()));
        for r in found.iter().take(10) {
            let file = r["path"].as_str().unwrap_or("?");
            let startline = r["startline"].as_u64().unwrap_or(0);
            lines.push(format!("- `{file}:{startline}`"));
        }
        if found.len() > 10 {
            lines.push(format!("- _…{} more in this repo_", found.len() - 10));
        }
        lines.push(String::new());
    }

    Ok((lines.join("\n"), match_count))
}

/// True when a query looks like it was written expecting regex alternation.
///
/// GitLab's search is term/substring matching — `foo|bar` is matched **literally**
/// and finds nothing. That fails in the worst possible direction: an empty result
/// reads as "this string appears nowhere in the group", which is the exact claim such
/// a sweep is run to establish.
fn looks_like_alternation(query: &str) -> bool {
    query.contains('|') && query.split('|').filter(|t| !t.trim().is_empty()).count() >= 2
}

/// Search code, and refuse to let a regex-shaped query report a false absence.
///
/// The query is first run exactly as given — a literal query that works is never
/// second-guessed, since `a|b` may legitimately be the text being searched for. Only
/// when it returns **nothing** and looks like alternation is it split, each
/// alternative searched separately, and the substitution stated plainly in the
/// output. Silence is the one answer this tool must never give by accident.
#[allow(clippy::too_many_arguments)]
pub async fn search_code(
    client: &GitLabClient,
    project_id: &str,
    group_path: &str,
    query: &str,
    ref_name: &str,
    per_page: u32,
    offset: usize,
    full_sweep: bool,
) -> Result<String> {
    let (out, count) = search_code_once(
        client, project_id, group_path, query, ref_name, per_page, offset, full_sweep,
    )
    .await?;
    if count > 0 || !looks_like_alternation(query) {
        return Ok(out);
    }

    let terms: Vec<&str> = query
        .split('|')
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    let mut parts = vec![
        format!(
            "**`{query}` matched literally: 0 results — this is _not_ evidence of absence.**\n"
        ),
        format!(
            "GitLab search does not support regex alternation, so `|` was searched as a character. \
Re-ran the {} alternatives separately:\n",
            terms.len()
        ),
    ];
    let mut total = 0usize;
    for t in &terms {
        let (o, c) = search_code_once(
            client, project_id, group_path, t, ref_name, per_page, offset, full_sweep,
        )
        .await?;
        total += c;
        parts.push(format!("---\n\n### Alternative `{t}` — {c} match(es)\n"));
        parts.push(o);
    }
    parts.insert(
        2,
        format!(
            "**Combined: {total} match(es) across {} alternatives.**\n",
            terms.len()
        ),
    );
    Ok(parts.join("\n"))
}

#[allow(clippy::too_many_arguments)]
async fn search_code_once(
    client: &GitLabClient,
    project_id: &str,
    group_path: &str,
    query: &str,
    ref_name: &str,
    per_page: u32,
    offset: usize,
    full_sweep: bool,
) -> Result<(String, usize)> {
    if !group_path.is_empty() {
        return search_code_group(
            client, group_path, query, ref_name, per_page, offset, full_sweep,
        )
        .await;
    }

    let results: Vec<Value> =
        search_project_blobs(client, project_id, query, ref_name, per_page).await;

    if results.is_empty() {
        return Ok((format!("No results for '{query}' in {project_id}."), 0));
    }

    let lines = [render_search_hits(query, project_id, &results)];

    let n = results.len();
    Ok((lines.join("\n"), n))
}

/// Extensions whose content is never readable as a snippet.
const BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "ico", "bmp", "svgz", "pdf", "zip", "gz", "jar", "aar",
    "apk", "so", "dylib", "dll", "exe", "bin", "ttf", "otf", "woff", "woff2", "mp3", "mp4", "jks",
    "keystore", "p12",
];

/// Dependency lockfiles: matches there are almost never what a code search is after.
const LOCKFILES: &[&str] = &[
    "bun.lock",
    "bun.lockb",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "Cargo.lock",
    "composer.lock",
    "Gemfile.lock",
    "poetry.lock",
    "go.sum",
];

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Binary by extension, or by content GitLab returned as text anyway: control bytes or
/// replacement characters make up more than a tenth of the snippet.
pub(crate) fn is_binary_hit(path: &str, data: &str) -> bool {
    let ext = file_name(path)
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase());
    if ext.is_some_and(|e| BINARY_EXTENSIONS.contains(&e.as_str())) {
        return true;
    }
    let total = data.chars().count();
    let junk = data
        .chars()
        .filter(|c| *c == '\u{FFFD}' || (c.is_control() && !matches!(c, '\n' | '\r' | '\t')))
        .count();
    total > 0 && junk * 10 > total
}

pub(crate) fn is_lockfile(path: &str) -> bool {
    LOCKFILES.contains(&file_name(path))
}

/// Project search results: source hits first with snippets; lockfile hits listed after
/// them by path only; binary hits by path only — raw image bytes are noise, not evidence.
pub(crate) fn render_search_hits(query: &str, project_id: &str, results: &[Value]) -> String {
    let mut lines = vec![format!(
        "**Search '{query}' in {project_id}: {} results**\n",
        results.len()
    )];
    let mut lockfiles = Vec::new();
    let mut binaries = Vec::new();
    for r in results {
        let path = r["path"].as_str().unwrap_or("?");
        let startline = r["startline"].as_u64().unwrap_or(0);
        let data = r["data"].as_str().unwrap_or("").trim();
        if is_binary_hit(path, data) {
            binaries.push(path);
            continue;
        }
        if is_lockfile(path) {
            lockfiles.push(format!("{path}:{startline}"));
            continue;
        }
        let preview = if data.chars().count() > 200 {
            format!("{}...", data.chars().take(200).collect::<String>())
        } else {
            data.to_string()
        };
        lines.push(format!("**{path}:{startline}**"));
        lines.push(format!("```\n{preview}\n```\n"));
    }
    if !lockfiles.is_empty() {
        lines.push(format!(
            "_Also in lockfiles ({}):_ {}",
            lockfiles.len(),
            lockfiles.join(", ")
        ));
    }
    if !binaries.is_empty() {
        binaries.dedup();
        lines.push(format!(
            "_Also in binary files ({}), preview omitted:_ {}",
            binaries.len(),
            binaries.join(", ")
        ));
    }
    lines.join("\n")
}

/// Get project language breakdown.
pub async fn get_languages(client: &GitLabClient, project_id: &str) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let langs: Value = client
        .get(&format!("/projects/{encoded}/languages"), &[])
        .await?;

    let obj = langs
        .as_object()
        .ok_or(Error::Other("Invalid response".into()))?;
    if obj.is_empty() {
        return Ok(format!("No language data for {project_id}."));
    }

    // Sort by percentage descending
    let mut entries: Vec<(&String, f64)> = obj
        .iter()
        .filter_map(|(k, v)| v.as_f64().map(|pct| (k, pct)))
        .collect();
    entries.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut lines = vec![format!("**{project_id} — Languages**\n")];
    for (lang, pct) in &entries {
        let bar_len = (*pct / 5.0) as usize; // 20 chars = 100%
        let bar: String = "█".repeat(bar_len);
        lines.push(format!("{:>12} {:5.1}% {}", lang, pct, bar));
    }

    Ok(lines.join("\n"))
}

/// Get repository tree (directory listing).
pub async fn get_tree(
    client: &GitLabClient,
    project_id: &str,
    path: &str,
    ref_name: &str,
    recursive: bool,
    per_page: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let per_page_str = per_page.to_string();
    let recursive_str = if recursive { "true" } else { "false" };

    let mut params: Vec<(&str, &str)> =
        vec![("per_page", &per_page_str), ("recursive", recursive_str)];
    if !path.is_empty() {
        params.push(("path", path));
    }
    if !ref_name.is_empty() {
        params.push(("ref", ref_name));
    }

    let entries: Vec<Value> = client
        .get(&format!("/projects/{encoded}/repository/tree"), &params)
        .await?;

    Ok(render_get_tree(
        project_id, path, recursive, per_page, entries,
    ))
}

/// Rendering half of [`get_tree`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_tree(
    project_id: &str,
    path: &str,
    recursive: bool,
    per_page: u32,
    entries: Vec<Value>,
) -> String {
    if entries.is_empty() {
        let path_str = if path.is_empty() { "root" } else { path };
        return format!("No entries at '{path_str}' in {project_id}.");
    }

    let path_label = if path.is_empty() { "/" } else { path };
    let mut lines = vec![format!(
        "**{project_id}:{path_label}** ({} entries)\n",
        entries.len()
    )];
    // A full page is indistinguishable from "that was everything" unless we say so.
    if entries.len() as u64 >= u64::from(per_page) {
        lines.push(format!(
            "⚠️ Listing stopped at per_page={per_page} — there are probably more entries. Raise per_page or narrow `path`.\n"
        ));
    }

    for entry in &entries {
        let name = entry["name"].as_str().unwrap_or("?");
        let entry_path = entry["path"].as_str().unwrap_or(name);
        let entry_type = entry["type"].as_str().unwrap_or("?");

        let icon = match entry_type {
            "tree" => "📁",
            "blob" => "📄",
            _ => "❓",
        };

        let display = if recursive { entry_path } else { name };
        lines.push(format!("{icon} {display}"));
    }

    lines.join("\n")
}

/// Compare two branches/tags/commits.
pub async fn compare_branches(
    client: &GitLabClient,
    project_id: &str,
    from: &str,
    to: &str,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let data: Value = client
        .get(
            &format!("/projects/{encoded}/repository/compare"),
            &[("from", from), ("to", to)],
        )
        .await?;

    Ok(render_compare_branches(project_id, from, to, data))
}

/// Rendering half of [`compare_branches`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_compare_branches(
    project_id: &str,
    from: &str,
    to: &str,
    data: Value,
) -> String {
    let commits = data["commits"].as_array().map(|a| a.len()).unwrap_or(0);
    let diffs = data["diffs"].as_array().map(|a| a.len()).unwrap_or(0);

    let mut total_add: u64 = 0;
    let mut total_del: u64 = 0;
    let mut files: Vec<String> = Vec::new();

    if let Some(diff_array) = data["diffs"].as_array() {
        for d in diff_array {
            let path = d["new_path"].as_str().unwrap_or("?");
            let diff_text = d["diff"].as_str().unwrap_or("");
            let is_new = d["new_file"].as_bool().unwrap_or(false);
            let is_deleted = d["deleted_file"].as_bool().unwrap_or(false);

            let mut add: u64 = 0;
            let mut del: u64 = 0;
            for line in diff_text.lines() {
                if line.starts_with('+') && !line.starts_with("+++") {
                    add += 1;
                }
                if line.starts_with('-') && !line.starts_with("---") {
                    del += 1;
                }
            }
            total_add += add;
            total_del += del;

            let status = if is_new {
                " (new)"
            } else if is_deleted {
                " (deleted)"
            } else {
                ""
            };
            files.push(format!("  {path}{status} +{add} -{del}"));
        }
    }

    let mut lines = vec![
        format!("**Compare {from} → {to}** in {project_id}"),
        format!(
            "**Commits:** {commits} | **Files:** {diffs} | **Lines:** +{total_add} -{total_del}"
        ),
        String::new(),
    ];

    // Commit list
    if let Some(commit_array) = data["commits"].as_array() {
        lines.push("### Commits".to_string());
        for c in commit_array.iter().rev().take(20) {
            let sha = c["short_id"].as_str().unwrap_or("?");
            let title = c["title"].as_str().unwrap_or("?");
            let author = c["author_name"].as_str().unwrap_or("?");
            lines.push(format!("- `{sha}` {title} — @{author}"));
        }
        if commit_array.len() > 20 {
            lines.push(format!("  ...and {} more", commit_array.len() - 20));
        }
        lines.push(String::new());
    }

    // Files
    if !files.is_empty() {
        lines.push(format!("### Files ({})", files.len()));
        lines.extend(files.into_iter().take(50));
        if diffs > 50 {
            lines.push(format!("  ...and {} more files", diffs - 50));
        }
    }

    lines.join("\n")
}

/// List tags for a project.
pub async fn list_tags(
    client: &GitLabClient,
    project_id: &str,
    search: &str,
    per_page: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let per_page_str = per_page.to_string();

    let mut params: Vec<(&str, &str)> = vec![
        ("per_page", &per_page_str),
        ("order_by", "updated"),
        ("sort", "desc"),
    ];
    if !search.is_empty() {
        params.push(("search", search));
    }

    let tags: Vec<Value> = client
        .get(&format!("/projects/{encoded}/repository/tags"), &params)
        .await?;

    Ok(render_list_tags(tags))
}

/// Rendering half of [`list_tags`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_tags(tags: Vec<Value>) -> String {
    if tags.is_empty() {
        return "No tags found.".to_string();
    }

    let mut lines = vec![format!("**Tags: {}**\n", tags.len())];
    for t in &tags {
        let name = t["name"].as_str().unwrap_or("?");
        let msg = t["message"].as_str().unwrap_or("");
        let sha = t["commit"]["short_id"].as_str().unwrap_or("?");
        let date = t["commit"]["created_at"].as_str().unwrap_or("?");
        let date_short = date.get(..10).unwrap_or(date);

        let msg_str = if msg.is_empty() {
            String::new()
        } else {
            format!(" — {msg}")
        };
        lines.push(format!("- **{name}** `{sha}` ({date_short}){msg_str}"));
    }

    lines.join("\n")
}

/// Get MR approvals info.
pub async fn get_mr_approvals(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let data: Value = client
        .get(
            &format!("/projects/{encoded}/merge_requests/{mr_iid}/approvals"),
            &[],
        )
        .await?;

    Ok(render_get_mr_approvals(mr_iid, data))
}

/// Rendering half of [`get_mr_approvals`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_mr_approvals(mr_iid: u64, data: Value) -> String {
    let approved = data["approved"].as_bool().unwrap_or(false);
    let approvals_required = data["approvals_required"].as_u64().unwrap_or(0);
    let approvals_left = data["approvals_left"].as_u64().unwrap_or(0);

    let approved_by: Vec<String> = data["approved_by"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|u| u["user"]["username"].as_str().map(|s| format!("@{s}")))
                .collect()
        })
        .unwrap_or_default();

    let mut lines = vec![
        format!("**MR !{mr_iid} Approvals**"),
        format!(
            "**Status:** {} | **Required:** {} | **Remaining:** {}",
            if approved { "Approved" } else { "Pending" },
            approvals_required,
            approvals_left,
        ),
    ];

    if !approved_by.is_empty() {
        lines.push(format!("**Approved by:** {}", approved_by.join(", ")));
    }

    lines.join("\n")
}

/// Split a git-style commit message into an MR title and description.
///
/// Git convention is subject, blank line, body. GitLab caps MR titles at 255
/// characters and rejects the *whole* request with 400 when that is exceeded —
/// so passing the full commit message as the title means a properly written
/// commit body silently costs you the merge request. The body belongs in the
/// description anyway.
///
/// Truncation counts characters, not bytes: commit messages here are routinely
/// Cyrillic, and slicing a UTF-8 string at byte 255 would panic.
fn split_commit_message(msg: &str) -> (String, Option<String>) {
    const MAX_TITLE: usize = 255;

    let mut parts = msg.splitn(2, '\n');
    let subject = parts.next().unwrap_or("").trim();
    let body = parts.next().unwrap_or("").trim();

    let title = if subject.chars().count() > MAX_TITLE {
        let mut t: String = subject.chars().take(MAX_TITLE - 1).collect();
        t.push('…');
        t
    } else {
        subject.to_string()
    };

    let description = (!body.is_empty()).then(|| body.to_string());
    (title, description)
}

/// Create or update a file in a GitLab repository.
/// Always creates a new branch — never writes to main/master directly.
#[expect(
    clippy::too_many_arguments,
    reason = "tool entry point: one argument per MCP parameter"
)]
pub async fn update_file(
    client: &GitLabClient,
    project_id: &str,
    file_path: &str,
    content: &str,
    branch: &str,
    commit_message: &str,
    source_branch: &str,
    create_mr: bool,
) -> Result<String> {
    let encoded_project = urlencoding::encode(project_id);
    let encoded_file = urlencoding::encode(file_path);

    let from_branch = if source_branch.is_empty() {
        "main"
    } else {
        source_branch
    };

    // Is this an *empty* repo — no commits, so no default branch yet? Such a repo
    // can't be written the normal way: there is no `main` to branch a feature off,
    // and `start_branch=main` is rejected because main doesn't exist. The first
    // commit MUST create the default branch. Detect it via the project's
    // `default_branch` (null/absent ⇒ empty).
    let project: Value = client
        .get(&format!("/projects/{encoded_project}"), &[])
        .await
        .unwrap_or(Value::Null);
    let empty_repo = project.is_object()
        && project["default_branch"]
            .as_str()
            .map(|s| s.is_empty())
            .unwrap_or(true); // null default_branch ⇒ empty

    // Safety: never write to main/master/develop directly — EXCEPT when the repo
    // is empty, where creating the default branch (usually `main`) is the only way
    // to initialize it. The guard's premise (a feature branch already exists to
    // protect main from) is false for an uninitialized repo.
    let protected = ["main", "master", "develop", "release", "production"];
    if !empty_repo && protected.iter().any(|p| branch.eq_ignore_ascii_case(p)) {
        return Err(Error::UserInput(format!(
            "Cannot write directly to protected branch '{branch}'. Use a feature branch."
        )));
    }

    if empty_repo {
        // First commit into an empty repo: create the default branch (`from_branch`,
        // normally `main`) directly. No `start_branch` (there is no base), and no MR
        // (there is nothing to merge against — this IS the base).
        let payload = serde_json::json!({
            "branch": from_branch,
            "commit_message": commit_message,
            "actions": [{ "action": "create", "file_path": file_path, "content": content }]
        });
        let result: Value = client
            .post(
                &format!("/projects/{encoded_project}/repository/commits"),
                &payload,
            )
            .await?;
        let sha = result["id"].as_str().unwrap_or("?");
        let short_sha = sha.get(..8).unwrap_or(sha);
        let web_url = result["web_url"].as_str().unwrap_or("");

        let mut lines = vec![
            format!(
                "**Initialized empty repo** — created `{file_path}` on new default branch `{from_branch}`"
            ),
            format!("**Commit:** `{short_sha}` — {commit_message}"),
        ];
        if !web_url.is_empty() {
            lines.push(format!("**URL:** {web_url}"));
        }
        if create_mr {
            lines.push(
                "**Note:** MR skipped — the repo was empty, so this first commit created the \
                 default branch itself; there is no base branch to open a merge request against."
                    .to_string(),
            );
        }
        return Ok(lines.join("\n"));
    }

    // Does the target branch already exist? If so we commit straight onto it
    // (passing start_branch then makes GitLab reject with "branch already
    // exists" — which is why stacking multiple files onto one branch failed).
    let branch_exists = client
        .get::<Value>(
            &format!(
                "/projects/{encoded_project}/repository/branches/{}",
                urlencoding::encode(branch)
            ),
            &[],
        )
        .await
        .is_ok();

    // Check create vs update against the branch we're committing to — a file
    // added earlier on this branch won't exist on `from_branch` yet.
    let check_ref = if branch_exists { branch } else { from_branch };
    let action = {
        let check = client
            .get::<Value>(
                &format!("/projects/{encoded_project}/repository/files/{encoded_file}"),
                &[("ref", check_ref)],
            )
            .await;
        if check.is_ok() { "update" } else { "create" }
    };

    // Commit via the commits API. start_branch only when creating the branch.
    let mut payload = serde_json::json!({
        "branch": branch,
        "commit_message": commit_message,
        "actions": [{
            "action": action,
            "file_path": file_path,
            "content": content,
        }]
    });
    if !branch_exists {
        payload["start_branch"] = serde_json::json!(from_branch);
    }

    let result: Value = client
        .post(
            &format!("/projects/{encoded_project}/repository/commits"),
            &payload,
        )
        .await?;

    let sha = result["id"].as_str().unwrap_or("?");
    let short_sha = sha.get(..8).unwrap_or(sha);
    let web_url = result["web_url"].as_str().unwrap_or("");

    let mut lines = vec![
        format!("**{action}d** `{file_path}` on branch `{branch}`"),
        format!("**Commit:** `{short_sha}` — {commit_message}"),
    ];

    if !web_url.is_empty() {
        lines.push(format!("**URL:** {web_url}"));
    }

    if create_mr {
        let (mut title, description) = split_commit_message(commit_message);
        if title.is_empty() {
            title = format!("Update {file_path}");
        }

        let mut mr_payload = serde_json::json!({
            "source_branch": branch,
            "target_branch": from_branch,
            "title": title,
            "remove_source_branch": true,
        });
        if let Some(desc) = description {
            mr_payload["description"] = serde_json::json!(desc);
        }

        match client
            .post::<Value>(
                &format!("/projects/{encoded_project}/merge_requests"),
                &mr_payload,
            )
            .await
        {
            Ok(mr) => {
                let mr_iid = mr["iid"].as_u64().unwrap_or(0);
                let mr_url = mr["web_url"].as_str().unwrap_or("");
                lines.push(format!("**MR:** !{mr_iid} — {mr_url}"));
            }
            Err(e) => {
                lines.push(format!("**MR creation failed:** {e}"));
            }
        }
    }

    Ok(lines.join("\n"))
}

/// Several file changes in ONE commit on a feature branch (never a protected
/// branch), with an optional MR. Create vs update is decided per file against the
/// branch being committed to. When `.gitlab-ci.yml` is among the files, the new
/// branch's CI configuration is linted, so a broken pipeline shows up here rather
/// than as a failed pipeline after the merge.
pub async fn commit_files(
    client: &GitLabClient,
    project_id: &str,
    branch: &str,
    commit_message: &str,
    files: &[(String, Option<String>, bool)],
    source_branch: &str,
    create_mr: bool,
) -> Result<String> {
    const MAX_FILES: usize = 100;
    if files.is_empty() {
        return Err(Error::user_input("files is empty: nothing to commit."));
    }
    if files.len() > MAX_FILES {
        return Err(Error::user_input(format!(
            "{} files in one commit; the limit is {MAX_FILES}.",
            files.len()
        )));
    }
    let mut seen = std::collections::BTreeSet::new();
    for (path, content, delete) in files {
        if !seen.insert(path.as_str()) {
            return Err(Error::user_input(format!("`{path}` is listed twice.")));
        }
        if content.is_none() && !delete {
            return Err(Error::user_input(format!(
                "`{path}` has no content (set delete: true to remove it)."
            )));
        }
    }
    let protected = ["main", "master", "develop", "release", "production"];
    if protected.iter().any(|p| branch.eq_ignore_ascii_case(p)) {
        return Err(Error::user_input(format!(
            "Cannot write directly to protected branch '{branch}'. Use a feature branch."
        )));
    }
    let enc = urlencoding::encode(project_id);
    let from_branch = if source_branch.is_empty() {
        "main"
    } else {
        source_branch
    };
    let branch_exists = client
        .get::<Value>(
            &format!(
                "/projects/{enc}/repository/branches/{}",
                urlencoding::encode(branch)
            ),
            &[],
        )
        .await
        .is_ok();
    let check_ref = if branch_exists { branch } else { from_branch };

    let mut actions = Vec::new();
    let mut summary = Vec::new();
    for (path, content, delete) in files {
        let exists = client
            .get::<Value>(
                &format!(
                    "/projects/{enc}/repository/files/{}",
                    urlencoding::encode(path)
                ),
                &[("ref", check_ref)],
            )
            .await
            .is_ok();
        let action = match (*delete, exists) {
            (true, true) => "delete",
            (true, false) => {
                return Err(Error::user_input(format!(
                    "`{path}` does not exist on `{check_ref}`: nothing to delete."
                )));
            }
            (false, true) => "update",
            (false, false) => "create",
        };
        let mut a = serde_json::json!({ "action": action, "file_path": path });
        if let Some(c) = content.as_ref().filter(|_| !delete) {
            a["content"] = serde_json::json!(c);
        }
        actions.push(a);
        summary.push(format!("- {action} `{path}`"));
    }

    let mut payload = serde_json::json!({
        "branch": branch,
        "commit_message": commit_message,
        "actions": actions,
    });
    if !branch_exists {
        payload["start_branch"] = serde_json::json!(from_branch);
    }
    let result: Value = client
        .post(&format!("/projects/{enc}/repository/commits"), &payload)
        .await?;
    let sha = result["id"].as_str().unwrap_or("?");
    let short_sha = sha.get(..8).unwrap_or(sha);

    let origin = if branch_exists {
        String::new()
    } else {
        format!(" (new, from `{from_branch}`)")
    };
    let mut lines = vec![
        format!(
            "**Committed {} file{}** on branch `{branch}`{origin}",
            files.len(),
            if files.len() == 1 { "" } else { "s" },
        ),
        format!(
            "**Commit:** `{short_sha}` — {}",
            commit_message.lines().next().unwrap_or("")
        ),
    ];
    lines.extend(summary);
    if let Some(url) = result["web_url"].as_str() {
        lines.push(format!("**URL:** {url}"));
    }

    if files.iter().any(|(p, _, d)| p == ".gitlab-ci.yml" && !d) {
        let lint: Result<Value> = client
            .get(
                &format!("/projects/{enc}/ci/lint"),
                &[("content_ref", branch)],
            )
            .await;
        lines.push(match lint {
            Ok(l) => crate::tools::pipelines::render_ci_lint(&format!("`{branch}`"), &l),
            Err(e) => format!("**CI Lint:** unavailable ({e})"),
        });
    }

    if create_mr {
        let (mut title, description) = split_commit_message(commit_message);
        if title.is_empty() {
            title = format!("Update {} files", files.len());
        }
        let mut mr_payload = serde_json::json!({
            "source_branch": branch,
            "target_branch": from_branch,
            "title": title,
            "remove_source_branch": true,
        });
        if let Some(desc) = description {
            mr_payload["description"] = serde_json::json!(desc);
        }
        match client
            .post::<Value>(&format!("/projects/{enc}/merge_requests"), &mr_payload)
            .await
        {
            Ok(mr) => lines.push(format!(
                "**MR:** !{} — {}",
                mr["iid"].as_u64().unwrap_or(0),
                mr["web_url"].as_str().unwrap_or("")
            )),
            Err(e) => lines.push(format!("**MR creation failed:** {e}")),
        }
    }
    Ok(lines.join("\n"))
}

/// List project environments (deployments).
pub async fn list_environments(
    client: &GitLabClient,
    project_id: &str,
    per_page: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let per_page_str = per_page.to_string();

    let envs: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/environments"),
            &[("per_page", &per_page_str)],
        )
        .await?;

    if envs.is_empty() {
        return Ok(format!("No environments found for {project_id}."));
    }

    // `last_deployment` is NOT part of the environments LIST payload — only the
    // single-environment endpoint carries it. Reading it off the list made every
    // row report "no deployments", including live environments with a URL, so
    // the tool's own promise of deploy info was never kept. Resolve it from the
    // deployments feed instead: one extra request for the whole project rather
    // than one per environment (ADR 045).
    let mut latest: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    let deployments: std::result::Result<Vec<Value>, _> = client
        .get(
            &format!("/projects/{encoded}/deployments"),
            &[
                ("order_by", "created_at"),
                ("sort", "desc"),
                ("per_page", "100"),
            ],
        )
        .await;
    if let Ok(list) = deployments {
        for d in list {
            if let Some(env_name) = d["environment"]["name"].as_str() {
                // Feed is newest-first, so the first sighting per environment wins.
                latest.entry(env_name.to_string()).or_insert(d);
            }
        }
    }

    let mut lines = vec![format!("**{project_id} — {} environments**\n", envs.len())];

    for env in &envs {
        let name = env["name"].as_str().unwrap_or("?");
        let state = env["state"].as_str().unwrap_or("?");
        let url = env["external_url"].as_str().unwrap_or("");

        // Prefer the list payload if a future GitLab does include it; else the
        // deployments feed we just resolved.
        let fallback = Value::Null;
        let deploy = if env["last_deployment"].is_null() {
            latest.get(name).unwrap_or(&fallback)
        } else {
            &env["last_deployment"]
        };
        let deploy_info = if deploy.is_null() {
            "no deployments".to_string()
        } else {
            let sha = deploy["sha"].as_str().unwrap_or("?");
            let short_sha = sha.get(..8).unwrap_or(sha);
            let ref_name = deploy["ref"].as_str().unwrap_or("?");
            let status = deploy["status"].as_str().unwrap_or("?");
            let created = deploy["created_at"].as_str().unwrap_or("?");
            let date_short = created.get(..16).unwrap_or(created);
            let deployer = deploy["user"]["username"].as_str().unwrap_or("?");
            format!("`{short_sha}` on `{ref_name}` [{status}] by @{deployer} ({date_short})")
        };

        let url_str = if url.is_empty() {
            String::new()
        } else {
            format!(" — {url}")
        };
        lines.push(format!("- **{name}** [{state}]{url_str}"));
        lines.push(format!("  Last deploy: {deploy_info}"));
    }

    Ok(lines.join("\n"))
}

/// Get project contributor stats (all-time).
pub async fn get_contributors(client: &GitLabClient, project_id: &str) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let contributors: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/repository/contributors"),
            &[("order_by", "commits"), ("sort", "desc")],
        )
        .await?;

    Ok(render_get_contributors(project_id, contributors))
}

/// Rendering half of [`get_contributors`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_contributors(project_id: &str, contributors: Vec<Value>) -> String {
    if contributors.is_empty() {
        return format!("No contributor data for {project_id}.");
    }

    let total_commits: u64 = contributors
        .iter()
        .map(|c| c["commits"].as_u64().unwrap_or(0))
        .sum();

    // Commits only — no Additions/Deletions columns. GitLab's contributors
    // endpoint reports both as 0 regardless of history, so rendering them
    // produced a table whose every line ended "+0 -0" and a header reading
    // "Total: N commits, +0 -0". That is not "this project changed nothing",
    // it is "the API does not supply this", and the two must not look alike.
    // Line counts require walking commit diffs — see get_commit_diff for a
    // single commit, or the dev-report tools for aggregated churn (ADR 045).
    let mut lines = vec![
        format!("**{project_id} — {} contributors**", contributors.len()),
        format!("**Total:** {total_commits} commits\n"),
        "| Contributor | Commits | % |".to_string(),
        "|------------|---------|---|".to_string(),
    ];

    for c in contributors.iter().take(20) {
        let name = c["name"].as_str().unwrap_or("?");
        let email = c["email"].as_str().unwrap_or("?");
        let commits = c["commits"].as_u64().unwrap_or(0);
        let pct = if total_commits > 0 {
            commits as f64 / total_commits as f64 * 100.0
        } else {
            0.0
        };

        lines.push(format!("| {name} ({email}) | {commits} | {pct:.0}% |"));
    }

    if contributors.len() > 20 {
        lines.push(format!("| ...and {} more | | |", contributors.len() - 20));
    }

    lines.push(String::from(
        "\n_Line-count columns omitted: the GitLab contributors endpoint returns \
         additions/deletions as 0 for every entry._",
    ));

    lines.join("\n")
}

/// Get project-level MR approval rules.
pub async fn get_approval_rules(client: &GitLabClient, project_id: &str) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    let rules: Vec<Value> = client
        .get(&format!("/projects/{encoded}/approval_rules"), &[])
        .await?;

    Ok(render_get_approval_rules(project_id, rules))
}

/// Rendering half of [`get_approval_rules`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_approval_rules(project_id: &str, rules: Vec<Value>) -> String {
    if rules.is_empty() {
        return format!("No approval rules configured for {project_id}.");
    }

    let mut lines = vec![format!(
        "**{project_id} — {} approval rules**\n",
        rules.len()
    )];

    for rule in &rules {
        let name = rule["name"].as_str().unwrap_or("?");
        let approvals_required = rule["approvals_required"].as_u64().unwrap_or(0);
        let rule_type = rule["rule_type"].as_str().unwrap_or("?");

        let eligible: Vec<&str> = rule["eligible_approvers"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v["username"].as_str()).collect())
            .unwrap_or_default();

        let groups: Vec<&str> = rule["groups"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v["name"].as_str()).collect())
            .unwrap_or_default();

        lines.push(format!(
            "- **{name}** (type: {rule_type}, required: {approvals_required})"
        ));
        if !eligible.is_empty() {
            lines.push(format!(
                "  Approvers: {}",
                eligible
                    .iter()
                    .map(|u| format!("@{u}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !groups.is_empty() {
            lines.push(format!("  Groups: {}", groups.join(", ")));
        }
    }

    lines.join("\n")
}

/// Human-readable byte size in binary units (1 KB = 1024 B), one decimal place.
pub(crate) fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    match bytes {
        b if b >= GB => format!("{:.1} GB", b as f64 / GB as f64),
        b if b >= MB => format!("{:.1} MB", b as f64 / MB as f64),
        b if b >= KB => format!("{:.1} KB", b as f64 / KB as f64),
        b => format!("{b} B"),
    }
}

/// Get project statistics: file counts by type, languages, binary files, repo size.
pub async fn get_project_stats(client: &GitLabClient, project_id: &str) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    // Fetch project metadata with statistics
    let project: Value = client
        .get(&format!("/projects/{encoded}"), &[("statistics", "true")])
        .await?;

    let project_name = project["name"].as_str().unwrap_or(project_id);
    let repo_size = project["statistics"]["repository_size"]
        .as_u64()
        .unwrap_or(0);
    let storage_size = project["statistics"]["storage_size"].as_u64().unwrap_or(0);

    // Fetch tree recursively
    let entries: Vec<Value> = client
        .get_all_pages(
            &format!("/projects/{encoded}/repository/tree"),
            &[("recursive", "true")],
            10,
        )
        .await?;

    let total_files = entries
        .iter()
        .filter(|e| e["type"].as_str() == Some("blob"))
        .count();

    // Categorize files
    let source_extensions: &[&str] = &[
        ".swift", ".kt", ".kts", ".java", ".go", ".rs", ".py", ".rb", ".php", ".ts", ".tsx", ".js",
        ".jsx", ".vue", ".c", ".cpp", ".h", ".m", ".mm", ".cs", ".sql", ".sh", ".bash", ".r",
        ".scala",
    ];
    let config_extensions: &[&str] = &[
        ".json",
        ".yaml",
        ".yml",
        ".toml",
        ".xml",
        ".plist",
        ".properties",
        ".env",
        ".ini",
        ".cfg",
        ".conf",
        ".gradle",
        ".tf",
        ".tfvars",
        ".hcl",
    ];
    let doc_extensions: &[&str] = &[
        ".md", ".txt", ".rst", ".adoc", ".html", ".css", ".scss", ".less",
    ];
    let binary_extensions: &[&str] = &[
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".ico",
        ".svg",
        ".bmp",
        ".tiff",
        ".woff",
        ".woff2",
        ".ttf",
        ".eot",
        ".otf",
        ".zip",
        ".tar",
        ".gz",
        ".rar",
        ".7z",
        ".pdf",
        ".doc",
        ".docx",
        ".xls",
        ".xlsx",
        ".mp3",
        ".mp4",
        ".wav",
        ".avi",
        ".mov",
        ".o",
        ".obj",
        ".exe",
        ".dll",
        ".class",
        ".jar",
        ".a",
        ".dylib",
        ".so",
        ".framework",
        ".dat",
        ".bin",
        ".db",
        ".sqlite",
    ];
    let binary_dirs: &[&str] = &[".xcframework/", ".framework/"];

    let mut source_count = 0usize;
    let mut config_count = 0usize;
    let mut doc_count = 0usize;
    let mut binary_count = 0usize;
    let mut other_count = 0usize;
    let mut binary_files: Vec<String> = Vec::new();

    // Language distribution from source files
    let mut lang_counts: BTreeMap<String, usize> = BTreeMap::new();

    for entry in &entries {
        if entry["type"].as_str() != Some("blob") {
            continue;
        }
        let path = entry["path"].as_str().unwrap_or("?");

        let is_binary_dir = binary_dirs.iter().any(|d| path.contains(d));
        let is_binary_ext = binary_extensions.iter().any(|ext| path.ends_with(ext));

        if is_binary_dir || is_binary_ext {
            binary_count += 1;
            binary_files.push(path.to_string());
        } else if source_extensions.iter().any(|ext| path.ends_with(ext)) {
            source_count += 1;
            let lang = detect_language(path);
            *lang_counts.entry(lang.to_string()).or_insert(0) += 1;
        } else if config_extensions.iter().any(|ext| path.ends_with(ext)) {
            config_count += 1;
        } else if doc_extensions.iter().any(|ext| path.ends_with(ext)) {
            doc_count += 1;
        } else {
            other_count += 1;
        }
    }

    // Fetch language breakdown from GitLab API
    let langs: Value = client
        .get(&format!("/projects/{encoded}/languages"), &[])
        .await
        .unwrap_or(Value::Object(serde_json::Map::new()));

    let mut out = vec![
        format!("## Project Stats: {project_name}\n"),
        "| Metric | Value |".to_string(),
        "|--------|-------|".to_string(),
        format!("| Repository size | {} |", format_size(repo_size)),
        format!("| Storage size | {} |", format_size(storage_size)),
        format!("| Total files | {} |", total_files),
        format!("| Source files | {} |", source_count),
        format!("| Config files | {} |", config_count),
        format!("| Documentation | {} |", doc_count),
        format!("| Binary files | {} |", binary_count),
        format!("| Other | {} |", other_count),
    ];

    // Languages from GitLab API
    if let Some(obj) = langs.as_object()
        && !obj.is_empty()
    {
        let mut lang_entries: Vec<(&String, f64)> = obj
            .iter()
            .filter_map(|(k, v)| v.as_f64().map(|pct| (k, pct)))
            .collect();
        lang_entries.sort_by(|a, b| b.1.total_cmp(&a.1));

        let lang_str: String = lang_entries
            .iter()
            .map(|(lang, pct)| format!("{} {:.1}%", lang, pct))
            .collect::<Vec<_>>()
            .join(", ");

        out.push(format!("\n### Languages\n{}", lang_str));
    }

    // Source files by language (from tree analysis)
    if !lang_counts.is_empty() {
        let mut sorted_langs: Vec<_> = lang_counts.iter().collect();
        sorted_langs.sort_by(|a, b| b.1.cmp(a.1));

        out.push("\n### Source Files by Language".to_string());
        for (lang, count) in sorted_langs {
            out.push(format!("- **{lang}**: {count} files"));
        }
    }

    // Binary files
    if !binary_files.is_empty() {
        out.push(format!(
            "\n### Binary Files ({} — consider LFS or CI builds)",
            binary_files.len()
        ));
        for f in binary_files.iter().take(30) {
            out.push(format!("- {f}"));
        }
        if binary_files.len() > 30 {
            out.push(format!("  ...and {} more", binary_files.len() - 30));
        }
    }

    Ok(out.join("\n"))
}

/// Get deployment frequency for a project (DORA metric).
pub async fn get_deploy_frequency(
    client: &GitLabClient,
    project_id: &str,
    environment: &str,
    days: u32,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let mut params: Vec<(&str, &str)> = vec![
        ("per_page", "100"),
        ("updated_after", &since),
        ("order_by", "updated_at"),
        ("sort", "desc"),
        ("status", "success"),
    ];
    if !environment.is_empty() {
        params.push(("environment", environment));
    }

    let deployments: Vec<Value> = client
        .get(&format!("/projects/{encoded}/deployments"), &params)
        .await?;

    Ok(render_get_deploy_frequency(project_id, days, deployments))
}

/// Rendering half of [`get_deploy_frequency`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_get_deploy_frequency(
    project_id: &str,
    days: u32,
    deployments: Vec<Value>,
) -> String {
    if deployments.is_empty() {
        return format!("No successful deployments in the last {days} days for {project_id}.");
    }

    // Group by day and environment
    let mut by_env: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    let mut deployers: BTreeMap<String, u32> = BTreeMap::new();

    for d in &deployments {
        let env_name = d["environment"]["name"].as_str().unwrap_or("?").to_string();
        let created = d["created_at"].as_str().unwrap_or("");
        let day = created.get(..10).unwrap_or(created);
        let deployer = d["user"]["username"].as_str().unwrap_or("?").to_string();

        *by_env
            .entry(env_name)
            .or_default()
            .entry(day.to_string())
            .or_default() += 1;
        *deployers.entry(deployer).or_default() += 1;
    }

    let total = deployments.len();
    let freq = total as f64 / days as f64;

    let mut lines = vec![
        format!("**Deploy Frequency: {project_id}** (last {days}d)\n"),
        "| Metric | Value |".to_string(),
        "|--------|-------|".to_string(),
        format!("| Total deploys | {} |", total),
        format!("| Per day | {:.1} |", freq),
    ];

    // Per-environment breakdown
    lines.push(String::new());
    lines.push("**By environment:**".to_string());
    for (env, days_map) in &by_env {
        let env_total: u32 = days_map.values().sum();
        let env_freq = env_total as f64 / days as f64;
        lines.push(format!(
            "- **{env}**: {env_total} deploys ({env_freq:.1}/day)"
        ));
    }

    // Per-deployer
    lines.push(String::new());
    lines.push("**By deployer:**".to_string());
    let mut sorted_deployers: Vec<_> = deployers.iter().collect();
    sorted_deployers.sort_by(|a, b| b.1.cmp(a.1));
    for (deployer, count) in sorted_deployers {
        lines.push(format!("- @{deployer}: {count} deploys"));
    }

    // Daily timeline (last 7 days max)
    let mut all_days: BTreeMap<String, u32> = BTreeMap::new();
    for days_map in by_env.values() {
        for (day, count) in days_map {
            *all_days.entry(day.clone()).or_default() += count;
        }
    }
    if all_days.len() > 1 {
        lines.push(String::new());
        lines.push("**Daily:**".to_string());
        for (day, count) in all_days.iter().rev().take(7) {
            lines.push(format!("- {day}: {count} deploys"));
        }
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternation_is_recognised_only_when_it_is_really_alternation() {
        // These would silently return nothing: GitLab matches the `|` literally,
        // and an empty result reads as "this string appears nowhere".
        assert!(looks_like_alternation("foo|bar"));
        assert!(looks_like_alternation("a|b|c"));
        assert!(looks_like_alternation(" left | right "));

        // A plain term must never be split — the retry costs API calls and would
        // relabel a legitimately empty result as something it is not.
        assert!(!looks_like_alternation("connection_config"));
        // A dangling pipe leaves only one real alternative; splitting adds nothing.
        assert!(!looks_like_alternation("foo|"));
        assert!(!looks_like_alternation("|foo"));
        assert!(!looks_like_alternation("|"));
    }

    #[test]
    fn subject_only_message_has_no_description() {
        let (title, desc) = split_commit_message("docs: add README");
        assert_eq!(title, "docs: add README");
        assert_eq!(desc, None);
    }

    #[test]
    fn body_goes_to_description_not_title() {
        let (title, desc) = split_commit_message(
            "docs: rewrite README\n\nThe old one claimed Xcode 9.4.\nIt has been wrong for years.",
        );
        assert_eq!(title, "docs: rewrite README");
        assert_eq!(
            desc.unwrap(),
            "The old one claimed Xcode 9.4.\nIt has been wrong for years."
        );
    }

    #[test]
    fn overlong_subject_is_truncated_to_gitlab_limit() {
        let long = "x".repeat(400);
        let (title, _) = split_commit_message(&long);
        assert_eq!(title.chars().count(), 255, "GitLab rejects titles over 255");
        assert!(title.ends_with('…'));
    }

    /// Byte-slicing a Cyrillic subject at 255 would land mid-codepoint and panic.
    #[test]
    fn overlong_cyrillic_subject_truncates_on_a_char_boundary() {
        let long = "я".repeat(400);
        let (title, _) = split_commit_message(&long);
        assert_eq!(title.chars().count(), 255);
        assert!(title.len() > 255, "sanity: this is multi-byte per char");
    }

    #[test]
    fn empty_subject_yields_empty_title_for_caller_to_backfill() {
        let (title, _) = split_commit_message("\n\nbody only");
        assert!(title.is_empty());
    }

    #[test]
    fn blob_search_passes_ref_through_only_when_given() {
        let with = super::blob_search_params("needle", "release/1.2", 20);
        assert!(with.contains(&("ref", "release/1.2".to_string())));
        assert!(with.contains(&("scope", "blobs".to_string())));
        let without = super::blob_search_params("needle", "", 20);
        assert!(
            without.iter().all(|(k, _)| *k != "ref"),
            "no ref means the default branch"
        );
    }

    #[test]
    fn search_code_params_accept_ref_name() {
        let p: crate::params::SearchCodeParams = serde_json::from_value(
            serde_json::json!({"query": "x", "project_id": "g/p", "ref_name": "feat/a"}),
        )
        .unwrap();
        assert_eq!(p.ref_name.as_deref(), Some("feat/a"));
    }

    #[test]
    fn search_hits_put_source_first_and_collapse_binaries_and_lockfiles() {
        use serde_json::json;
        let out = super::render_search_hits(
            "needle",
            "g/p",
            &[
                json!({"path": "assets/icon.webp", "startline": 1, "data": "RIFF\u{FFFD}\u{FFFD}WEBPVP8"}),
                json!({"path": "bun.lock", "startline": 62, "data": "\"needle\": \"1.0\""}),
                json!({"path": "src/app.ts", "startline": 7, "data": "const needle = 1;"}),
                json!({"path": "data/blob.dat", "startline": 1, "data": "\u{1}\u{2}\u{3}ab"}),
            ],
        );
        assert!(out.contains("4 results"));
        assert!(out.contains("**src/app.ts:7**") && out.contains("const needle = 1;"));
        assert!(out.contains("_Also in lockfiles (1):_ bun.lock:62"));
        assert!(out.contains(
            "_Also in binary files (2), preview omitted:_ assets/icon.webp, data/blob.dat"
        ));
        assert!(!out.contains("WEBPVP8"), "no raw bytes in the output");
        assert!(out.find("src/app.ts").unwrap() < out.find("bun.lock").unwrap());
    }

    #[test]
    fn binary_detection_by_extension_and_content() {
        assert!(super::is_binary_hit("a/B.PNG", "text"));
        assert!(!super::is_binary_hit(
            "a/b.rs",
            "fn main() {}\n\tlet x = 1;"
        ));
        assert!(super::is_binary_hit("a/b", "\u{0}\u{0}\u{0}x"));
        assert!(!super::is_binary_hit("a/b.txt", ""));
        assert!(super::is_lockfile("web/package-lock.json") && !super::is_lockfile("src/lock.rs"));
    }

    #[test]
    fn binary_threshold_is_more_than_a_tenth_and_short_text_is_text() {
        assert!(
            !super::is_binary_hit("a.txt", "ab"),
            "short plain text is text"
        );
        let one_in_ten = format!("{}{}", "\u{1}", "a".repeat(9));
        assert!(
            !super::is_binary_hit("a.txt", &one_in_ten),
            "exactly 10% junk is not binary"
        );
        let two_in_ten = format!("{}{}", "\u{1}\u{2}", "a".repeat(8));
        assert!(super::is_binary_hit("a.txt", &two_in_ten));
    }

    #[test]
    fn previews_are_cut_only_beyond_two_hundred_characters() {
        let hit = |data: &str| {
            super::render_search_hits(
                "q",
                "p",
                &[serde_json::json!({"path": "a.rs", "startline": 1, "data": data})],
            )
        };
        assert!(hit("short").contains("```\nshort\n```"));
        let exact = "x".repeat(200);
        assert!(
            hit(&exact).contains(&format!("```\n{exact}\n```")),
            "200 characters are shown whole"
        );
        assert!(hit(&"x".repeat(201)).contains(&format!("{}...", "x".repeat(200))));
    }

    #[test]
    fn compare_lists_cap_at_twenty_commits_and_fifty_files() {
        use serde_json::json;
        let commits = |n: usize| {
            (0..n)
                .map(|i| json!({"short_id": format!("c{i}"), "title": "t", "author_name": "a"}))
                .collect::<Vec<_>>()
        };
        let files = |n: usize| {
            (0..n)
                .map(|i| json!({"new_path": format!("f{i}.rs"), "diff": "+x\n"}))
                .collect::<Vec<_>>()
        };
        let render = |c, f| {
            super::render_compare_branches(
                "p",
                "a",
                "b",
                json!({"commits": commits(c), "diffs": files(f)}),
            )
        };
        assert!(
            !render(20, 50).contains("more"),
            "at the caps nothing is elided"
        );
        let over = render(21, 51);
        assert!(
            over.contains("...and 1 more") && over.contains("...and 1 more files"),
            "{over}"
        );
    }

    #[test]
    fn deploy_timeline_needs_more_than_one_day() {
        use serde_json::json;
        let d = |day: &str| json!({"created_at": format!("{day}T10:00:00Z"), "environment": {"name": "prod"}, "user": {"username": "ada"}});
        assert!(
            !super::render_get_deploy_frequency("p", 30, vec![d("2026-01-01"), d("2026-01-01")])
                .contains("**Daily:**")
        );
        assert!(
            super::render_get_deploy_frequency("p", 30, vec![d("2026-01-01"), d("2026-01-02")])
                .contains("**Daily:**")
        );
    }
}
