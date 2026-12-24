use super::*;

#[test]
fn parses_repo_links() {
    let want = Some("acme/widget".to_string());
    for link in [
        "https://github.com/acme/widget",
        "github.com/acme/widget.git",
        "git@github.com:acme/widget.git",
        "https://www.github.com/acme/widget/tree/main/src",
        "https://github.com/acme/widget?tab=readme",
    ] {
        assert_eq!(github_repo(link), want, "{link}");
    }
    for other in [
        "https://github.com/acme",
        "acme/widget",
        "https://gitlab.example.com/acme/widget",
        "https://github.com.example.com/acme/widget",
        "https://github.com/acme/wid get",
        "https://github.com/acme/..",
    ] {
        assert_eq!(github_repo(other), None, "{other}");
    }
}

#[test]
fn a_target_is_a_link_or_the_instance_name() {
    let is = |v: Value| is_target(v.as_object().unwrap());
    assert!(is(
        json!({ "project_id": "https://github.com/acme/widget" })
    ));
    assert!(is(json!({ "group_path": "https://github.com/acme" })));
    assert!(is(
        json!({ "project_id": "acme/widget", "instance": "github" })
    ));
    assert!(!is(json!({ "project_id": "acme/widget" })));
    // A link inside free text is not a target.
    assert!(!is(
        json!({ "project_id": "acme/widget", "search": "https://github.com/a/b" })
    ));
}

#[test]
fn commits_get_full_timestamps() {
    assert_eq!(timestamp("2026-01-02").unwrap(), "2026-01-02T00:00:00Z");
    assert_eq!(
        timestamp("2026-01-02T03:00:00+02:00").unwrap(),
        "2026-01-02T01:00:00Z"
    );
    assert!(timestamp("last week").is_err());
}

#[test]
fn entries_from_listings_and_trees_look_the_same() {
    let dir = json!({ "name": "src", "path": "a/src", "type": "dir" });
    let tree = json!({ "path": "a/src", "type": "tree" });
    assert_eq!(entry(&dir), entry(&tree));
    assert_eq!(entry(&dir)["name"], "src");
    assert_eq!(
        entry(&json!({ "path": "x", "type": "file" }))["type"],
        "blob"
    );
    assert_eq!(
        entry(&json!({ "path": "x", "type": "submodule" }))["type"],
        "commit"
    );
}

#[test]
fn closed_and_merged_are_told_apart() {
    let state =
        |merged: Value, s: &str| pull(&json!({ "merged_at": merged, "state": s }))["state"].clone();
    assert_eq!(state(json!("2026-01-05T00:00:00Z"), "closed"), "merged");
    assert_eq!(state(Value::Null, "closed"), "closed");
    assert_eq!(state(Value::Null, "open"), "opened");
}

#[test]
fn reviewers_are_other_people_who_submitted() {
    let r = json!([
        { "user": { "login": "dev-one" }, "state": "COMMENTED" },
        { "user": { "login": "dev-two" }, "state": "APPROVED" },
        { "user": { "login": "dev-two" }, "state": "COMMENTED" },
        { "user": { "login": "dev-three" }, "state": "PENDING" },
    ]);
    assert_eq!(
        reviewers(&r, Some("dev-one")),
        json!([{ "username": "dev-two" }])
    );
}

#[test]
fn reviews_without_text_are_system_notes_or_nothing() {
    let r = |state: &str, body: &str| review(&json!({ "state": state, "body": body }));
    assert_eq!(r("APPROVED", "").unwrap()["system"], true);
    assert_eq!(r("APPROVED", "Nice").unwrap()["system"], false);
    assert!(r("COMMENTED", "").is_none(), "only wraps line comments");
    assert!(r("PENDING", "draft text").is_none());
}

#[test]
fn replies_join_their_thread() {
    let c = |id: u64, to: Option<u64>| comment(&json!({ "id": id, "in_reply_to_id": to }));
    let threads = discussions(&[c(1, None), c(2, None), c(3, Some(1))]);
    let sizes: Vec<usize> = items(&threads)
        .map(|t| items(&t["notes"]).count())
        .collect();
    assert_eq!(sizes, [2, 1]);
}

#[tokio::test]
async fn hidden_diffs_are_noted_but_binary_files_are_not() {
    let binary = json!([{ "filename": "a.png", "status": "added", "changes": 0 }]);
    let large = json!([{ "filename": "a.txt", "status": "modified", "changes": 90000 }]);
    let ((), notes) = with_notes(async { drop(diffs(&binary)) }).await;
    assert!(notes.is_empty());
    let ((), notes) = with_notes(async { drop(diffs(&large)) }).await;
    assert_eq!(notes.len(), 1);
}

/// 250 pull requests, newest first; every tenth is merged.
fn many_pulls(_: &str, url: &str, _: &str) -> (u16, String) {
    if url.contains("/reviews") {
        return (200, "[]".into());
    }
    let page: u64 = url
        .split(['?', '&'])
        .find_map(|kv| kv.strip_prefix("page="))
        .and_then(|v| v.parse().ok())
        .unwrap();
    let day = chrono::DateTime::from_timestamp(1_767_225_600, 0).unwrap();
    let list: Vec<Value> = ((page - 1) * 100..(page * 100).min(250))
        .map(|i| {
            let at = (day - chrono::Duration::days(i as i64))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            json!({ "number": 250 - i, "state": "closed", "created_at": at, "updated_at": at,
                    "merged_at": (i % 10 == 0).then_some(&at), "user": { "login": "dev" } })
        })
        .collect();
    (200, Value::Array(list).to_string())
}

#[tokio::test]
async fn pull_filters_look_past_the_first_page() {
    let url = crate::test_server::fake_server(many_pulls);
    let gh = GitLabClient::github_at(&url, None).unwrap();
    let ask = |params: Vec<(&'static str, &'static str)>| {
        let gh = gh.clone();
        async move {
            let v = get(&gh, "/projects/acme%2Fwidget/merge_requests", &params).await;
            items(&v.unwrap())
                .map(|p| p["iid"].as_u64().unwrap())
                .collect::<Vec<_>>()
        }
    };
    let merged = ask(vec![("state", "merged"), ("per_page", "15")]).await;
    assert_eq!(merged.len(), 15, "one page holds only ten merged ones");
    assert_eq!(merged[..2], [250, 240]);
    let second = ask(vec![("state", "merged"), ("per_page", "15"), ("page", "2")]).await;
    assert_eq!(second.len(), 10);
    let recent = ask(vec![("created_after", "2025-12-30"), ("per_page", "100")]).await;
    assert_eq!(recent, [250, 249, 248]);
    assert!(ask(vec![("author_username", "nobody")]).await.is_empty());
}

#[tokio::test]
async fn a_github_client_never_writes() {
    let gh = GitLabClient::github_at("http://127.0.0.1:9", None).unwrap();
    assert!(matches!(
        gh.post::<Value>("/projects/a%2Fb/issues", &json!({})).await,
        Err(Error::UserInput(_))
    ));
    assert!(matches!(
        gh.delete("/projects/a%2Fb").await,
        Err(Error::UserInput(_))
    ));
}
