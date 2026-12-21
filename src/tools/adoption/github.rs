//! GitHub as a second source for the adoption scan (ADR 094).
//!
//! One repository per call, read through the REST API and reshaped into the
//! GitLab JSON the scan already reads, so detection, scoring and rendering stay
//! shared. The token comes from `GITHUB_TOKEN` only, never from a tool argument,
//! so it cannot end up in a transcript or a log line.

use super::*;
use crate::error::Error;
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue};
use serde_json::json;

const API: &str = "https://api.github.com";

/// `owner/repo` from a GitHub link: `https://github.com/o/r`, `github.com/o/r.git`,
/// `git@github.com:o/r.git`, or any deeper page of the repo.
pub fn github_repo(input: &str) -> Option<String> {
    let s = input.trim();
    let rest = s
        .strip_prefix("git@github.com:")
        .map(|r| format!("github.com/{r}"))
        .unwrap_or_else(|| {
            let r = s
                .strip_prefix("https://")
                .or_else(|| s.strip_prefix("http://"))
                .unwrap_or(s);
            r.strip_prefix("www.").unwrap_or(r).to_string()
        });
    let rest = rest.strip_prefix("github.com/")?;
    let mut parts = rest.split(['/', '?', '#']).filter(|p| !p.is_empty());
    let owner = parts.next()?;
    let repo = parts.next()?.trim_end_matches(".git");
    let ok = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (ok(owner) && ok(repo)).then(|| format!("{owner}/{repo}"))
}

/// Read-only client for one repository.
pub(super) struct GitHub {
    http: reqwest::Client,
    repo: String,
}

impl GitHub {
    pub(super) fn new(repo: &str) -> Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github+json"),
        );
        if let Ok(token) = std::env::var("GITHUB_TOKEN")
            && !token.trim().is_empty()
        {
            let mut value = HeaderValue::from_str(&format!("Bearer {}", token.trim()))
                .map_err(|_| Error::config("GITHUB_TOKEN is not a valid header value"))?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        let http = crate::client::http_builder()
            .user_agent(concat!("gl-mcp/", env!("CARGO_PKG_VERSION")))
            .default_headers(headers)
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| Error::config(format!("GitHub client: {e}")))?;
        Ok(Self {
            http,
            repo: repo.to_string(),
        })
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let resp = self
            .http
            .get(format!("{API}/repos/{}{path}", self.repo))
            .query(query)
            .send()
            .await?;
        let status = resp.status().as_u16();
        match status {
            200 => Ok(resp.json().await?),
            401 => Err(Error::user_input("GitHub rejected GITHUB_TOKEN (HTTP 401)")),
            404 => Err(Error::user_input(format!(
                "GitHub: {}{path} not found, or GITHUB_TOKEN cannot read it",
                self.repo
            ))),
            403 | 429 => Err(Error::other(format!(
                "GitHub refused the request (HTTP {status}): rate limit or missing access; set GITHUB_TOKEN"
            ))),
            _ => Err(Error::other(format!("GitHub API: HTTP {status}"))),
        }
    }

    /// Repository metadata; the one call whose failure fails the scan.
    pub(super) async fn meta(&self) -> Result<Value> {
        self.get("", &[]).await
    }

    /// Directory listing as GitLab tree entries, capped like a GitLab page.
    pub(super) async fn tree(&self, path: &str, limit: usize) -> Result<Vec<Value>> {
        let listing = self.get(&contents_path(path), &[]).await?;
        Ok(gh_entries(&listing).into_iter().take(limit).collect())
    }

    /// File object (`size`, base64 `content`, `encoding`): the GitLab file shape.
    pub(super) async fn file(&self, path: &str) -> Result<Value> {
        self.get(&contents_path(path), &[]).await
    }

    /// Default-branch commits. Takes the GitLab query keys the scan uses
    /// (`since`, `path`, `per_page`); GitLab's `all` (every branch) has no
    /// equivalent here and is dropped.
    pub(super) async fn commits(&self, params: &[(&str, &str)]) -> Result<Vec<Value>> {
        let query: Vec<(&str, &str)> = params
            .iter()
            .copied()
            .filter(|(k, _)| matches!(*k, "since" | "path" | "per_page"))
            .collect();
        let list = self.get("/commits", &query).await?;
        Ok(each(&list).map(gh_commit).collect())
    }

    pub(super) async fn branches(&self) -> Result<Vec<Value>> {
        let list = self.get("/branches", &[("per_page", "100")]).await?;
        Ok(each(&list).map(|b| json!({ "name": b["name"] })).collect())
    }

    /// Pull requests updated since `since`, as GitLab MRs. Reviewers come from
    /// submitted reviews, fetched only for merged AI-marked PRs: the list itself
    /// carries only pending review requests.
    pub(super) async fn pulls(&self, since: &str) -> Result<Vec<Value>> {
        let list = self
            .get(
                "/pulls",
                &[
                    ("state", "all"),
                    ("sort", "updated"),
                    ("direction", "desc"),
                    ("per_page", "50"),
                ],
            )
            .await?;
        let mut out = Vec::new();
        for p in each(&list).filter(|p| p["updated_at"].as_str().unwrap_or("") >= since) {
            let needs_reviews =
                !p["merged_at"].is_null() && is_ai_mr_description(p["body"].as_str().unwrap_or(""));
            let reviews = if needs_reviews {
                let n = p["number"].as_u64().unwrap_or(0);
                self.get(&format!("/pulls/{n}/reviews"), &[("per_page", "100")])
                    .await
                    .or_default_logged()
            } else {
                Value::Null
            };
            out.push(gh_pull(p, &reviews));
        }
        Ok(out)
    }
}

fn contents_path(path: &str) -> String {
    if path.is_empty() {
        "/contents".to_string()
    } else {
        format!("/contents/{path}")
    }
}

fn each(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// Contents listing → GitLab tree entries (`dir` → `tree`, anything else → `blob`).
pub(super) fn gh_entries(listing: &Value) -> Vec<Value> {
    each(listing)
        .map(|e| {
            let kind = if e["type"].as_str() == Some("dir") {
                "tree"
            } else {
                "blob"
            };
            json!({ "name": e["name"], "type": kind })
        })
        .collect()
}

/// GitHub commit → the GitLab commit fields the scan reads.
pub(super) fn gh_commit(c: &Value) -> Value {
    let message = c["commit"]["message"].as_str().unwrap_or("");
    let sha = c["sha"].as_str().unwrap_or("");
    json!({
        "id": sha,
        "short_id": sha.chars().take(8).collect::<String>(),
        "title": message.lines().next().unwrap_or(""),
        "message": message,
        "author_name": c["commit"]["author"]["name"],
        "author_email": c["commit"]["author"]["email"],
        "author_username": c["author"]["login"],
        "created_at": c["commit"]["author"]["date"],
    })
}

/// GitHub pull request (+ its submitted reviews) → the GitLab MR fields the scan
/// reads. Reviewers are other people who submitted a review.
pub(super) fn gh_pull(p: &Value, reviews: &Value) -> Value {
    let author = p["user"]["login"].as_str().unwrap_or("");
    let state = if !p["merged_at"].is_null() {
        "merged"
    } else if p["state"].as_str() == Some("open") {
        "opened"
    } else {
        "closed"
    };
    let mut reviewers: Vec<&str> = each(reviews)
        .filter(|r| r["state"].as_str() != Some("PENDING"))
        .filter_map(|r| r["user"]["login"].as_str())
        .filter(|login| *login != author)
        .collect();
    reviewers.sort_unstable();
    reviewers.dedup();
    json!({
        "description": p["body"].as_str().unwrap_or(""),
        "state": state,
        "author": { "username": author },
        "reviewers": reviewers.iter().map(|r| json!({ "username": r })).collect::<Vec<_>>(),
        "updated_at": p["updated_at"],
    })
}

/// Scan one GitHub repository into the same `AdoptionScan` a GitLab project gives.
pub(crate) async fn scan_github(
    repo: &str,
    days: u32,
    dormant_days: u32,
    author: Option<&str>,
) -> Result<AdoptionScan> {
    let gh = GitHub::new(repo)?;
    let meta = gh.meta().await?;
    let path = meta["full_name"].as_str().unwrap_or(repo).to_string();
    let web_url = meta["html_url"].as_str().unwrap_or("").to_string();
    let default_branch = meta["default_branch"]
        .as_str()
        .unwrap_or("main")
        .to_string();
    let pushed = meta["pushed_at"].as_str().unwrap_or("");
    let last_activity: String = pushed.chars().take(10).collect();
    let mut scan = AdoptionScan {
        group: scan_label(&path, author),
        days,
        dormant_days,
        active: Vec::new(),
        dormant: Vec::new(),
    };
    if is_dormant(pushed, dormant_days) {
        scan.dormant.push(DormantRepo {
            team: team_of(&path),
            path,
            last_activity,
            web_url,
        });
        return Ok(scan);
    }
    let since = window_start(days);
    let markers = scan_repo(&Source::GitHub(&gh), &default_branch, &since, author).await;
    scan.active.push(RepoResult {
        team: team_of(&path),
        path,
        last_activity,
        web_url,
        default_branch,
        markers,
    });
    Ok(scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_repo_links() {
        let want = Some("acme/widget".to_string());
        assert_eq!(github_repo("https://github.com/acme/widget"), want);
        assert_eq!(github_repo("github.com/acme/widget.git"), want);
        assert_eq!(github_repo("git@github.com:acme/widget.git"), want);
        assert_eq!(
            github_repo("https://www.github.com/acme/widget/tree/main/src"),
            want
        );
        assert_eq!(
            github_repo("https://github.com/acme/widget?tab=readme"),
            want
        );
        assert_eq!(github_repo("https://github.com/acme"), None);
        assert_eq!(github_repo("acme/widget"), None, "bare paths stay GitLab");
        assert_eq!(github_repo("https://gitlab.example.com/acme/widget"), None);
        assert_eq!(github_repo("https://github.com/acme/wid get"), None);
    }

    #[test]
    fn listing_becomes_tree_entries() {
        let listing = json!([
            { "name": "CLAUDE.md", "type": "file" },
            { "name": ".claude", "type": "dir" },
        ]);
        assert_eq!(
            gh_entries(&listing),
            vec![
                json!({ "name": "CLAUDE.md", "type": "blob" }),
                json!({ "name": ".claude", "type": "tree" }),
            ]
        );
        assert!(gh_entries(&json!({ "message": "Not Found" })).is_empty());
    }

    #[test]
    fn commits_feed_the_shared_detectors() {
        let raw = json!([
            {
                "sha": "0123456789abcdef",
                "commit": {
                    "message": "feat: add parser\n\nCo-Authored-By: Claude <noreply@anthropic.com>",
                    "author": { "name": "Dev One", "email": "one@example.com", "date": "2026-01-02T03:04:05Z" }
                },
                "author": { "login": "dev-one" }
            },
            {
                "sha": "fedcba9876543210",
                "commit": {
                    "message": "fix: typo",
                    "author": { "name": "Dev Two", "email": "two@example.com", "date": "2026-01-03T03:04:05Z" }
                },
                "author": null
            }
        ]);
        let commits: Vec<Value> = each(&raw).map(gh_commit).collect();
        assert_eq!(count_ai_commits(&commits), 1);
        let (ai, all) = collect_author_sets(&commits);
        assert_eq!(ai, vec!["Dev One"]);
        assert_eq!(all, vec!["Dev One", "Dev Two"]);
        assert_eq!(commits[0]["short_id"], "01234567");
        assert_eq!(commits[0]["title"], "feat: add parser");
        assert_eq!(by_author(commits.clone(), Some("dev-one")).len(), 1);
        assert_eq!(by_author(commits.clone(), Some("TWO@example")).len(), 1);
        assert_eq!(by_author(commits, None).len(), 2);
    }

    #[test]
    fn pulls_map_reviews_to_reviewers() {
        let body = "Adds a parser.\n\n\u{1F916} Generated with Claude Code";
        let merged = json!({ "body": body, "merged_at": "2026-01-05T00:00:00Z", "state": "closed",
            "user": { "login": "dev-one" }, "updated_at": "2026-01-05T00:00:00Z" });
        let self_only = json!([{ "user": { "login": "dev-one" }, "state": "COMMENTED" }]);
        let reviewed = json!([
            { "user": { "login": "dev-two" }, "state": "APPROVED" },
            { "user": { "login": "dev-two" }, "state": "COMMENTED" },
            { "user": { "login": "dev-three" }, "state": "PENDING" },
        ]);
        let open = json!({ "body": "", "merged_at": null, "state": "open",
            "user": { "login": "dev-two" }, "updated_at": "2026-01-06T00:00:00Z" });
        let mrs = vec![
            gh_pull(&merged, &self_only),
            gh_pull(&merged, &reviewed),
            gh_pull(&open, &Value::Null),
        ];
        assert_eq!(mrs[1]["reviewers"], json!([{ "username": "dev-two" }]));
        assert_eq!(mrs[2]["state"], "opened");
        assert_eq!(unreviewed_ai_merges(&mrs), (2, 1));
    }

    #[test]
    fn links_follow_the_host() {
        let gh = "https://github.com/acme/widget";
        assert_eq!(
            sub_url(gh, "/-/blob/main/CLAUDE.md"),
            "https://github.com/acme/widget/blob/main/CLAUDE.md"
        );
        assert_eq!(
            sub_url(gh, "/-/merge_requests?scope=all&state=merged"),
            "https://github.com/acme/widget/pulls?q=is%3Apr+is%3Amerged"
        );
        let gl = "https://gitlab.example.com/acme/widget";
        assert_eq!(
            sub_url(gl, "/-/commit/abc"),
            "https://gitlab.example.com/acme/widget/-/commit/abc"
        );
    }
}
