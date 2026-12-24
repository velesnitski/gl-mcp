//! GitHub answered in GitLab's shape (ADR 096).
//!
//! Tools ask [`GitLabClient`] for GitLab paths. For a GitHub client, `get` lands here:
//! the path is translated, and the answer is reshaped into the GitLab JSON the tools
//! already read. Read-only, one repository at a time.
//!
//! Tools treat many failed requests as "no data", which is only safe when the failure
//! means "does not exist". Anything else that makes an answer incomplete is recorded
//! with [`note`], and the server puts it on top of the tool's output.

mod shape;
#[cfg(test)]
mod tests;

use crate::client::GitLabClient;
use crate::error::{Error, Result};
use futures::stream::{self, StreamExt as _};
use reqwest::StatusCode;
use serde_json::{Value, json};
pub(crate) use shape::*;
use std::cell::RefCell;
use std::collections::BTreeSet;

pub(crate) const API: &str = "https://api.github.com";

/// Name of the built-in instance.
pub const INSTANCE: &str = "github";

const CONCURRENCY: usize = 8;
/// Pages of 100 read while looking for the pull requests or files a call needs.
const MAX_PAGES: usize = 10;
/// Each branch or tag needs its own call for its commit; longer lists go without.
const MAX_REF_COMMITS: usize = 50;

/// Tools tested against GitHub. Any other tool refuses a GitHub target, so a request
/// that has no translation can never read as "nothing found".
pub const TOOLS: &[&str] = &[
    "analyze_file",
    "analyze_project",
    "audit_dependencies",
    "compare_branches",
    "generate_ai_adoption_report",
    "get_ai_adoption",
    "get_code_hotspots",
    "get_commit_diff",
    "get_contributors",
    "get_file_content",
    "get_issue",
    "get_languages",
    "get_merge_base",
    "get_merge_request",
    "get_milestones",
    "get_mr_categories",
    "get_mr_changes",
    "get_mr_discussions",
    "get_mr_review_depth",
    "get_mr_size_trend",
    "get_mr_timeline",
    "get_mr_turnaround",
    "get_project",
    "get_review_load",
    "get_reviewer_velocity",
    "get_tree",
    "list_branches",
    "list_commits",
    "list_labels",
    "list_merge_requests",
    "list_tags",
    "search_issues",
    "validate_commit",
    "validate_mr",
    "validate_mr_changes",
    "validate_project_commits",
];

tokio::task_local! {
    static NOTES: RefCell<BTreeSet<String>>;
}

/// Run a tool and collect what made its GitHub data incomplete.
pub(crate) async fn with_notes<F: Future>(work: F) -> (F::Output, Vec<String>) {
    NOTES
        .scope(RefCell::default(), async {
            let out = work.await;
            (out, NOTES.with(|n| n.take().into_iter().collect()))
        })
        .await
}

fn note(text: impl Into<String>) {
    let text = text.into();
    tracing::warn!("github: {text}");
    // Outside a tool call (CLI reports) the log line is all there is.
    let _ = NOTES.try_with(|n| n.borrow_mut().insert(text));
}

/// `owner/repo` from a GitHub link: `https://github.com/o/r`, `github.com/o/r.git`,
/// `git@github.com:o/r.git`, or any deeper page of the repo.
pub fn github_repo(input: &str) -> Option<String> {
    let rest = github_path(input)?;
    let mut parts = rest.split(['/', '?', '#']).filter(|p| !p.is_empty());
    repo_name(parts.next()?, parts.next()?)
}

/// What follows the host in a GitHub link; `None` for anything else.
fn github_path(input: &str) -> Option<&str> {
    let s = input.trim();
    if let Some(rest) = s.strip_prefix("git@github.com:") {
        return Some(rest);
    }
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);
    s.strip_prefix("www.")
        .unwrap_or(s)
        .strip_prefix("github.com")
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn repo_name(owner: &str, repo: &str) -> Option<String> {
    let repo = repo.trim_end_matches(".git");
    let ok = |p: &str| {
        !matches!(p, "" | "." | "..")
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (ok(owner) && ok(repo)).then(|| format!("{owner}/{repo}"))
}

/// Does this tool call name a GitHub target, by link or by `instance`?
pub(crate) fn is_target(args: &serde_json::Map<String, Value>) -> bool {
    args.get("instance").and_then(Value::as_str) == Some(INSTANCE)
        || ["project_id", "group_id", "group_path", "project"]
            .iter()
            .filter_map(|k| args.get(*k)?.as_str())
            .any(|v| github_path(v).is_some())
}

type Params<'a> = &'a [(&'a str, &'a str)];

fn param<'a>(params: Params<'a>, key: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(k, v)| *k == key && !v.is_empty())
        .map(|(_, v)| *v)
}

/// Report filters this route would otherwise drop without a word.
fn known(params: Params<'_>, keys: &[&str]) {
    for (k, v) in params {
        if !v.is_empty() && !keys.contains(k) {
            note(format!("the `{k}` filter is not available and was ignored"));
        }
    }
}

fn number(params: Params<'_>, key: &str, default: usize) -> usize {
    param(params, key)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// GitHub wants a full timestamp where GitLab also takes a bare date.
fn timestamp(value: &str) -> Result<String> {
    let full = if value.len() == 10 {
        format!("{value}T00:00:00Z")
    } else {
        value.to_string()
    };
    chrono::DateTime::parse_from_rfc3339(&full)
        .map(|t| {
            t.to_utc()
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        })
        .map_err(|_| Error::user_input(format!("`{value}` is not a date (YYYY-MM-DD).")))
}

/// Path segments encoded one by one: `/` stays a separator.
fn encode_path(path: &str) -> String {
    path.trim_matches('/')
        .split('/')
        .map(|s| urlencoding::encode(s).into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn status_of(e: &Error) -> Option<StatusCode> {
    match e {
        Error::GitLab { status, .. } => Some(*status),
        _ => None,
    }
}

struct Repo<'a> {
    client: &'a GitLabClient,
    /// `/repos/{owner}/{repo}` or `/repositories/{id}`.
    base: String,
    /// `owner/repo`; empty for a numeric id.
    name: String,
}

/// Answer a GitLab GET from GitHub.
pub(crate) async fn get(client: &GitLabClient, path: &str, params: Params<'_>) -> Result<Value> {
    let segments: Vec<String> = path
        .trim_start_matches('/')
        .split('/')
        .map(|s| urlencoding::decode(s).map_or_else(|_| s.to_string(), |d| d.into_owned()))
        .collect();
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    let ["projects", id, rest @ ..] = segments.as_slice() else {
        return Err(unsupported(&segments));
    };
    let repo = Repo::new(client, id)?;
    match rest {
        [] => repo.api("", &[], true).await.map(|r| project(&r)),
        ["languages"] => repo
            .api("/languages", &[], false)
            .await
            .map(|l| languages(&l)),
        ["labels"] => repo.list("/labels", params, label).await,
        ["milestones"] => repo.milestones(params).await,
        ["issues"] => repo.issues(params).await,
        ["issues", n] => repo.issue(n).await,
        ["issues", n, "notes"] => repo.issue_notes(n).await.map(Value::Array),
        ["merge_requests"] => repo.pulls(params).await,
        ["merge_requests", n] => repo
            .api(&format!("/pulls/{n}"), &[], false)
            .await
            .map(|p| pull(&p)),
        ["merge_requests", n, "changes"] => repo.pull_changes(n).await,
        ["merge_requests", n, "commits"] => {
            repo.list(&format!("/pulls/{n}/commits"), params, commit)
                .await
        }
        ["merge_requests", n, "notes"] => repo.pull_notes(n).await.map(Value::Array),
        ["merge_requests", n, "discussions"] => {
            repo.pull_notes(n).await.map(|notes| discussions(&notes))
        }
        ["repository", rest @ ..] => match rest {
            ["tree"] => repo.tree(params).await,
            ["files", file] => repo.file(file, params).await,
            ["files", file, "raw"] => {
                let file = repo.file(file, params).await?;
                crate::tools::encoding::file_text(&file).map(Value::String)
            }
            ["commits"] => repo.commits(params).await,
            ["commits", sha] => repo.commit(sha).await.map(|c| commit(&c)),
            ["commits", sha, "diff"] => repo.commit_diff(sha).await,
            ["branches"] => repo.refs("/branches", params).await,
            ["tags"] => repo.refs("/tags", params).await,
            ["contributors"] => repo.contributors().await,
            ["compare"] => {
                let refs = (param(params, "from"), param(params, "to"));
                let c = repo.compare(refs.0, refs.1).await?;
                Ok(json!({
                    "commits": items(&c["commits"]).map(commit).collect::<Vec<_>>(),
                    "diffs": diffs(&c["files"]),
                }))
            }
            ["merge_base"] => {
                let refs: Vec<&str> = params
                    .iter()
                    .filter(|(k, _)| *k == "refs[]")
                    .map(|(_, v)| *v)
                    .collect();
                let [a, b] = refs[..] else {
                    return Err(Error::user_input(
                        "on GitHub a merge base takes exactly two refs.",
                    ));
                };
                let c = repo.compare(Some(a), Some(b)).await?;
                Ok(commit(&c["merge_base_commit"]))
            }
            _ => Err(unsupported(&segments)),
        },
        _ => Err(unsupported(&segments)),
    }
}

fn unsupported(segments: &[&str]) -> Error {
    let what = segments
        .iter()
        .filter(|s| s.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    let msg = format!("`{what}` is not supported on GitHub");
    note(msg.clone());
    Error::UserInput(msg)
}

/// Reviewers of finished pull requests: everyone but the author who submitted a
/// review. The list itself only carries reviews still being waited for.
pub(crate) async fn add_reviewers(
    client: &GitLabClient,
    id: &str,
    mrs: &mut [Value],
    wanted: impl Fn(&Value) -> bool,
) -> Result<()> {
    let repo = &Repo::new(client, id)?;
    let numbers: Vec<(usize, u64)> = mrs
        .iter()
        .enumerate()
        .filter(|(_, m)| wanted(m))
        .filter_map(|(i, m)| Some((i, m["iid"].as_u64()?)))
        .collect();
    let reviews: Vec<(usize, Result<Value>)> = stream::iter(numbers)
        .map(|(i, n)| async move { (i, repo.reviews(&n.to_string()).await) })
        .buffered(CONCURRENCY)
        .collect()
        .await;
    for (i, r) in reviews {
        if let Ok(r) = r {
            mrs[i]["reviewers"] = reviewers(&r, mrs[i]["author"]["username"].as_str());
        }
    }
    Ok(())
}

impl<'a> Repo<'a> {
    fn new(client: &'a GitLabClient, id: &str) -> Result<Self> {
        let (base, name) = if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
            (format!("/repositories/{id}"), String::new())
        } else {
            let name = github_repo(id)
                .or_else(|| id.split_once('/').and_then(|(o, r)| repo_name(o, r)))
                .ok_or_else(|| {
                    Error::user_input(format!(
                        "`{id}` is not a GitHub repository: give a link or `owner/repo`."
                    ))
                })?;
            (format!("/repos/{name}"), name)
        };
        Ok(Self { client, base, name })
    }

    /// One GitHub call. A missing thing is a normal answer; any other failure is noted,
    /// because callers may turn it into an empty result.
    async fn call(&self, path: &str, query: Params<'_>, cached: bool) -> Result<Value> {
        let body = if cached {
            self.client.get_text_cached(path, query).await
        } else {
            self.client.get_text_raw(path, query).await
        };
        match body {
            Ok(b) if b.is_empty() => Ok(Value::Null),
            Ok(b) => Ok(serde_json::from_str(&b)?),
            Err(e) => {
                if !matches!(
                    status_of(&e),
                    Some(StatusCode::NOT_FOUND | StatusCode::CONFLICT)
                ) {
                    note(format!("a request failed: {}", e.short_message()));
                }
                Err(e)
            }
        }
    }

    async fn api(&self, path: &str, query: Params<'_>, cached: bool) -> Result<Value> {
        self.call(&format!("{}{path}", self.base), query, cached)
            .await
    }

    /// A list whose paging works as in GitLab.
    async fn list(
        &self,
        path: &str,
        params: Params<'_>,
        shape: fn(&Value) -> Value,
    ) -> Result<Value> {
        known(params, &["per_page", "page"]);
        let query: Vec<_> = params
            .iter()
            .copied()
            .filter(|(k, _)| matches!(*k, "per_page" | "page"))
            .collect();
        let list = self.api(path, &query, false).await?;
        Ok(items(&list).map(shape).collect())
    }

    /// Every page of a list, up to `max` items; noted when there may be more.
    async fn all(&self, path: &str, max: usize, what: &str) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        for page in 1.. {
            let page = page.to_string();
            let batch = self
                .api(path, &[("per_page", "100"), ("page", &page)], true)
                .await?;
            let n = items(&batch).count();
            out.extend(items(&batch).cloned());
            if n < 100 {
                break;
            }
            if out.len() >= max {
                note(format!("only the first {} {what} were read", out.len()));
                break;
            }
        }
        Ok(out)
    }

    async fn tree(&self, params: Params<'_>) -> Result<Value> {
        known(params, &["per_page", "page", "path", "ref", "recursive"]);
        let dir = param(params, "path").unwrap_or("").trim_matches('/');
        let at = param(params, "ref").unwrap_or("HEAD");
        let entries: Vec<Value> = if param(params, "recursive") == Some("true") {
            let path = format!("/git/trees/{}", urlencoding::encode(at));
            // One answer holds every file, so later pages come from the cache.
            let t = match self.api(&path, &[("recursive", "1")], true).await {
                Ok(t) => t,
                // An empty repository has no tree; GitLab says 404 for that.
                Err(Error::GitLab {
                    host,
                    status,
                    message,
                }) if status == StatusCode::CONFLICT => {
                    return Err(Error::GitLab {
                        host,
                        status: StatusCode::NOT_FOUND,
                        message,
                    });
                }
                // A caller may read 404 as "empty", which a typo or a private
                // repository is not.
                Err(e) if status_of(&e) == Some(StatusCode::NOT_FOUND) => {
                    let msg = format!(
                        "`{}` at `{at}` was not found, or the token cannot read it",
                        self.name
                    );
                    note(msg.clone());
                    return Err(Error::UserInput(msg));
                }
                Err(e) => return Err(e),
            };
            if t["truncated"].as_bool() == Some(true) {
                note("the repository is too large for one file list, so some files are missing");
            }
            let prefix = if dir.is_empty() {
                String::new()
            } else {
                format!("{dir}/")
            };
            items(&t["tree"])
                .filter(|e| e["path"].as_str().is_some_and(|p| p.starts_with(&prefix)))
                .map(entry)
                .collect()
        } else {
            let listing = self.contents(dir, at).await?;
            if items(&listing).count() >= 1000 {
                note(format!(
                    "only the first 1000 entries of `{dir}` were listed"
                ));
            }
            items(&listing).map(entry).collect()
        };
        let size = number(params, "per_page", 20).clamp(1, 100);
        let skip = (number(params, "page", 1).max(1) - 1) * size;
        Ok(entries.into_iter().skip(skip).take(size).collect())
    }

    async fn contents(&self, path: &str, at: &str) -> Result<Value> {
        let query: &[(&str, &str)] = if at == "HEAD" { &[] } else { &[("ref", at)] };
        self.api(&format!("/contents/{}", encode_path(path)), query, true)
            .await
    }

    async fn file(&self, path: &str, params: Params<'_>) -> Result<Value> {
        let at = param(params, "ref").unwrap_or("HEAD");
        let file = self.contents(path, at).await?;
        if file.is_array() {
            return Err(Error::NotFound(format!("`{path}` is a directory")));
        }
        // Past 1 MB the content is left out here and only the blob has it.
        if file["encoding"].as_str() == Some("none")
            && let Some(sha) = file["sha"].as_str()
        {
            return self.api(&format!("/git/blobs/{sha}"), &[], false).await;
        }
        Ok(file)
    }

    async fn commits(&self, params: Params<'_>) -> Result<Value> {
        known(
            params,
            &[
                "per_page", "page", "ref_name", "since", "until", "path", "all",
            ],
        );
        if param(params, "all") == Some("true") {
            note("commits were read from the default branch only");
        }
        let mut query: Vec<(&str, String)> = Vec::new();
        for (k, v) in params.iter().filter(|(_, v)| !v.is_empty()) {
            match *k {
                "ref_name" => query.push(("sha", v.to_string())),
                "since" | "until" => query.push((k, timestamp(v)?)),
                "path" | "per_page" | "page" => query.push((k, v.to_string())),
                _ => {}
            }
        }
        let query: Vec<_> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let list = self.api("/commits", &query, false).await?;
        Ok(items(&list).map(commit).collect())
    }

    async fn commit(&self, sha: &str) -> Result<Value> {
        // Asked twice in a row by most callers: once for the commit, once for its diff.
        self.api(&format!("/commits/{}", urlencoding::encode(sha)), &[], true)
            .await
    }

    async fn commit_diff(&self, sha: &str) -> Result<Value> {
        let c = self.commit(sha).await?;
        if items(&c["files"]).count() >= 300 {
            note("only the first 300 files of a commit were read");
        }
        Ok(diffs(&c["files"]))
    }

    async fn compare(&self, from: Option<&str>, to: Option<&str>) -> Result<Value> {
        let (Some(from), Some(to)) = (from, to) else {
            return Err(Error::user_input("two refs are needed."));
        };
        let c = self
            .api(
                &format!(
                    "/compare/{}...{}",
                    urlencoding::encode(from),
                    urlencoding::encode(to)
                ),
                &[],
                false,
            )
            .await?;
        let read = items(&c["commits"]).count() as u64;
        if c["total_commits"].as_u64().is_some_and(|t| t > read) {
            note(format!(
                "only {read} of {} commits were compared",
                c["total_commits"]
            ));
        }
        if items(&c["files"]).count() >= 300 {
            note("only the first 300 changed files were compared");
        }
        Ok(c)
    }

    /// Branches or tags, with the commit each points at.
    async fn refs(&self, path: &str, params: Params<'_>) -> Result<Value> {
        known(params, &["per_page", "page", "search", "sort", "order_by"]);
        let size = number(params, "per_page", 20).clamp(1, 100);
        let skip = (number(params, "page", 1).max(1) - 1) * size;
        let mut found: Vec<Value> = if let Some(search) = param(params, "search") {
            let search = search.to_lowercase();
            self.all(path, MAX_PAGES * 100, "names")
                .await?
                .into_iter()
                .filter(|r| {
                    r["name"]
                        .as_str()
                        .is_some_and(|n| n.to_lowercase().contains(&search))
                })
                .skip(skip)
                .take(size)
                .collect()
        } else {
            let query: Vec<_> = params
                .iter()
                .copied()
                .filter(|(k, _)| matches!(*k, "per_page" | "page"))
                .collect();
            items(&self.api(path, &query, false).await?)
                .cloned()
                .collect()
        };
        if found.len() == size {
            note("GitHub lists branches and tags by name, so newer ones may be left out");
        }
        let default = self.api("", &[], true).await?["default_branch"].clone();
        if found.len() <= MAX_REF_COMMITS {
            let shas: Vec<String> = found
                .iter()
                .map(|r| r["commit"]["sha"].as_str().unwrap_or("").to_string())
                .collect();
            let commits: Vec<Result<Value>> = stream::iter(shas)
                .map(|sha| async move { self.commit(&sha).await })
                .buffered(CONCURRENCY)
                .collect()
                .await;
            for (r, c) in found.iter_mut().zip(commits) {
                if let Ok(c) = c {
                    r["commit"] = c;
                }
            }
        }
        Ok(found
            .iter()
            .map(|r| {
                json!({
                    "name": r["name"],
                    "default": r["name"] == default,
                    "protected": r["protected"],
                    "commit": commit(&r["commit"]),
                })
            })
            .collect())
    }

    async fn contributors(&self) -> Result<Value> {
        let list = self
            .api(
                "/contributors",
                &[("per_page", "100"), ("anon", "1")],
                false,
            )
            .await?;
        if items(&list).count() == 100 {
            note("only the 100 most active contributors were read");
        }
        Ok(items(&list).map(contributor).collect())
    }

    async fn milestones(&self, params: Params<'_>) -> Result<Value> {
        known(params, &["per_page", "page", "state"]);
        let state = match param(params, "state") {
            Some("active") => "open",
            Some("closed") => "closed",
            _ => "all",
        };
        let size = number(params, "per_page", 20).to_string();
        let page = number(params, "page", 1).to_string();
        let query = [("state", state), ("per_page", &size), ("page", &page)];
        let list = self.api("/milestones", &query, false).await?;
        Ok(items(&list).map(milestone).collect())
    }

    /// Issues come from search: the plain list mixes in pull requests, and has no
    /// text filter.
    async fn issues(&self, params: Params<'_>) -> Result<Value> {
        known(
            params,
            &[
                "per_page",
                "page",
                "order_by",
                "sort",
                "search",
                "state",
                "labels",
                "assignee_username",
            ],
        );
        if self.name.is_empty() {
            return Err(Error::user_input("give the repository as `owner/repo`."));
        }
        let mut q = format!("repo:{} is:issue", self.name);
        match param(params, "state") {
            Some("opened") => q.push_str(" state:open"),
            Some("closed") => q.push_str(" state:closed"),
            _ => {}
        }
        for l in param(params, "labels").unwrap_or("").split(',') {
            let l = l.trim().replace('"', "");
            if !l.is_empty() {
                q.push_str(&format!(" label:\"{l}\""));
            }
        }
        if let Some(a) = param(params, "assignee_username") {
            q.push_str(&format!(" assignee:{a}"));
        }
        if let Some(s) = param(params, "search") {
            q.push_str(&format!(" {s}"));
        }
        let size = number(params, "per_page", 20).clamp(1, 100).to_string();
        let page = number(params, "page", 1).to_string();
        let sort = if param(params, "order_by") == Some("created_at") {
            "created"
        } else {
            "updated"
        };
        let found = self
            .call(
                "/search/issues",
                &[
                    ("q", q.as_str()),
                    ("sort", sort),
                    ("order", param(params, "sort").unwrap_or("desc")),
                    ("per_page", &size),
                    ("page", &page),
                ],
                false,
            )
            .await?;
        if found["incomplete_results"].as_bool() == Some(true) {
            note("the issue search timed out, so some issues are missing");
        }
        Ok(items(&found["items"])
            .map(|i| issue(i, &self.name))
            .collect())
    }

    async fn issue(&self, n: &str) -> Result<Value> {
        let i = self.api(&format!("/issues/{n}"), &[], false).await?;
        if i["pull_request"].is_object() {
            return Err(Error::user_input(format!(
                "#{n} is a pull request: use `get_merge_request`."
            )));
        }
        Ok(issue(&i, &self.name))
    }

    async fn issue_notes(&self, n: &str) -> Result<Vec<Value>> {
        let list = self
            .all(&format!("/issues/{n}/comments"), 300, "comments")
            .await?;
        Ok(list.iter().map(comment).collect())
    }

    async fn reviews(&self, n: &str) -> Result<Value> {
        self.api(&format!("/pulls/{n}/reviews"), &[("per_page", "100")], true)
            .await
    }

    /// Comments, line comments and reviews of a pull request, oldest first.
    async fn pull_notes(&self, n: &str) -> Result<Vec<Value>> {
        let lines_path = format!("/pulls/{n}/comments");
        let (comments, lines, reviews) = futures::join!(
            self.issue_notes(n),
            self.all(&lines_path, 300, "line comments"),
            self.reviews(n),
        );
        let mut notes = comments?;
        notes.extend(lines?.iter().map(comment));
        notes.extend(items(&reviews?).filter_map(review));
        notes.sort_by(|a, b| a["created_at"].as_str().cmp(&b["created_at"].as_str()));
        Ok(notes)
    }

    async fn pull_changes(&self, n: &str) -> Result<Value> {
        let files = self
            .all(&format!("/pulls/{n}/files"), 3000, "changed files")
            .await?;
        Ok(json!({ "changes": diffs(&Value::Array(files)) }))
    }

    /// Pull requests, filtered here: GitHub's list cannot filter by merge, author or
    /// date. Newest first, so reading stops at the first one too old to match.
    async fn pulls(&self, params: Params<'_>) -> Result<Value> {
        known(
            params,
            &[
                "per_page",
                "page",
                "order_by",
                "sort",
                "state",
                "author_username",
                "scope",
                "created_after",
                "created_before",
                "updated_after",
            ],
        );
        if let Some(scope) = param(params, "scope").filter(|s| *s != "all") {
            note(format!("`scope={scope}` is not available and was ignored"));
        }
        let date = |key| param(params, key).map(timestamp).transpose();
        let (created_after, created_before, updated_after) = (
            date("created_after")?,
            date("created_before")?,
            date("updated_after")?,
        );
        let state = param(params, "state").unwrap_or("all");
        let author = param(params, "author_username");
        let by_update = param(params, "order_by") == Some("updated_at");
        let (sort, key) = if by_update {
            ("updated", "updated_at")
        } else {
            ("created", "created_at")
        };
        let order = param(params, "sort").unwrap_or("desc");
        // Never updated before it was created, so a creation bound works for both.
        let oldest = match (&updated_after, &created_after) {
            (Some(u), Some(c)) if by_update => Some(u.max(c)),
            (Some(u), None) if by_update => Some(u),
            _ => created_after.as_ref(),
        };
        let size = number(params, "per_page", 20).clamp(1, 100);
        let need = number(params, "page", 1).max(1) * size;
        let within = |v: &Value, after: &Option<String>| match (v.as_str(), after) {
            (Some(v), Some(a)) => v >= a.as_str(),
            _ => true,
        };
        let mut found: Vec<Value> = Vec::new();
        for page in 1..=MAX_PAGES {
            let page_s = page.to_string();
            let batch = self
                .api(
                    "/pulls",
                    &[
                        (
                            "state",
                            match state {
                                "opened" => "open",
                                "closed" | "merged" => "closed",
                                _ => "all",
                            },
                        ),
                        ("sort", sort),
                        ("direction", order),
                        ("per_page", "100"),
                        ("page", &page_s),
                    ],
                    false,
                )
                .await?;
            let last = items(&batch).count() < 100;
            let past = order == "desc"
                && items(&batch)
                    .last()
                    .and_then(|p| p[key].as_str())
                    .is_some_and(|d| oldest.is_some_and(|o| d < o.as_str()));
            found.extend(items(&batch).map(pull).filter(|p| {
                (state == "all" || p["state"] == state)
                    && author.is_none_or(|a| {
                        p["author"]["username"]
                            .as_str()
                            .is_some_and(|u| u.eq_ignore_ascii_case(a.trim_start_matches('@')))
                    })
                    && within(&p["created_at"], &created_after)
                    && within(&p["updated_at"], &updated_after)
                    && created_before
                        .as_ref()
                        .is_none_or(|b| p["created_at"].as_str().is_some_and(|c| c <= b.as_str()))
            }));
            if last || past || found.len() >= need {
                break;
            }
            if page == MAX_PAGES {
                note(format!(
                    "only {} pull requests were searched",
                    MAX_PAGES * 100
                ));
            }
        }
        let mut out: Vec<Value> = found.into_iter().skip(need - size).take(size).collect();
        if state == "merged" {
            let id = self
                .base
                .rsplit_once("/repositories/")
                .map_or(self.name.as_str(), |(_, id)| id);
            add_reviewers(self.client, id, &mut out, |_| true).await?;
        }
        Ok(Value::Array(out))
    }
}
