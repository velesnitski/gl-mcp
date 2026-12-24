//! Every tool allowed on GitHub, driven through the real server against a fake GitHub
//! (ADR 096). The fake answers unknown paths with 500, which the server reports as
//! incomplete data, so a request without a translation fails here.

use super::*;
use crate::client::GitLabClient;
use crate::config::GitLabInstance;
use crate::test_server::fake_server;
use rmcp::ServiceExt as _;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};

const REPO: &str = "https://github.com/acme/widget";

fn days_ago(n: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::days(n))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn commit(sha: &str) -> Value {
    json!({
        "sha": sha,
        "commit": {
            "message": "feat: add parser",
            "author": { "name": "Dev One", "email": "one@example.com", "date": days_ago(3) },
            "committer": { "date": days_ago(3) },
        },
        "author": { "login": "dev-one" },
        "stats": { "additions": 1, "deletions": 0 },
        "files": [{ "filename": "src/lib.rs", "status": "modified", "changes": 1,
                    "patch": "@@ -1 +1,2 @@\n fn a() {}\n+fn b() {}" }],
    })
}

/// #1 merged after a review, #2 closed unmerged, #3 open.
fn pull(n: u64) -> Value {
    json!({
        "number": n,
        "title": format!("feat: change {n}"),
        "body": "Text",
        "state": if n == 3 { "open" } else { "closed" },
        "merged_at": if n == 1 { json!(days_ago(1)) } else { Value::Null },
        "created_at": days_ago(4),
        "updated_at": days_ago(1),
        "user": { "login": "dev-one" },
        "assignees": [],
        "requested_reviewers": [],
        "labels": [{ "name": "bug" }],
        "head": { "ref": format!("feat/change-{n}") },
        "base": { "ref": "main", "repo": { "id": 7, "full_name": "acme/widget" } },
        "html_url": format!("{REPO}/pull/{n}"),
    })
}

fn issue(n: u64) -> Value {
    json!({ "number": n, "title": "It breaks", "state": "open", "body": "Steps",
            "user": { "login": "dev-two" }, "assignees": [], "labels": [],
            "html_url": format!("{REPO}/issues/{n}") })
}

fn respond(method: &str, url: &str, _body: &str) -> (u16, String) {
    assert_eq!(method, "GET", "GitHub is only read");
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let path = path
        .strip_prefix("/repos/acme/widget")
        .or_else(|| path.strip_prefix("/repositories/7"))
        .unwrap_or(path);
    let v = match path {
        "" => json!({ "id": 7, "full_name": "acme/widget", "default_branch": "main",
            "visibility": "public", "html_url": REPO, "pushed_at": days_ago(1),
            "open_issues_count": 5 }),
        "/git/trees/HEAD" => json!({ "tree": [
            { "path": "src", "type": "tree" },
            { "path": "src/lib.rs", "type": "blob" },
        ] }),
        "/contents/" => json!([
            { "name": "CLAUDE.md", "path": "CLAUDE.md", "type": "file" },
            { "name": "src", "path": "src", "type": "dir" },
        ]),
        "/contents/src/lib.rs" | "/contents/CLAUDE.md" => {
            json!({ "size": 10, "encoding": "base64", "content": "Zm4gYSgpIHt9\n" })
        }
        "/commits" if query.contains("&page=2") => json!([]),
        "/commits" => json!([commit("aaaaaaaaaaaa")]),
        "/commits/aaaaaaaaaaaa" => commit("aaaaaaaaaaaa"),
        "/branches" | "/tags" => {
            json!([{ "name": "main", "commit": { "sha": "aaaaaaaaaaaa" } }])
        }
        "/compare/main...dev" => json!({
            "total_commits": 1, "commits": [commit("aaaaaaaaaaaa")],
            "files": commit("a")["files"], "merge_base_commit": commit("bbbbbbbbbbbb") }),
        "/languages" => json!({ "Rust": 75, "HTML": 25 }),
        "/contributors" => json!([{ "login": "dev-one", "contributions": 9 }]),
        "/labels" => json!([{ "name": "bug", "color": "d73a4a" }]),
        "/milestones" => {
            json!([{ "title": "v1", "state": "open", "due_on": "2026-05-01T00:00:00Z" }])
        }
        "/search/issues" => {
            assert!(query.contains("repo%3Aacme%2Fwidget"), "{query}");
            json!({ "incomplete_results": false, "items": [issue(9)] })
        }
        "/issues/9" => issue(9),
        "/issues/9/comments" | "/issues/1/comments" => json!([
            { "id": 1, "body": "Looks odd", "user": { "login": "dev-two" }, "created_at": days_ago(3) }
        ]),
        "/pulls" => json!([pull(3), pull(2), pull(1)]),
        "/pulls/1" => pull(1),
        "/pulls/1/commits" => json!([commit("aaaaaaaaaaaa")]),
        "/pulls/1/files" => commit("a")["files"].clone(),
        "/pulls/1/comments" => json!([]),
        "/pulls/1/reviews" => json!([
            { "state": "APPROVED", "body": "", "user": { "login": "dev-two" }, "submitted_at": days_ago(2) }
        ]),
        p if p.starts_with("/contents/") || p.starts_with("/repos/acme/other/") => {
            return (404, r#"{"message":"Not Found"}"#.into());
        }
        _ => {
            return (
                500,
                json!({ "message": format!("unexpected {url}") }).to_string(),
            );
        }
    };
    (200, v.to_string())
}

type Client = rmcp::service::RunningService<rmcp::RoleClient, ()>;

async fn connect() -> Client {
    let config = Config {
        instances: vec![GitLabInstance {
            name: "default".into(),
            url: "http://127.0.0.1:9".into(), // Nothing may reach GitLab.
            token: "x".into(),
        }],
        read_only: false,
        disabled_tools: Vec::new(),
        compact: false,
        toolset: "full".into(),
    };
    let github = GitLabClient::github_at(&fake_server(respond), None).unwrap();
    let mut server = GlMcpServer::new(config);
    server.resolver = std::sync::Arc::new(Resolver::new(&server.config).with_github(github));
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    ().serve(client_io).await.unwrap()
}

/// (is error, all text)
async fn call(client: &Client, tool: &str, args: Value) -> (bool, String) {
    let mut request = CallToolRequestParams::new(tool.to_string());
    request.arguments = args.as_object().cloned();
    let result = client.call_tool(request).await.unwrap();
    let text: Vec<String> = result
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect();
    (result.is_error == Some(true), text.join("\n"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_allowed_tool_answers_from_github() {
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "analyze_file",
            json!({ "file_path": "src/lib.rs" }),
            "src/lib.rs",
        ),
        ("analyze_project", json!({}), "**Files analyzed:** 1 of 1"),
        (
            "audit_dependencies",
            json!({}),
            "**1 repo(s) scanned** of 1",
        ),
        (
            "compare_branches",
            json!({ "from": "main", "to": "dev" }),
            "**Commits:** 1 | **Files:** 1",
        ),
        (
            "get_code_hotspots",
            json!({}),
            "| 1 | `src/lib.rs` | 1 | @Dev One |",
        ),
        (
            "get_commit_diff",
            json!({ "sha": "aaaaaaaaaaaa" }),
            "+fn b() {}",
        ),
        ("get_contributors", json!({}), "| dev-one (–) | 9 | 100% |"),
        (
            "get_file_content",
            json!({ "file_path": "src/lib.rs" }),
            "fn a() {}",
        ),
        (
            "get_issue",
            json!({ "issue_iid": 9, "include_notes": true }),
            "**@dev-two:** Looks odd",
        ),
        ("get_languages", json!({}), "75.0%"),
        (
            "get_merge_base",
            json!({ "refs": "main,dev" }),
            "`bbbbbbbb`",
        ),
        (
            "get_merge_request",
            json!({ "mr_iid": 1 }),
            "**Branch:** feat/change-1 → main",
        ),
        (
            "get_milestones",
            json!({}),
            "- **v1** [active] (due: 2026-05-01)",
        ),
        ("get_mr_categories", json!({}), "| feature | 3 | 100% |"),
        ("get_mr_changes", json!({ "mr_iid": 1 }), "+fn b() {}"),
        ("get_mr_discussions", json!({ "mr_iid": 1 }), "Looks odd"),
        (
            "get_mr_review_depth",
            json!({}),
            "| Avg comments/MR | 1.0 |",
        ),
        ("get_mr_size_trend", json!({}), "MR"),
        (
            "get_mr_timeline",
            json!({}),
            "| No review activity | 0 (0%) |",
        ),
        ("get_mr_turnaround", json!({}), "1 MRs"),
        (
            "get_project",
            json!({}),
            "**Open issues and pull requests:** 5",
        ),
        ("get_review_load", json!({}), "dev-two"),
        ("get_reviewer_velocity", json!({}), "dev-two"),
        ("get_tree", json!({ "recursive": true }), "src/lib.rs"),
        (
            "list_branches",
            json!({}),
            "- **main** [default] — feat: add parser (@Dev One",
        ),
        ("list_commits", json!({}), "`aaaaaaaa` feat: add parser"),
        ("list_labels", json!({}), "- **bug** (#d73a4a)"),
        (
            "list_merge_requests",
            json!({ "state": "merged" }),
            "reviewers: @dev-two",
        ),
        ("list_tags", json!({}), "**main** `aaaaaaaa`"),
        (
            "search_issues",
            json!({ "search": "breaks" }),
            "**acme/widget#9** [opened] It breaks",
        ),
        (
            "validate_commit",
            json!({ "sha": "aaaaaaaaaaaa" }),
            "aaaaaaaa",
        ),
        ("validate_mr", json!({ "mr_iid": 1 }), "1"),
        ("validate_mr_changes", json!({ "mr_iid": 1 }), "1"),
        ("validate_project_commits", json!({}), "1"),
    ];
    let mut covered: Vec<&str> = cases.iter().map(|c| c.0).collect();
    let client = connect().await;
    let mut wrong = Vec::new();
    for (tool, mut args, expect) in cases {
        args["project_id"] = json!(REPO);
        let (error, text) = call(&client, tool, args).await;
        if error || text.contains("incomplete:") || !text.contains(expect) {
            wrong.push(format!("{tool} should say `{expect}`:\n{text}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    // The adoption scan names its target differently and says what it could not see.
    for tool in ["get_ai_adoption", "generate_ai_adoption_report"] {
        let (error, text) = call(&client, tool, json!({ "group_path": REPO })).await;
        assert!(!error && text.contains("acme/widget"), "{tool}: {text}");
        assert!(text.contains("commits were read from the default branch only"));
        assert!(!text.contains("a request failed"), "{tool}: {text}");
        covered.push(tool);
    }
    covered.sort_unstable();
    assert_eq!(covered, github::TOOLS, "every allowed tool is tested here");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn other_tools_and_bad_targets_refuse_instead_of_answering_empty() {
    let client = connect().await;
    let (error, text) = call(&client, "list_pipelines", json!({ "project_id": REPO })).await;
    assert!(error && text.contains("does not support GitHub"), "{text}");
    let (error, _) = call(
        &client,
        "create_issue",
        json!({ "project_id": REPO, "title": "x" }),
    )
    .await;
    assert!(error, "writes are refused");
    // By name instead of by link.
    let args = json!({ "project_id": "acme/widget", "instance": "github" });
    let (error, text) = call(&client, "get_languages", args).await;
    assert!(!error && text.contains("Rust"), "{text}");
    // Failed requests must not read as "no findings".
    let args = json!({ "project_id": "https://github.com/acme/other" });
    let (_, text) = call(&client, "audit_dependencies", args).await;
    assert!(text.contains("GitHub data is incomplete"), "{text}");
    // An organisation is not a repository.
    let args = json!({ "group_path": "https://github.com/acme" });
    let (error, text) = call(&client, "audit_dependencies", args).await;
    assert!(error, "{text}");
}

#[test]
fn allowed_tools_exist_and_only_read() {
    let router = GlMcpServer::tool_router();
    for name in github::TOOLS {
        assert!(router.has_route(name), "{name}");
        assert!(!tools::WRITE_TOOLS.contains(name), "{name}");
    }
}
