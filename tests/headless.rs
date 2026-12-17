//! Headless mode end to end: the real command path (`gl_mcp::headless::run`) over
//! the full server, with GitLab pointed at a closed localhost port so nothing
//! leaves the machine. `HOME` is redirected before anything starts, so the
//! analytics log and teams file never touch the real one.

use gl_mcp::config::{Config, GitLabInstance};
use gl_mcp::headless::{EXIT_FINDINGS, EXIT_OK, EXIT_TOOL_ERROR, EXIT_USAGE, run};
use serde_json::Value;

fn isolate_home() {
    let dir = std::env::temp_dir().join(format!("gl-mcp-headless-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: set before any thread that reads the environment is started.
    unsafe {
        std::env::set_var("HOME", &dir);
        std::env::remove_var("SENTRY_DSN");
        std::env::remove_var("GITLAB_ANALYTICS_FILE");
    }
}

fn closed_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

fn config(read_only: bool, disabled: &[&str]) -> Config {
    Config {
        instances: vec![GitLabInstance {
            name: "default".into(),
            url: format!("http://127.0.0.1:{}", closed_port()),
            token: "test-token".into(),
        }],
        read_only,
        disabled_tools: disabled.iter().map(|s| s.to_string()).collect(),
        compact: false,
        toolset: "full".into(),
    }
}

/// (exit code, stdout, stderr)
async fn cli(args: &[&str], cfg: Config, stdin: &str) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(
        &args,
        cfg,
        &mut std::io::Cursor::new(stdin.to_string()),
        &mut out,
        &mut err,
    )
    .await;
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn headless_lists_calls_types_and_gates_like_a_client() {
    isolate_home();

    // tools: every registered tool, sorted, one per line.
    let (code, out, _) = cli(&["tools"], config(false, &[]), "").await;
    assert_eq!(code, EXIT_OK);
    let names: Vec<&str> = out
        .lines()
        .map(|l| l.split_whitespace().next().unwrap())
        .collect();
    assert!(
        names.len() >= 100,
        "full toolset listed (got {})",
        names.len()
    );
    assert!(names.windows(2).all(|w| w[0] <= w[1]), "sorted");
    assert!(names.contains(&"delete_project") && names.contains(&"list_rules"));

    // tools --json: full definitions with input schemas.
    let (code, out, _) = cli(&["tools", "--json"], config(false, &[]), "").await;
    assert_eq!(code, EXIT_OK);
    let defs: Vec<Value> = serde_json::from_str(&out).unwrap();
    assert!(defs.iter().all(|d| d["inputSchema"].is_object()));

    // A tool that needs no GitLab succeeds; --json has the stable shape.
    let (code, out, _) = cli(&["run", "list_rules", "--json"], config(false, &[]), "").await;
    assert_eq!(code, EXIT_OK);
    let rec: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(rec["tool"], "list_rules");
    assert_eq!(rec["ok"], true);
    assert!(rec["text"].as_str().unwrap().len() > 20);

    // GitLab unreachable: the tool runs and reports an error — exit 1, not 2.
    // The integer argument went over the wire as an integer (else: usage error).
    let (code, out, _) = cli(
        &[
            "run",
            "get_pipeline",
            "project_id=g/p",
            "--json",
            "pipeline_id=12",
        ],
        config(false, &[]),
        "",
    )
    .await;
    assert_eq!(code, EXIT_TOOL_ERROR, "{out}");
    let rec: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(rec["ok"], false);
    assert_eq!(rec["args"]["pipeline_id"], 12);

    // --args from stdin, pairs override it.
    let (code, out, _) = cli(
        &[
            "run",
            "get_pipeline",
            "--args",
            "-",
            "pipeline_id=7",
            "--json",
        ],
        config(false, &[]),
        r#"{"project_id": "g/p", "pipeline_id": 1}"#,
    )
    .await;
    assert_eq!(code, EXIT_TOOL_ERROR);
    assert_eq!(
        serde_json::from_str::<Value>(out.trim()).unwrap()["args"]["pipeline_id"],
        7
    );

    // Usage errors: exit 2 with a message on stderr, nothing on stdout.
    for (args, needle) in [
        (vec!["run", "no_such_tool"], "unknown tool"),
        (vec!["run", "get_pipeline", "projct_id=g/p"], "it takes:"),
        (
            vec!["run", "get_pipeline", "project_id=g/p"],
            "needs pipeline_id",
        ),
        (
            vec!["run", "get_pipeline", "project_id=g/p", "pipeline_id=x"],
            "whole number",
        ),
        (vec!["run"], "usage:"),
        (vec!["tools", "--verbose"], "usage:"),
    ] {
        let (code, out, err) = cli(&args, config(false, &[]), "").await;
        assert_eq!(code, EXIT_USAGE, "{args:?}: {err}");
        assert!(out.is_empty(), "{args:?} printed to stdout: {out}");
        assert!(err.contains(needle), "{args:?}: {err}");
    }

    // Gating is the server's: under read-only a write tool does not exist, and a
    // disabled tool is gone too.
    let (code, _, err) = cli(
        &["run", "delete_project", "project_id=g/p"],
        config(true, &[]),
        "",
    )
    .await;
    assert_eq!(code, EXIT_USAGE);
    assert!(err.contains("GITLAB_READ_ONLY"));
    let (_, out, _) = cli(&["tools"], config(true, &["list_rules"]), "").await;
    assert!(!out.contains("delete_project") && !out.lines().any(|l| l.starts_with("list_rules ")));
}

/// A fake GitLab + OSV on localhost: group `acme` holds one repository whose
/// Cargo.lock pins one crate with a HIGH advisory and one clean crate.
fn fake_gitlab_and_osv() -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    fn respond(method: &str, path: &str, body: &str) -> (u16, String) {
        let p = path.split('?').next().unwrap_or("");
        // Paginated like GitLab: everything on page 1, later pages empty.
        let page_over = path
            .split(['?', '&'])
            .find_map(|kv| kv.strip_prefix("page="))
            .is_some_and(|v| v != "1");
        if page_over {
            return (200, "[]".into());
        }
        if p.ends_with("/groups/acme/projects") {
            return (
                200,
                serde_json::json!([{"id": 1, "path_with_namespace": "acme/app",
                    "last_activity_at": "2026-12-01T00:00:00Z"}])
                .to_string(),
            );
        }
        if let Some(rest) = p.strip_prefix("/api/v4/projects/acme%2Fapp") {
            if rest.ends_with("/repository/tree") {
                return (
                    200,
                    serde_json::json!([{"type": "blob", "path": "Cargo.lock"}]).to_string(),
                );
            }
            if rest.ends_with("/variables") {
                return (200, "[]".into());
            }
            if rest.contains("/repository/files/Cargo.lock/raw") {
                let pkg = |n: &str| {
                    format!(
                        "[[package]]\nname = \"{n}\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
                    )
                };
                return (
                    200,
                    format!("version = 3\n\n{}\n{}", pkg("badcrate"), pkg("okcrate")),
                );
            }
        }
        if method == "POST" && p == "/v1/querybatch" {
            let q: Value = serde_json::from_str(body).unwrap_or_default();
            let results: Vec<Value> = q["queries"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| match x["package"]["name"].as_str() {
                    Some("badcrate") => serde_json::json!({"vulns": [{"id": "TEST-1"}]}),
                    _ => serde_json::json!({}),
                })
                .collect();
            return (200, serde_json::json!({ "results": results }).to_string());
        }
        if p == "/v1/vulns/TEST-1" {
            return (
                200,
                serde_json::json!({"id": "TEST-1", "summary": "test advisory", "aliases": [],
                    "database_specific": {"severity": "HIGH"},
                    "affected": [{"package": {"name": "badcrate", "ecosystem": "crates.io"},
                        "ranges": [{"type": "SEMVER", "events": [{"introduced": "0"}, {"fixed": "2.0.0"}]}]}]})
                .to_string(),
            );
        }
        (404, r#"{"message":"404 Not Found"}"#.into())
    }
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

#[tokio::test(flavor = "multi_thread")]
async fn fail_on_exits_3_at_or_above_the_threshold() {
    isolate_home();
    let url = fake_gitlab_and_osv();
    // SAFETY: tests run single-threaded (`--test-threads=1`, as CI does).
    unsafe {
        std::env::set_var("OSV_API_URL", &url);
        std::env::set_var("ENDOFLIFE_API_URL", &url);
    }
    let cfg = || {
        let mut c = config(true, &[]);
        c.instances[0].url = url.clone();
        c
    };
    let audit = |sev: &'static str, json: bool| {
        let mut a = vec![
            "run",
            "audit_dependencies",
            "group_path=acme",
            "--fail-on",
            sev,
        ];
        if json {
            a.push("--json");
        }
        a
    };

    // HIGH finding, threshold high: exit 3, report still on stdout, count in --json.
    let (code, out, err) = cli(&audit("high", true), cfg(), "").await;
    assert_eq!(code, EXIT_FINDINGS, "{out}{err}");
    let rec: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(rec["ok"], true);
    assert_eq!(rec["fail_on"], "high");
    assert_eq!(rec["at_or_above"], 1);
    assert!(rec["text"].as_str().unwrap().contains("badcrate@1.0.0"));
    assert!(err.contains("1 vulnerable package(s) at or above high"));

    // Below the threshold (critical): exit 0, report printed, count 0.
    let (code, out, _) = cli(&audit("critical", false), cfg(), "").await;
    assert_eq!(code, EXIT_OK, "{out}");
    assert!(out.contains("badcrate@1.0.0"));
    let (code, out, _) = cli(&audit("critical", true), cfg(), "").await;
    assert_eq!(code, EXIT_OK);
    assert_eq!(
        serde_json::from_str::<Value>(out.trim()).unwrap()["at_or_above"],
        0
    );

    // Usage errors: unknown severity, another tool, the summary line.
    for (args, needle) in [
        (audit("severe", false), "not one of critical"),
        (
            vec!["run", "list_rules", "--fail-on", "high"],
            "applies to audit_dependencies only",
        ),
        (
            vec![
                "run",
                "audit_dependencies",
                "group_path=acme",
                "summary_only=true",
                "--fail-on",
                "low",
            ],
            "drop summary_only",
        ),
    ] {
        let (code, out, err) = cli(&args, cfg(), "").await;
        assert_eq!(code, EXIT_USAGE, "{args:?}: {err}");
        assert!(out.is_empty() && err.contains(needle), "{args:?}: {err}");
    }
    unsafe {
        std::env::remove_var("OSV_API_URL");
        std::env::remove_var("ENDOFLIFE_API_URL");
    }
}
