//! Concurrent scanning must give exactly the result of a one-at-a-time scan.
//!
//! A fake GitLab + OSV answers every request on its own thread after a delay that
//! depends on the path, so responses complete out of order. The audit must still
//! list repositories in target order and produce identical findings run to run.

use super::*;
use std::io::{BufRead, BufReader, Read, Write};

const REPOS: usize = 7;

fn respond(method: &str, path: &str, body: &str) -> (u16, String) {
    let p = path.split('?').next().unwrap_or("");
    // Paginated like GitLab: everything on page 1, later pages empty.
    let page = path
        .split(['?', '&'])
        .find_map(|kv| kv.strip_prefix("page="))
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1);
    // Group variables: a full first page of masked ones, the unmasked one on page 2.
    if p.ends_with("/groups/acme/variables") {
        let var = |key: String, masked: bool| json!({"key": key, "value": "dn5".repeat(10), "masked": masked});
        let vars: Vec<Value> = match page {
            1 => (0..100).map(|i| var(format!("TOKEN_{i}"), true)).collect(),
            2 => vec![var("DEPLOY_TOKEN".into(), false)],
            _ => Vec::new(),
        };
        return (200, Value::Array(vars).to_string());
    }
    if p.ends_with("/groups/locked/variables") {
        return (403, r#"{"message":"403 Forbidden"}"#.into());
    }
    if page > 1 {
        return (200, "[]".into());
    }
    if p.ends_with("/groups/acme/projects") {
        let list: Vec<Value> = (0..REPOS)
            .map(|i| {
                json!({"id": i + 1, "path_with_namespace": format!("acme/r{i}"),
                       "last_activity_at": format!("2026-01-{:02}T00:00:00Z", 28 - i)})
            })
            .collect();
        return (200, Value::Array(list).to_string());
    }
    if let Some(rest) = p.strip_prefix("/api/v4/projects/acme%2Fr") {
        let n: usize = rest.split('/').next().unwrap_or("0").parse().unwrap_or(0);
        if rest.ends_with("/repository/tree") {
            return (
                200,
                json!([{"type": "blob", "path": "Cargo.lock"}]).to_string(),
            );
        }
        if rest.ends_with("/variables") {
            return (200, "[]".into());
        }
        if rest.contains("/repository/files/Cargo.lock/raw") {
            let lock = format!(
                "version = 3\n\n[[package]]\nname = \"pkg{n}\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[package]]\nname = \"shared\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
            );
            return (200, lock);
        }
    }
    if method == "POST" && p == "/v1/querybatch" {
        let q: Value = serde_json::from_str(body).unwrap_or(json!({}));
        let results: Vec<Value> = q["queries"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| {
                let name = x["package"]["name"].as_str().unwrap_or("");
                if name.starts_with("pkg") {
                    json!({"vulns": [{"id": format!("TEST-{name}")}]})
                } else {
                    json!({})
                }
            })
            .collect();
        return (200, json!({ "results": results }).to_string());
    }
    if let Some(id) = p.strip_prefix("/v1/vulns/") {
        let name = id.trim_start_matches("TEST-");
        return (
            200,
            json!({"id": id, "summary": "test advisory", "aliases": [],
                   "database_specific": {"severity": "HIGH"},
                   "affected": [{"package": {"name": name, "ecosystem": "crates.io"},
                                 "ranges": [{"type": "SEMVER", "events": [{"introduced": "0"}, {"fixed": "2.0.0"}]}]}]})
            .to_string(),
        );
    }
    (404, r#"{"message":"404 Not Found"}"#.into())
}

/// Thread per connection, path-dependent delay: completions arrive out of order.
fn fake_server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(&stream);
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    return;
                }
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) <= 2 {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; len];
                let _ = reader.read_exact(&mut body);
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                // Earlier repositories answer slowest, so completion order is the
                // reverse of target order unless the audit puts results back in order.
                let delay = path
                    .split("acme%2Fr")
                    .nth(1)
                    .and_then(|r| r.split('/').next())
                    .and_then(|n| n.parse::<u64>().ok())
                    .map_or(5, |n| (REPOS as u64 - n) * 40);
                std::thread::sleep(std::time::Duration::from_millis(delay));
                let (status, out) = respond(&method, &path, &String::from_utf8_lossy(&body));
                let _ = write!(
                    &stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                );
            });
        }
    });
    url
}

#[tokio::test]
async fn concurrent_scan_matches_target_order_and_is_deterministic() {
    let url = fake_server();
    // SAFETY: tests run single-threaded (`--test-threads=1`, as CI does).
    unsafe {
        std::env::set_var("OSV_API_URL", &url);
        std::env::set_var("ENDOFLIFE_API_URL", &url);
    }
    let inst = crate::config::GitLabInstance {
        name: "t".into(),
        url,
        token: "t".into(),
    };
    let client = GitLabClient::new(&inst).unwrap();

    let first = collect_audit(&client, "", "acme", 100).await.unwrap();
    let second = collect_audit(&client, "", "acme", 100).await.unwrap();
    unsafe {
        std::env::remove_var("OSV_API_URL");
        std::env::remove_var("ENDOFLIFE_API_URL");
    }

    let order: Vec<&str> = first.scans.iter().map(|s| s.path.as_str()).collect();
    let expected: Vec<String> = (0..REPOS).map(|i| format!("acme/r{i}")).collect();
    assert_eq!(
        order, expected,
        "scans keep target order (newest activity first)"
    );
    let got: Vec<(usize, Vec<(String, usize)>)> = first
        .scans
        .iter()
        .map(|s| (s.deps.len(), s.lockfiles.clone()))
        .collect();
    assert!(
        first.scans.iter().all(|s| s.deps.len() == 2),
        "every lockfile read: {got:?} warnings: {}",
        first.warnings
    );
    assert_eq!(
        first.findings.len(),
        REPOS,
        "one vulnerable package per repo; the shared one is clean"
    );
    let inherited: Vec<(&str, usize)> = first
        .group_scans
        .iter()
        .map(|s| (s.path.as_str(), s.variables.as_ref().map_or(0, Vec::len)))
        .collect();
    assert_eq!(
        inherited,
        vec![("acme/*", 1)],
        "the group's variables are read past page 1"
    );
    assert_eq!(
        format!("{:?}", first.findings),
        format!("{:?}", second.findings),
        "identical run to run"
    );
}

#[tokio::test]
async fn unreadable_group_variables_are_not_checked_and_personal_namespaces_are_skipped() {
    let inst = crate::config::GitLabInstance {
        name: "t".into(),
        url: fake_server(),
        token: "t".into(),
    };
    let client = GitLabClient::new(&inst).unwrap();
    let got = crate::tools::security::group_variables(&client, ["locked/x", "person/y"]).await;
    let got: Vec<(&str, bool)> = got.iter().map(|(p, v)| (p.as_str(), v.is_some())).collect();
    assert_eq!(
        got,
        vec![("locked/*", false)],
        "403 is unread, 404 is no group"
    );
}
