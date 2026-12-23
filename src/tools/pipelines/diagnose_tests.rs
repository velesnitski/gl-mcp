use super::diagnose::*;
use crate::client::GitLabClient;
use crate::tools::projects::RunnerFacts;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const STAGE_BLOCKED: &str = r#"TASK [[SETUP] Generate timestamp] ****
ok: [app.example.com]
TASK [[PRECHECK] Key exists] ****
fatal: [app.example.com -> stage.example.com]: UNREACHABLE! => {"msg": "Failed to connect to the host via ssh: ssh: connect to host 192.0.2.10 port 22: Operation timed out", "unreachable": true}
"#;
const ALL_OK: &str = "TASK [Copy] ****\nok: [app.example.com -> stage.example.com(192.0.2.10)]\nchanged: [app.example.com]\nchanged: [app.example.com -> localhost]\n";

#[test]
fn a_plain_ok_is_not_a_connection_and_the_blocked_server_is_the_delegate() {
    let f = read_contacts(STAGE_BLOCKED);
    assert_eq!(f.contacts.len(), 1, "{f:?}");
    assert_eq!(
        f.contacts["stage.example.com"],
        Contact::Blocked("Operation timed out".into())
    );
    assert_eq!(f.names["192.0.2.10"], "stage.example.com");
    assert_eq!(f.step.as_deref(), Some("[PRECHECK] Key exists"));

    let f = read_contacts(ALL_OK);
    let hosts: Vec<&str> = f.contacts.keys().map(String::as_str).collect();
    assert_eq!(hosts, ["app.example.com", "stage.example.com"]);
}

#[test]
fn plain_ssh_errors_are_read_and_a_refused_login_is_not_a_network_block() {
    let f = read_contacts("ssh: connect to host 192.0.2.10 port 22: No route to host\n");
    assert_eq!(
        f.contacts["192.0.2.10"],
        Contact::Blocked("No route to host".into())
    );
    let f = read_contacts("deploy@app.example.com: Permission denied (publickey).\n");
    assert_eq!(f.contacts["app.example.com"], Contact::Denied);
}

fn runner(id: u64, tags: &[&str]) -> Runner {
    Runner {
        id,
        name: format!("r{id}"),
        facts: RunnerFacts {
            online: true,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            run_untagged: Some(false),
        },
    }
}

#[test]
fn a_tag_is_proven_only_when_every_runner_reached_every_server() {
    let runners = [
        runner(1, &["docker", "a"]),
        runner(2, &["docker", "b"]),
        runner(3, &["b"]),
    ];
    let hosts: BTreeSet<String> = ["prod".to_string(), "stage".to_string()].into();
    let mut seen = Seen::new();
    seen.insert((1, "stage".into()), Contact::Reached);
    // Works on stage, untried on prod: no recommendation at all.
    assert_eq!(best_tag(&runners, &hosts, &seen, true), None);

    seen.insert((2, "stage".into()), Contact::Reached);
    seen.insert((2, "prod".into()), Contact::Reached);
    let b = ["b".to_string()];
    let Fit::Likely(gaps) = judge(&b, &runners, &hosts, &seen, true) else {
        panic!("r3 is untested")
    };
    assert_eq!(gaps.len(), 2);
    seen.insert((3, "stage".into()), Contact::Reached);
    seen.insert((3, "prod".into()), Contact::Reached);
    assert_eq!(
        best_tag(&runners, &hosts, &seen, true),
        Some(("b".into(), Fit::Proven))
    );
    assert!(
        matches!(judge(&b, &runners, &hosts, &seen, false), Fit::Likely(_)),
        "no successful run: later servers are unknown"
    );
    seen.insert((3, "prod".into()), Contact::Blocked("timed out".into()));
    assert_eq!(judge(&b, &runners, &hosts, &seen, true), Fit::No);
}

#[test]
fn the_ci_edit_touches_only_the_jobs_own_tags() {
    let yaml = "default:\n  tags:\n    - docker\n\n# deploys\nsync:\n  stage: deploy\n  script:\n    - ./go\n\nother:\n  script: x\n";
    let out = set_job_tag(yaml, "sync", "deploy").unwrap();
    assert_eq!(
        out,
        yaml.replace("sync:\n", "sync:\n  tags:\n    - deploy\n")
    );
    assert_eq!(
        set_job_tag(&out, "sync", "deploy").as_deref(),
        Some(&*out),
        "already set: no change"
    );

    for old in [
        "  tags: [docker, x]\n",
        "  tags:\n  - docker\n  - x\n",
        "  tags:\n    - docker\n",
    ] {
        let yaml = format!("sync:\n  stage: d\n{old}  # note\n  script: x\n");
        assert_eq!(
            set_job_tag(&yaml, "sync", "deploy").unwrap(),
            "sync:\n  stage: d\n  tags:\n    - deploy\n  # note\n  script: x\n",
            "{old}"
        );
    }
    assert_eq!(set_job_tag(yaml, "missing", "deploy"), None);
    assert_eq!(set_job_tag("sync: {script: x}\n", "sync", "deploy"), None);
}

fn job(id: u64, status: &str, runner: u64, tags: &[&str], branch: &str) -> Value {
    json!({"id": id, "name": "sync", "status": status, "ref": branch, "tag_list": tags,
           "failure_reason": "script_failure",
           "runner": {"id": runner, "description": format!("r{runner}")}})
}

/// Projects: `proven` (every runner tagged `deploy` worked), `partial` (one of two),
/// `newer` (the tag was changed since), `blocked` (nobody gets through).
fn respond(method: &str, path: &str, body: &str) -> (u16, String) {
    let ok = |v: Value| (200, v.to_string());
    let p = path.split('?').next().unwrap_or("");
    let rest = p.strip_prefix("/api/v4/projects/").unwrap_or("");
    let (project, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let failed = job(10, "failed", 1, &["docker"], "stage");
    if method == "POST" {
        let b: Value = serde_json::from_str(body).unwrap();
        return match rest {
            "repository/commits" => {
                let content = b["actions"][0]["content"].as_str().unwrap_or("");
                assert_eq!(content, "sync:\n  tags:\n    - deploy\n  script: x\n");
                assert_eq!(b["start_branch"], "stage");
                ok(json!({"id": "abcdef0123"}))
            }
            "merge_requests" => {
                assert_eq!(b["target_branch"], "stage");
                ok(json!({"iid": 7, "web_url": "https://gitlab.example.com/mr/7"}))
            }
            _ => (404, "{}".into()),
        };
    }
    match rest {
        "jobs/10" => ok(failed),
        "jobs/10/trace" => (200, STAGE_BLOCKED.into()),
        "jobs/8/trace" | "jobs/9/trace" => (200, ALL_OK.into()),
        "jobs" if path.contains("page=2") || path.contains("page=3") => ok(json!([])),
        "jobs" => {
            let mut list = vec![failed];
            if project != "blocked" {
                list.push(job(9, "success", 2, &["deploy"], "main"));
            }
            if project == "proven" {
                list.push(job(8, "success", 3, &["deploy"], "main"));
            }
            if project == "newer" {
                list.insert(0, job(12, "manual", 0, &["deploy"], "stage"));
            }
            ok(Value::Array(list))
        }
        "runners" => {
            let r = |id: u64, tags: &[&str]| {
                json!({"id": id, "description": format!("r{id}"), "online": true,
                       "tag_list": tags, "run_untagged": false})
            };
            ok(json!([
                r(1, &["docker"]),
                r(2, &["docker", "deploy"]),
                r(3, &["docker", "deploy"])
            ]))
        }
        "repository/files/.gitlab-ci.yml" => {
            use base64::Engine as _;
            let text = base64::engine::general_purpose::STANDARD.encode("sync:\n  script: x\n");
            ok(json!({"content": text, "encoding": "base64"}))
        }
        "ci/lint" => ok(json!({"valid": true, "errors": [], "warnings": []})),
        _ => (404, r#"{"message":"404 Not Found"}"#.into()),
    }
}

fn client() -> GitLabClient {
    GitLabClient::new(&crate::config::GitLabInstance {
        name: "t".into(),
        url: crate::test_server::fake_server(respond),
        token: "t".into(),
    })
    .unwrap()
}

#[tokio::test]
async fn a_proven_tag_becomes_a_merge_request() {
    let c = client();
    let out = diagnose_job(&c, "proven", 10).await.unwrap();
    assert!(out.contains("Proven fix: tag `deploy`"), "{out}");
    assert!(
        out.contains("`stage.example.com` (192.0.2.10) — Operation timed out"),
        "{out}"
    );
    let out = fix_job_runner(&c, "proven", 10, false).await.unwrap();
    assert!(out.contains("!7") && out.contains("Not merged"), "{out}");
}

#[tokio::test]
async fn an_untested_runner_needs_an_explicit_yes() {
    let c = client();
    let out = fix_job_runner(&c, "partial", 10, false).await.unwrap();
    assert!(out.starts_with("**Nothing changed:**"), "{out}");
    assert!(
        out.contains("`r3` has not tried `app.example.com`"),
        "{out}"
    );
    let out = fix_job_runner(&c, "partial", 10, true).await.unwrap();
    assert!(out.contains("!7"), "{out}");
}

#[tokio::test]
async fn an_already_changed_tag_or_no_working_runner_changes_nothing() {
    let c = client();
    let out = fix_job_runner(&c, "newer", 10, true).await.unwrap();
    assert!(out.starts_with("**Nothing changed:**"), "{out}");
    assert!(out.contains("job 12) uses `deploy`"), "{out}");
    let out = fix_job_runner(&c, "blocked", 10, true).await.unwrap();
    assert!(out.starts_with("**Nothing changed:**"), "{out}");
    assert!(
        out.contains("Allow SSH to `stage.example.com` (192.0.2.10) from: r1"),
        "{out}"
    );
}
