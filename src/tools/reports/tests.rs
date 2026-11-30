#[test]
fn tail_ellipsis_cuts_on_characters_not_bytes() {
    use super::tail_ellipsis;
    assert_eq!(tail_ellipsis("src/a.rs", 60), "src/a.rs");
    let long = format!("{}/файл.rs", "d".repeat(70));
    let cut = tail_ellipsis(&long, 60);
    assert_eq!(cut.chars().count(), 60);
    assert!(cut.starts_with("...") && cut.ends_with("/файл.rs"));
    // Exactly at the limit is not cut.
    assert_eq!(tail_ellipsis(&"ж".repeat(60), 60), "ж".repeat(60));
}

use super::*;
use serde_json::json;

fn metric(path: &str, score: i32, grade: Grade, v: &[(&str, &str)]) -> FileMetricsPub {
    FileMetricsPub {
        path: path.into(),
        total_lines: 120,
        functions: 4,
        max_nesting: 2,
        violations: v.len(),
        score,
        grade,
        violation_details: v
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
    }
}

fn data() -> ProjectReportData<'static> {
    ProjectReportData {
        project_name: "widgets",
        project_desc: "Example service",
        ref_param: "main",
        repo_size: 3 * 1_048_576,
        langs: json!({"Rust": 71.5, "Shell": 28.5}),
        binary_files: vec!["assets/logo.png".into()],
        total_files: 42,
        contributors: vec![
            json!({"name": "Ada", "commits": 30, "additions": 900, "deletions": 100}),
        ],
        recent_commits: vec![json!({"short_id": "a1b2c3d4", "title": "fix: handle empty payload"})],
        conventional_pass: 8,
        ticket_pass: 5,
        length_pass: 10,
        failing_messages: vec![(
            "deadbeef".into(),
            "updated stuff".into(),
            vec!["no ticket reference".into()],
        )],
        commit_total: 10,
        total_source: 3,
        all_metrics: vec![
            metric("src/good.rs", 95, Grade::A, &[]),
            metric(
                "src/bad.rs",
                30,
                Grade::F,
                &[
                    ("G002", "Hardcoded secret"),
                    ("G003", "TODO without ticket"),
                ],
            ),
            metric(
                "src/mid.rs",
                70,
                Grade::C,
                &[("G003", "TODO without ticket")],
            ),
        ],
    }
}

#[test]
fn hostile_branch_and_language_names_are_escaped() {
    // Git permits `<` and `>` in ref names; GitLab echoes them back verbatim.
    let mut d = data();
    d.ref_param = "x<script>alert(1)</script>";
    d.langs = json!({"<img src=x onerror=alert(1)>": 100.0});
    d.failing_messages = vec![("<b>".into(), "s".into(), vec![])];
    let html = render_project_report(d);
    assert!(
        !html.contains("<script>alert"),
        "branch name must be escaped"
    );
    assert!(
        !html.contains("<img src=x"),
        "language name must be escaped"
    );
    assert!(!html.contains("<code><b></code>"), "sha must be escaped");
    assert!(html.contains("x&lt;script&gt;"));
}

fn dev_commit(title: &str, files: &[&str]) -> DevCommit {
    DevCommit {
        short_sha: "a1b2c3d4".into(),
        title: title.into(),
        time: "10:15".into(),
        files: files
            .iter()
            .map(|p| DevFile {
                path: (*p).into(),
                additions: 10,
                deletions: 2,
                is_new: p.contains("new"),
                lang: "Rust".into(),
            })
            .collect(),
    }
}

fn dev_data() -> DevReportData<'static> {
    DevReportData {
        username: "ada",
        display_name: "Ada Example",
        hours: 24,
        // 2026-09-19 is a Saturday; 23:30 is off-hours.
        events: vec![
            json!({"created_at": "2026-09-19T12:00:00Z"}),
            json!({"created_at": "2026-09-16T23:30:00Z"}),
            json!({"created_at": "2026-09-16T10:00:00Z"}),
        ],
        project_count: 2,
        total_additions: 60,
        total_deletions: 12,
        total_mr_merged: 1,
        all_commits: vec![
            (
                "acme/core/api".into(),
                dev_commit(
                    "fix: PROJ-7 hitfix parser",
                    &["src/lib.rs", "tests/parser_test.rs"],
                ),
            ),
            (
                "acme/core/api".into(),
                dev_commit("relase prep", &["src/new_mod.rs"]),
            ),
            (
                "acme/web/site".into(),
                dev_commit("hitfix again <b>", &["index.ts"]),
            ),
        ],
        all_files: 4,
        mrs: vec![
            json!({"iid": 3, "title": "Parser", "target_branch": "main", "reviewers": [],
                   "author": {"username": "ada"}, "merged_by": {"username": "ada"}}),
            json!({"iid": 4, "title": "Release", "target_branch": "release-RC1", "reviewers": [{"id": 1}]}),
            json!({"iid": 5, "title": "WIP", "draft": true, "target_branch": "main"}),
        ],
    }
}

#[test]
fn golden_dev_report() {
    crate::golden::assert_golden("reports/dev.html", &render_dev_report(dev_data()));
}

#[test]
fn dev_observations_count_each_signal_once() {
    let d = dev_data();
    let obs = dev_observations(&d.all_commits, &d.events, &d.mrs);
    let text: Vec<&str> = obs.iter().map(|(_, m)| m.as_str()).collect();
    let joined = text.join("\n");
    assert!(joined.contains("1 MR(s) merged by their own author"));
    // "hitfix" appears in two non-adjacent commits: listed once.
    assert_eq!(joined.matches("\"hitfix\"").count(), 1, "{joined}");
    assert!(joined.contains("\"relase\" &rarr; \"release\""));
    assert!(joined.contains("1 of 3 commits include test files (33%)"));
    assert!(joined.contains("1 event(s) on Saturday/Sunday"));
    assert!(joined.contains("1 event(s) before 7am or after 10pm"));
    assert!(joined.contains("1 of 3 commits reference tickets (33%)"));
    assert!(joined.contains("2 of 3 open MRs have no reviewers (66%)"));
}

#[test]
fn dev_report_escapes_names_titles_and_branches() {
    let mut d = dev_data();
    d.display_name = "<script>x</script>";
    d.mrs = vec![json!({"iid": 1, "title": "t", "target_branch": "a<img src=x>"})];
    let html = render_dev_report(d);
    assert!(!html.contains("<script>x"), "display name must be escaped");
    assert!(
        !html.contains("<img src=x>"),
        "target branch must be escaped"
    );
    assert!(!html.contains("again <b>"), "commit title must be escaped");
}

#[test]
fn golden_project_report() {
    crate::golden::assert_golden("reports/project.html", &render_project_report(data()));
}

#[test]
fn the_project_report_is_a_complete_document_with_the_gathered_facts() {
    let html = render_project_report(data());
    assert!(html.contains("<html") && html.trim_end().ends_with("</html>"));
    assert!(html.contains("widgets") && html.contains("Example service"));
    assert!(html.contains("3.0 MB"), "repository size is humanised");
    assert!(html.contains("Rust"), "languages appear");
    assert!(
        html.contains("updated stuff"),
        "a failing commit message is shown"
    );
}

#[test]
fn files_are_listed_worst_first_and_violations_are_ranked_by_frequency() {
    let html = render_project_report(data());
    let bad = html.find("src/bad.rs").expect("bad listed");
    let mid = html.find("src/mid.rs").expect("mid listed");
    let good = html.find("src/good.rs");
    assert!(bad < mid, "worst file first");
    if let Some(g) = good {
        assert!(mid < g, "best file last");
    }
    // G003 occurs twice, G002 once — the more frequent issue ranks first.
    let g3 = html.find("G003").expect("G003 listed");
    let g2 = html.find("G002").expect("G002 listed");
    assert!(g3 < g2, "issues ranked by frequency");
}

#[test]
fn an_empty_analysis_does_not_divide_by_zero() {
    let mut d = data();
    d.all_metrics.clear();
    d.total_source = 0;
    d.commit_total = 0;
    let html = render_project_report(d);
    assert!(!html.contains("NaN"), "no NaN from an empty average");
    assert!(html.contains("</html>"));
}

#[test]
fn hostile_text_in_gathered_data_is_escaped() {
    let mut d = data();
    d.project_desc = "<img src=x onerror=alert(1)>";
    d.failing_messages[0].1 = "<script>alert(1)</script>".into();
    let html = render_project_report(d);
    assert!(
        !html.contains("<img src=x onerror"),
        "description must be escaped"
    );
    assert!(
        !html.contains("<script>alert(1)</script>"),
        "commit subject must be escaped"
    );
}
