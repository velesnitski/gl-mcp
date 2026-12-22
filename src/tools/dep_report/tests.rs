use super::*;

fn item(repo: &str, pkg: &str, ver: &str, sev: &str, runtime: bool, first_seen: &str) -> Item {
    Item {
        repo: repo.into(),
        ecosystem: "npm".into(),
        package: pkg.into(),
        version: ver.into(),
        severity: sev.into(),
        advisories: vec![format!("CVE-2099-{pkg}")],
        runtime,
        build: false,
        fix: "→ 9.9.9".into(),
        first_seen: first_seen.into(),
    }
}

#[test]
fn build_tooling_is_labelled_and_old_snapshots_still_load() {
    let mut i = item(
        "acme/web",
        "loader-utils",
        "1.4.0",
        "CRITICAL",
        false,
        "2024-10-26",
    );
    i.build = true;
    assert!(package_cell(&i).contains("· build"));
    assert!(!is_urgent(&i), "build tooling is not runtime exposure");
    let mut old = serde_json::to_value(&i).unwrap();
    old.as_object_mut().unwrap().remove("build");
    let back: Item = serde_json::from_value(old).unwrap();
    assert!(
        !back.build,
        "a snapshot from before the field reads as not-build"
    );
}

fn snap(date: &str, items: Vec<Item>) -> Snapshot {
    Snapshot {
        schema: SNAPSHOT_SCHEMA,
        date: date.into(),
        scope: "group `acme`".into(),
        scanned: items.iter().map(|i| i.repo.clone()).collect(),
        items,
        subject: String::new(),
        urgent_new: None,
    }
}

fn scanned(repos: &[&str]) -> BTreeSet<String> {
    repos.iter().map(|r| r.to_string()).collect()
}

#[test]
fn first_run_is_a_baseline() {
    let d = diff(
        None,
        vec![item(
            "acme/api",
            "lodash",
            "4.17.15",
            "HIGH",
            true,
            "2024-10-26",
        )],
        "group `acme`",
        &scanned(&["acme/api"]),
    );
    assert!(d.baseline);
    assert!(d.new.is_empty(), "a baseline reports nothing as new");
    assert_eq!(d.open.len(), 1);
}

#[test]
fn another_scope_or_schema_is_a_baseline_too() {
    let mut prev = snap("2024-10-19", vec![]);
    prev.scope = "group `other`".into();
    assert!(diff(Some(&prev), vec![], "group `acme`", &scanned(&[])).baseline);
    let mut prev = snap("2024-10-19", vec![]);
    prev.schema = SNAPSHOT_SCHEMA + 1;
    assert!(diff(Some(&prev), vec![], "group `acme`", &scanned(&[])).baseline);
}

#[test]
fn retired_repos_need_gitlab_to_confirm() {
    let p = |path: &str, archived: bool| serde_json::json!({"path_with_namespace": path, "archived": archived});
    assert_eq!(
        retire_reason("acme/gone", None, false),
        Some(Retired::Deleted)
    );
    assert_eq!(
        retire_reason("acme/old", Some(&p("acme/old", true)), false),
        Some(Retired::Archived)
    );
    assert_eq!(
        retire_reason("acme/lib/x", Some(&p("acme/lib/x", false)), true),
        Some(Retired::Archived),
        "archived group"
    );
    assert_eq!(
        retire_reason("acme/a/svc", Some(&p("acme/b/svc", false)), false),
        Some(Retired::Moved)
    );
    assert_eq!(
        retire_reason("acme/svc", Some(&p("acme/svc", false)), false),
        None,
        "active: carried, not dropped"
    );
    assert_eq!(
        retire_reason("acme/svc", Some(&serde_json::json!({})), false),
        None,
        "unreadable answer keeps it"
    );
}

/// A one-thread fake GitLab: answers each request by path, 404 otherwise,
/// 500 for paths listed as failing. Offline; std only.
fn fake_gitlab(
    routes: Vec<(&'static str, serde_json::Value)>,
    failing: Vec<&'static str>,
) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            // Drain the headers; GET requests carry no body.
            let mut h = String::new();
            while reader.read_line(&mut h).is_ok_and(|n| n > 2) {
                h.clear();
            }
            let path = line
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .split('?')
                .next()
                .unwrap_or("")
                .to_string();
            let (status, body) = if failing.iter().any(|f| path.ends_with(f)) {
                (
                    "500 Internal Server Error",
                    r#"{"message":"boom"}"#.to_string(),
                )
            } else if let Some((_, v)) = routes.iter().find(|(r, _)| path.ends_with(r)) {
                ("200 OK", v.to_string())
            } else {
                (
                    "404 Not Found",
                    r#"{"message":"404 Not Found"}"#.to_string(),
                )
            };
            let _ = write!(
                &stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    url
}

#[tokio::test]
async fn drop_retired_asks_gitlab_and_keeps_anything_unconfirmed() {
    let proj = |path: &str, archived: bool| serde_json::json!({"path_with_namespace": path, "archived": archived});
    let url = fake_gitlab(
        vec![
            ("/projects/acme%2Fold", proj("acme/old", true)),
            ("/projects/acme%2Fa%2Fsvc", proj("acme/b/svc", false)),
            ("/projects/acme%2Flib%2Fx", proj("acme/lib/x", false)),
            ("/groups/acme%2Flib", serde_json::json!({"archived": true})),
            ("/projects/acme%2Flive", proj("acme/live", false)),
            ("/groups/acme", serde_json::json!({"archived": false})),
        ],
        vec!["/projects/acme%2Fflaky"],
    );
    let inst = crate::config::GitLabInstance {
        name: "t".into(),
        url,
        token: "t".into(),
    };
    let client = crate::client::GitLabClient::new(&inst).unwrap();
    let repos = [
        "acme/old",
        "acme/a/svc",
        "acme/lib/x",
        "acme/gone",
        "acme/live",
        "acme/flaky",
        "acme/scanned",
        "GitLab runners (2)",
    ];
    let mut dep = snap(
        "2026-01-05",
        repos
            .iter()
            .map(|r| item(r, "pkg", "1.0.0", "HIGH", true, "2026-01-05"))
            .collect(),
    );
    let mut ci = snap(
        "2026-01-05",
        vec![item(
            "acme/old",
            "other",
            "1.0.0",
            "HIGH",
            true,
            "2026-01-05",
        )],
    );
    let dropped = drop_retired(
        &client,
        &mut [&mut dep, &mut ci],
        &scanned(&["acme/scanned"]),
    )
    .await;
    let expect: BTreeMap<String, Retired> = [
        ("acme/a/svc", Retired::Moved),
        ("acme/gone", Retired::Deleted),
        ("acme/lib/x", Retired::Archived),
        ("acme/old", Retired::Archived),
    ]
    .into_iter()
    .map(|(r, w)| (r.to_string(), w))
    .collect();
    assert_eq!(dropped, expect);
    let left: Vec<&str> = dep.items.iter().map(|i| i.repo.as_str()).collect();
    assert_eq!(
        left,
        [
            "acme/live",
            "acme/flaky",
            "acme/scanned",
            "GitLab runners (2)"
        ],
        "active, unknown (500), scanned and platform entries stay"
    );
    assert!(ci.items.is_empty(), "every snapshot passed in is pruned");
}

#[test]
fn urgent_new_is_none_on_baseline_and_counts_new_advisories() {
    let base = Diff {
        baseline: true,
        ..Default::default()
    };
    assert_eq!(base.urgent_new(), None);
    let d = Diff {
        new: vec![
            item("acme/a", "p", "1", "HIGH", true, "2026-01-05"),
            item("acme/a", "q", "1", "LOW", true, "2026-01-05"),
        ],
        new_advisories: vec![(
            item("acme/b", "r", "1", "CRITICAL", true, "2026-01-05"),
            vec!["X".into()],
        )],
        ..Default::default()
    };
    assert_eq!(d.urgent_new(), Some(2));
}

#[test]
fn platform_entries_are_judged_only_when_the_platform_answered() {
    use super::super::dependencies::PlatformChecked;
    let both = PlatformChecked {
        instance: true,
        runners: true,
    };
    assert!(
        platform_rescanned("GitLab instance (old.example.com)", both),
        "renamed host: judged, not carried"
    );
    assert!(
        platform_rescanned("GitLab runners (3)", both),
        "another runner count: judged"
    );
    assert!(
        !platform_rescanned(
            "GitLab runners (3)",
            PlatformChecked {
                instance: true,
                runners: false
            }
        ),
        "no runner list: carried"
    );
    assert!(
        !platform_rescanned("GitLab instance (x)", PlatformChecked::default()),
        "instance unreachable: carried"
    );
    assert!(!platform_rescanned("acme/svc", both));
}

#[test]
fn diff_finds_new_fixed_upgraded_and_carries_age() {
    let prev = snap(
        "2024-10-19",
        vec![
            item("acme/api", "lodash", "4.17.15", "HIGH", true, "2024-09-28"),
            item(
                "acme/api",
                "minimist",
                "0.0.8",
                "CRITICAL",
                true,
                "2024-10-05",
            ),
            item("acme/web", "axios", "0.19.2", "HIGH", true, "2024-10-12"),
            item("acme/gone", "qs", "6.5.2", "HIGH", true, "2024-10-12"),
        ],
    );
    let mut lodash = item("acme/api", "lodash", "4.17.15", "HIGH", true, "2024-10-26");
    lodash.advisories.push("CVE-2099-fresh".into());
    let current = vec![
        lodash,
        item("acme/web", "axios", "0.21.1", "HIGH", true, "2024-10-26"),
        item("acme/web", "vite", "5.2.0", "CRITICAL", true, "2024-10-26"),
    ];
    // acme/gone failed to scan this week.
    let d = diff(
        Some(&prev),
        current,
        "group `acme`",
        &scanned(&["acme/api", "acme/web"]),
    );
    assert!(!d.baseline);
    let new: Vec<_> = d
        .new
        .iter()
        .map(|i| format!("{}@{}", i.package, i.version))
        .collect();
    assert_eq!(new, vec!["axios@0.21.1", "vite@5.2.0"]);
    assert_eq!(d.new_advisories.len(), 1);
    assert_eq!(d.new_advisories[0].1, vec!["CVE-2099-fresh".to_string()]);
    let fixed: Vec<_> = d
        .fixed
        .iter()
        .map(|(i, still)| (i.package.as_str(), still.clone()))
        .collect();
    assert_eq!(
        fixed,
        vec![("minimist", None), ("axios", Some("0.21.1".to_string()))]
    );
    assert_eq!(
        d.carried.len(),
        1,
        "a repo that failed to scan is not fixed"
    );
    assert_eq!(d.carried[0].repo, "acme/gone");
    let lodash = d.open.iter().find(|i| i.package == "lodash").unwrap();
    assert_eq!(lodash.first_seen, "2024-09-28", "age survives across runs");
    assert_eq!(d.open.len(), 4, "3 current + 1 carried");
}

#[test]
fn tooling_repos_rank_below_services() {
    assert!(is_tooling_repo("acme/qa/web-tests"));
    assert!(is_tooling_repo("acme/frontend/boilerplates"));
    assert!(is_tooling_repo("acme/tools/qa-scripts"));
    assert!(!is_tooling_repo("acme/backend/api"));
    let open = vec![
        item(
            "acme/qa/e2e-tests",
            "a",
            "1",
            "CRITICAL",
            true,
            "2024-10-26",
        ),
        item(
            "acme/qa/e2e-tests",
            "b",
            "1",
            "CRITICAL",
            true,
            "2024-10-26",
        ),
        item("acme/backend/api", "c", "1", "CRITICAL", true, "2024-10-26"),
        item("acme/web", "d", "1", "CRITICAL", false, "2024-10-26"),
    ];
    let order: Vec<&str> = rank_repos(&open).iter().map(|r| r.repo).collect();
    // api 10 > tests 2×10×0.3 = 6 > web dev-only 2.5
    assert_eq!(
        order,
        vec!["acme/backend/api", "acme/qa/e2e-tests", "acme/web"]
    );
}

#[test]
fn subject_leads_with_the_change() {
    let d = diff(
        None,
        vec![item("acme/api", "x", "1", "HIGH", true, "2024-10-26")],
        "group `acme`",
        &scanned(&["acme/api"]),
    );
    assert_eq!(
        subject("acme", &d),
        "Dependency CVEs — acme: baseline · 1 open runtime critical/high"
    );
    let prev = snap(
        "2024-10-19",
        vec![item("acme/api", "old", "1", "HIGH", true, "2024-10-12")],
    );
    let d = diff(
        Some(&prev),
        vec![
            item("acme/api", "x", "1", "CRITICAL", true, "2024-10-26"),
            item("acme/api", "y", "1", "HIGH", false, "2024-10-26"),
        ],
        "group `acme`",
        &scanned(&["acme/api"]),
    );
    assert_eq!(
        subject("acme", &d),
        "Dependency CVEs — acme: 1 new critical/high · 1 open runtime critical/high · 1 fixed"
    );
}

fn meta(today: &'static str) -> ReportMeta<'static> {
    ReportMeta {
        group: "acme",
        today,
        repos_scanned: 4,
        total_repos: 4,
        unique_deps: 900,
        no_lockfile: vec!["acme/docs".into()],
        unsupported: vec!["acme/ios".into()],
        declared_only: vec!["acme/android".into()],
        infra_files: 3,
        ci_files: 0,
        ci_credentials: Vec::new(),
        ci_variables: Vec::new(),
        variables_unreadable: Vec::new(),
        internal_images: 1,
        dormant: BTreeMap::new(),
        warnings: "",
    }
}

#[test]
fn golden_weekly_email() {
    let prev = snap(
        "2024-10-19",
        vec![
            item(
                "acme/backend/api",
                "lodash",
                "4.17.15",
                "HIGH",
                true,
                "2024-09-28",
            ),
            item(
                "acme/backend/api",
                "minimist",
                "0.0.8",
                "CRITICAL",
                true,
                "2024-10-05",
            ),
        ],
    );
    let current = vec![
        item(
            "acme/backend/api",
            "lodash",
            "4.17.15",
            "HIGH",
            true,
            "2024-10-26",
        ),
        item("acme/web", "vite", "5.2.0", "CRITICAL", true, "2024-10-26"),
        item(
            "acme/qa/e2e-tests",
            "pillow",
            "10.3.0",
            "CRITICAL",
            true,
            "2024-10-26",
        ),
        item("acme/web", "<script>", "1", "MEDIUM", false, "2024-10-26"),
    ];
    let d = diff(
        Some(&prev),
        current,
        "group `acme`",
        &scanned(&["acme/backend/api", "acme/web", "acme/qa/e2e-tests"]),
    );
    let html = render_email(&meta("2024-10-26"), &d, true);
    crate::golden::assert_golden("render/dependency_email.html", &html);
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(
        !html.contains("<style"),
        "inline styles only: mail clients strip <style>"
    );
    // Gmail strips the `background:` shorthand (badges went white-on-white);
    // only `background-color` survives.
    assert!(
        !html.contains("background:"),
        "use background-color, never the shorthand"
    );
    assert!(!html.contains("<script>"), "package names are escaped");
    assert!(html.contains("open 4 wk"), "lodash first seen 4 weeks ago");
    assert!(html.contains("Fixed since 2024-10-19"));
    assert!(html.contains("<b>backend/api</b>: minimist 0.0.8"));
    let ranking =
        &html[html.find("Fix first").unwrap()..html.find("What this does not cover").unwrap()];
    assert!(
        ranking.find(">web ").unwrap() < ranking.find(">qa/e2e-tests").unwrap(),
        "services before tooling"
    );
}

#[test]
fn baseline_email_has_no_change_section() {
    let d = diff(
        None,
        vec![item(
            "acme/web",
            "vite",
            "5.2.0",
            "CRITICAL",
            true,
            "2024-10-26",
        )],
        "group `acme`",
        &scanned(&["acme/web"]),
    );
    let html = render_email(&meta("2024-10-26"), &d, false);
    assert!(html.contains("All 1 open findings") || html.contains("all 1 open findings"));
    assert!(
        !html.contains("All open findings"),
        "the body leaves the appendix to the attachment"
    );
    assert!(html.contains("first run — this week is the baseline"));
    assert!(!html.contains("New since"));
}

#[test]
fn end_of_life_findings_become_items_and_diff_like_packages() {
    let f = super::super::infra::InfraFinding {
        repo: "acme/web".into(),
        files: vec!["Dockerfile".into()],
        product: "nodejs".into(),
        version: "16".into(),
        what: "node:16".into(),
        verdict: super::super::infra::Verdict {
            severity: "HIGH",
            note: "16 reached end of life".into(),
            fix: "→ 22".into(),
        },
    };
    let items = items_from_infra(&[f], "2024-10-26");
    assert_eq!(
        (
            items[0].ecosystem.as_str(),
            items[0].package.as_str(),
            items[0].runtime
        ),
        ("end of life", "nodejs", true)
    );
    assert!(is_urgent(&items[0]), "a runtime past end of life is urgent");
    // Next week the image moved to 22: the EOL item is fixed.
    let prev = snap("2024-10-26", items);
    let d = diff(Some(&prev), vec![], "group `acme`", &scanned(&["acme/web"]));
    assert_eq!(d.fixed.len(), 1);
}

#[test]
fn ci_exposure_become_items_keyed_without_the_line() {
    use super::super::ci_exposure::{SecretHit, SecretKind};
    let hit = |line: usize, commented: bool| SecretHit {
        path: ".gitlab-ci.yml".into(),
        line,
        key: "DEPLOY_PASSWORD".into(),
        kind: SecretKind::Assignment,
        commented,
        len: 12,
        fingerprint: 1,
        evidence: super::super::ci_exposure::Evidence::Unclear,
    };
    let scan = |hits: Vec<SecretHit>| super::super::dependencies::RepoScan {
        path: "acme/app".into(),
        ci_exposure: hits,
        ..Default::default()
    };
    let items = items_from_ci_exposure(&[scan(vec![hit(30, false), hit(30, false)])], "2024-10-07");
    assert_eq!(items.len(), 1, "one key, one item");
    assert_eq!(
        (
            items[0].ecosystem.as_str(),
            items[0].package.as_str(),
            items[0].version.as_str()
        ),
        ("CI secret", ".gitlab-ci.yml · DEPLOY_PASSWORD", "active")
    );
    assert!(
        is_urgent(&items[0]),
        "a live secret in CI is urgent: it trips the mid-week alert"
    );
    // Moving the line keeps the key; commenting it out lowers it.
    assert_eq!(
        items_from_ci_exposure(&[scan(vec![hit(44, false)])], "x")[0].key(),
        items[0].key()
    );
    let c = &items_from_ci_exposure(&[scan(vec![hit(30, true)])], "x")[0];
    assert_eq!(
        (c.version.as_str(), c.severity.as_str()),
        ("commented out", "MEDIUM")
    );
    assert!(!is_urgent(c));
}

#[test]
fn ci_email_groups_credentials_by_value_and_never_shows_one() {
    use super::super::ci_exposure::{credentials, find_secrets};
    let value: String = "k9".repeat(10);
    let a = find_secrets(
        ".gitlab-ci.yml",
        &format!("variables:\n  STORE_PASSWORD: {value}\n"),
    );
    let b = find_secrets(
        "ci/release.yml",
        &format!("  - export UPLOAD_PASSWORD={value}\n"),
    );
    let mut m = meta("2024-10-21");
    m.ci_credentials = credentials(
        a.iter()
            .map(|h| ("acme/desktop", h))
            .chain(b.iter().map(|h| ("acme/netkit", h))),
    );
    let mut gone = item(
        "acme/web",
        ".gitlab-ci.yml · WEBHOOK_TOKEN",
        "active",
        "HIGH",
        true,
        "2024-10-07",
    );
    gone.ecosystem = "CI secret".into();
    let d = Diff {
        previous_date: Some("2024-10-14".into()),
        fixed: vec![(gone, None)],
        ..Default::default()
    };
    let html = render_ci_email(&m, &d);
    assert!(
        !render_email(&m, &d, true).contains("STORE_PASSWORD"),
        "the dependency email carries none of it"
    );
    assert!(html.contains("1 distinct credentials in 2 places, 1 of them live"));
    assert!(html.contains("STORE_PASSWORD, UPLOAD_PASSWORD"));
    assert!(html.contains("same value in 2 places across 2 repos — one rotation"));
    assert!(html.contains("No longer in the file") && html.contains("WEBHOOK_TOKEN"));
    assert_eq!(
        ci_subject("acme", &d, 1, 0),
        "CI credentials — acme: nothing new live · 1 live · 1 removed"
    );
    assert!(
        !html.contains(&value),
        "no credential value reaches the email"
    );
}

#[test]
fn ci_email_lists_unmasked_variables_grouped_by_value() {
    use super::super::security::unmasked_secret;
    let token: String = "dn5".repeat(10);
    let var = |key: &str, protected: bool| serde_json::json!({"key": key, "value": token, "masked": false, "protected": protected, "variable_type": "env_var", "environment_scope": "*"});
    let scan = |path: &str, v: serde_json::Value| super::super::dependencies::RepoScan {
        path: path.into(),
        variables: Some(unmasked_secret(&v).into_iter().collect()),
        ..Default::default()
    };
    let scans = vec![
        scan("acme/web", var("DNS_API_TOKEN", false)),
        scan("acme/api", var("DNS_API_TOKEN", true)),
    ];
    let mut m = meta("2024-10-21");
    m.ci_variables = variable_groups(&scans);
    m.variables_unreadable = vec!["acme/legacy".into(), "acme/web/*".into()];
    assert_eq!(
        m.ci_variables.len(),
        1,
        "one token stored twice is one secret"
    );
    let items = items_from_unmasked_variables(&scans, "2024-10-21");
    assert_eq!((items.len(), items[0].severity.as_str()), (2, "MEDIUM"));
    let d = Diff {
        baseline: true,
        open: items,
        ..Default::default()
    };
    let html = render_ci_email(&m, &d);
    assert!(html.contains(
        "1 distinct values in 2 variables; 1 of them readable from unprotected branches"
    ));
    assert!(html.contains("same value in 2 places") && html.contains("web (unprotected)"));
    assert!(html.contains("variables of 1 repos and 1 groups could not be read"));
    assert!(!html.contains(&token), "no value reaches the email");
}

#[test]
fn snapshots_from_before_the_split_do_not_report_ci_literals_as_fixed() {
    let mut ci = item(
        "acme/app",
        ".gitlab-ci.yml · DEPLOY_PASSWORD",
        "active",
        "HIGH",
        true,
        "2024-10-07",
    );
    ci.ecosystem = CI_LITERAL.into();
    let old = snap(
        "2024-10-14",
        vec![ci, item("acme/app", "x", "1", "HIGH", true, "2024-10-07")],
    );
    let prev = dependency_previous(Some(&serde_json::to_string(&old).unwrap())).unwrap();
    let d = diff(
        Some(&prev),
        vec![item("acme/app", "x", "1", "HIGH", true, "2024-10-21")],
        &old.scope,
        &scanned(&["acme/app"]),
    );
    assert!(
        d.fixed.is_empty(),
        "a CI literal moved to its own email is not a fix"
    );
}

#[test]
fn snapshot_round_trips_through_json() {
    let s = snap(
        "2024-10-19",
        vec![item(
            "acme/api",
            "lodash",
            "4.17.15",
            "HIGH",
            true,
            "2024-09-28",
        )],
    );
    let back: Snapshot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back, s);
}

#[test]
fn dormant_repos_are_marked_not_dropped() {
    let last: BTreeMap<String, String> = [
        ("acme/old".to_string(), "2024-01-10".to_string()),
        ("acme/edge".to_string(), "2025-01-01".to_string()),
        ("acme/live".to_string(), "2025-11-30".to_string()),
        ("acme/bad".to_string(), "not-a-date".to_string()),
    ]
    .into();
    let dormant = dormant_repos(&last, "2026-01-02");
    assert_eq!(dormant.get("acme/old").map(String::as_str), Some("2024-01"));
    assert!(dormant.contains_key("acme/edge"), "366 days: over a year");
    assert!(!dormant.contains_key("acme/live"));
    assert!(
        !dormant.contains_key("acme/bad"),
        "unparseable date: never guessed dormant"
    );
    assert!(dormant_repos(&last, "garbage").is_empty());

    let mut m = meta("2026-01-02");
    m.dormant = dormant;
    assert!(repo_cell(&m, "acme/old").contains("dormant · last change 2024-01"));
    assert_eq!(
        repo_cell(&m, "acme/live"),
        "live",
        "group prefix shortened, no mark"
    );

    let d = diff(
        None,
        vec![item(
            "acme/old",
            "lodash",
            "4.17.0",
            "CRITICAL",
            true,
            "2026-01-02",
        )],
        "group `acme`",
        &scanned(&["acme/old"]),
    );
    let html = render_email(&m, &d, false);
    assert!(html.contains(
        "1 of the 1 open runtime critical/high are in 1 repos with no activity for over a year"
    ));
    assert!(
        html.contains("dormant · last change 2024-01"),
        "marked in the ranking too"
    );
}

#[test]
fn ci_tables_group_rows_by_owning_group() {
    use super::super::security::VarKind;
    assert_eq!(owner_group("acme/web/shop", ""), "acme/web");
    assert_eq!(owner_group("acme/web/shop", "acme"), "web");
    assert_eq!(owner_group("acme/shop", "acme"), "(top)");
    let var = |keys: &str, repos: &[&str]| VarGroup {
        keys: vec![keys.to_string()],
        places: repos
            .iter()
            .map(|r| (r.to_string(), "*".to_string(), false))
            .collect(),
        kind: VarKind::Secret,
    };
    let html = ci_variables_section(
        &[
            var("WEB_ONE", &["acme/web/shop"]),
            var("API_ONE", &["acme/api/core"]),
            var("WEB_TWO", &["acme/web/blog"]),
            var("SHARED", &["acme/web/shop", "acme/api/core"]),
        ],
        "",
    );
    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle} missing"))
    };
    // One heading per group, in first-row order; a group's rows sit under its heading.
    assert!(at("acme/web <span") < at("WEB_ONE"));
    assert!(at("WEB_TWO") < at("acme/api <span"));
    assert!(at("acme/api <span") < at("API_ONE"));
    assert!(at("several groups") < at("SHARED"));
    assert!(html.contains("· 2</span>"), "web holds two rows");
}

#[test]
fn group_variables_merge_with_the_projects_that_inherit_them() {
    use super::super::security::{ancestor_groups, unmasked_secret};
    let groups: Vec<String> = ancestor_groups(["acme/web/shop", "acme/api"])
        .into_iter()
        .collect();
    assert_eq!(groups, vec!["acme", "acme/web"]);
    let v = serde_json::json!({"key": "DEPLOY_TOKEN", "value": "dn5".repeat(10), "masked": false});
    let scan = |path: &str| super::super::dependencies::RepoScan {
        path: path.into(),
        variables: Some(unmasked_secret(&v).into_iter().collect()),
        ..Default::default()
    };
    let audit = super::super::dependencies::Audit {
        scans: vec![scan("acme/web/shop")],
        group_scans: vec![scan("acme/web/*")],
        ..Default::default()
    };
    let merged = variable_groups(audit.variable_scans());
    assert_eq!(
        merged.len(),
        1,
        "same value on group and project is one secret"
    );
    assert_eq!(owner_group("acme/web/*", ""), "acme/web");
    let html = ci_variables_section(&merged, "");
    assert!(html.contains("acme/web/*") && html.contains("same value in 2 places"));
    assert_eq!(
        items_from_unmasked_variables(audit.variable_scans(), "2024-10-21").len(),
        2
    );
}
