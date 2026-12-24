//! GitHub objects → the GitLab fields tools read. Pure.

use super::{items, note};
use serde_json::{Value, json};

fn user(u: &Value) -> Value {
    match u["login"].as_str() {
        Some(login) => json!({ "username": login, "name": login }),
        None => Value::Null,
    }
}

fn users(list: &Value) -> Vec<Value> {
    items(list).map(user).collect()
}

pub(super) fn project(r: &Value) -> Value {
    json!({
        "id": r["id"],
        "path_with_namespace": r["full_name"],
        "description": r["description"],
        "default_branch": r["default_branch"],
        "visibility": r["visibility"],
        "web_url": r["html_url"],
        "star_count": r["stargazers_count"],
        "forks_count": r["forks_count"],
        // GitHub counts pull requests as issues here.
        "open_issues_and_mrs_count": r["open_issues_count"],
        "created_at": r["created_at"],
        "last_activity_at": r["pushed_at"],
        "archived": r["archived"],
        "topics": r["topics"],
    })
}

/// Bytes per language → percentages.
pub(super) fn languages(bytes: &Value) -> Value {
    let map = bytes.as_object().cloned().unwrap_or_default();
    let total: f64 = map.values().filter_map(Value::as_f64).sum();
    map.into_iter()
        .filter_map(|(k, v)| Some((k, json!(v.as_f64()? / total * 100.0))))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

pub(super) fn label(l: &Value) -> Value {
    json!({
        "name": l["name"],
        "color": format!("#{}", l["color"].as_str().unwrap_or("?")),
        "description": l["description"],
    })
}

pub(super) fn milestone(m: &Value) -> Value {
    json!({
        "title": m["title"],
        "state": if m["state"] == "open" { "active" } else { "closed" },
        "due_date": m["due_on"].as_str().and_then(|d| d.get(..10)),
        "description": m["description"],
    })
}

pub(super) fn contributor(c: &Value) -> Value {
    json!({
        "name": c["login"].as_str().or(c["name"].as_str()),
        // Known only for commits not linked to an account.
        "email": c["email"].as_str().unwrap_or("–"),
        "commits": c["contributions"],
    })
}

/// A directory listing or git tree entry.
pub(super) fn entry(e: &Value) -> Value {
    let path = e["path"].as_str().unwrap_or("");
    json!({
        "name": path.rsplit('/').next(),
        "path": path,
        "type": match e["type"].as_str() {
            Some("dir" | "tree") => "tree",
            Some("submodule" | "commit") => "commit",
            _ => "blob",
        },
    })
}

pub(super) fn commit(c: &Value) -> Value {
    let message = c["commit"]["message"].as_str().unwrap_or("");
    let sha = c["sha"].as_str().unwrap_or("");
    let author = &c["commit"]["author"];
    let committed = c["commit"]["committer"]["date"]
        .as_str()
        .or(author["date"].as_str());
    json!({
        "id": sha,
        "short_id": sha.get(..8).unwrap_or(sha),
        "title": message.lines().next().unwrap_or(""),
        "message": message,
        "author_name": author["name"],
        "author_email": author["email"],
        "author_username": c["author"]["login"],
        "created_at": committed,
        "committed_date": committed,
        "authored_date": author["date"],
        "web_url": c["html_url"],
        "stats": c["stats"],
        "parent_ids": items(&c["parents"]).map(|p| p["sha"].clone()).collect::<Vec<_>>(),
    })
}

/// Changed files. GitHub leaves the text out for binary and very large files; only the
/// latter have changed lines, and those would otherwise count as unchanged.
pub(super) fn diffs(files: &Value) -> Value {
    let hidden = items(files)
        .filter(|f| f["patch"].is_null() && f["changes"].as_u64().unwrap_or(0) > 0)
        .count();
    if hidden > 0 {
        note(
            "some files are too large for GitHub to show their diff, so their lines are not counted",
        );
    }
    items(files)
        .map(|f| {
            json!({
                "new_path": f["filename"],
                "old_path": f["previous_filename"].as_str().or(f["filename"].as_str()),
                "diff": f["patch"].as_str().unwrap_or(""),
                "new_file": f["status"] == "added",
                "deleted_file": f["status"] == "removed",
                "renamed_file": f["status"] == "renamed",
            })
        })
        .collect()
}

pub(super) fn issue(i: &Value, repo: &str) -> Value {
    let assignees = users(&i["assignees"]);
    json!({
        "iid": i["number"],
        "title": i["title"],
        "description": i["body"],
        "state": if i["state"] == "open" { "opened" } else { "closed" },
        "author": user(&i["user"]),
        "assignee": assignees.first(),
        "assignees": assignees,
        "labels": items(&i["labels"]).map(|l| l["name"].clone()).collect::<Vec<_>>(),
        "milestone": i["milestone"],
        "created_at": i["created_at"],
        "updated_at": i["updated_at"],
        "closed_at": i["closed_at"],
        "web_url": i["html_url"],
        "references": { "full": format!("{repo}#{}", i["number"]) },
    })
}

/// A pull request. `changes_count`, `user_notes_count` and `merged_by` exist only when
/// it was fetched on its own, not in a list.
pub(crate) fn pull(p: &Value) -> Value {
    let repo = p["base"]["repo"]["full_name"].as_str().unwrap_or("");
    let mut mr = issue(p, repo);
    let comments = p["comments"].as_u64().zip(p["review_comments"].as_u64());
    let more = json!({
        "state": match (p["merged_at"].is_null(), p["state"].as_str()) {
            (false, _) => "merged",
            (true, Some("open")) => "opened",
            _ => "closed",
        },
        "draft": p["draft"],
        "source_branch": p["head"]["ref"],
        "target_branch": p["base"]["ref"],
        "project_id": p["base"]["repo"]["id"],
        "source_project_id": p["base"]["repo"]["id"],
        "reviewers": users(&p["requested_reviewers"]),
        "merged_at": p["merged_at"],
        "merged_by": user(&p["merged_by"]),
        "merge_commit_sha": p["merge_commit_sha"],
        "detailed_merge_status": p["mergeable_state"],
        "changes_count": p["changed_files"].as_u64().map(|n| n.to_string()),
        "user_notes_count": comments.map(|(a, b)| a + b),
        "pipeline": { "status": p["changed_files"].as_u64().map(|_| "not read on GitHub") },
    });
    if let (Some(mr), Value::Object(more)) = (mr.as_object_mut(), more) {
        mr.extend(more);
    }
    mr
}

pub(super) fn comment(c: &Value) -> Value {
    json!({
        "id": c["id"],
        "reply_to": c["in_reply_to_id"],
        "body": c["body"],
        "author": user(&c["user"]),
        "created_at": c["created_at"],
        "system": false,
        "resolvable": false,
    })
}

/// A submitted review as a note. Without text, an approval is a system note, as in
/// GitLab; a plain review without text only wraps line comments and is dropped.
pub(super) fn review(r: &Value) -> Option<Value> {
    let body = r["body"].as_str().unwrap_or("");
    let system = body.is_empty();
    let text = match (r["state"].as_str()?, system) {
        ("PENDING", _) | ("COMMENTED" | "DISMISSED", true) => return None,
        ("APPROVED", true) => "approved this merge request",
        (_, true) => "requested changes",
        _ => body,
    };
    Some(json!({
        "body": text,
        "author": user(&r["user"]),
        "created_at": r["submitted_at"],
        "system": system,
        "resolvable": false,
    }))
}

/// Notes grouped into threads: a line comment with its replies, anything else alone.
pub(super) fn discussions(notes: &[Value]) -> Value {
    let mut threads: Vec<(Option<u64>, Vec<Value>)> = Vec::new();
    for n in notes {
        let parent = n["reply_to"].as_u64();
        match threads
            .iter_mut()
            .find(|(id, _)| parent.is_some() && *id == parent)
        {
            Some((_, thread)) => thread.push(n.clone()),
            None => threads.push((n["id"].as_u64(), vec![n.clone()])),
        }
    }
    threads
        .into_iter()
        .map(|(_, notes)| json!({ "notes": notes }))
        .collect()
}

/// People other than the author who submitted a review.
pub(crate) fn reviewers(reviews: &Value, author: Option<&str>) -> Value {
    let mut names: Vec<&str> = items(reviews)
        .filter(|r| r["state"] != "PENDING")
        .filter_map(|r| r["user"]["login"].as_str())
        .filter(|login| Some(*login) != author)
        .collect();
    names.sort_unstable();
    names.dedup();
    names.iter().map(|n| json!({ "username": n })).collect()
}
