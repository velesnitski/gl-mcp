use crate::golden::assert_golden;

#[test]
fn diff_stats_count_lines_not_headers_and_say_when_empty() {
    use serde_json::json;
    let diffs = vec![
        json!({"diff": "--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-old\n+new\n+more"}),
        json!({"diff": "+only"}),
    ];
    assert_eq!(super::render_diff_stats(&diffs), "2 files (+3, -1)");
    assert_eq!(super::render_diff_stats(&diffs[1..]), "1 file (+1, -0)");
    assert_eq!(
        super::render_diff_stats(&[]),
        "no changes against the target branch"
    );
}

/// Fixed clock so ages and staleness are reproducible.
fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339("2026-01-20T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc)
}

/// Synthetic merge requests covering every branch the renderers take: drafts,
/// stale and fresh, reviewed and unreviewed, merged by self and by others,
/// pipelines present and absent, nested project paths.
fn mr_fixtures() -> Vec<serde_json::Value> {
    vec![
        json!({"iid": 1, "title": "feat: add parser", "state": "merged", "draft": false,
               "author": {"username": "ada"}, "merged_by": {"username": "lin"},
               "created_at": "2026-01-01T09:00:00Z", "merged_at": "2026-01-02T15:30:00Z",
               "reviewers": [{"username": "lin"}, {"username": "sam"}],
               "source_branch": "feature/parser", "target_branch": "main",
               "references": {"full": "acme/core/api!1"}, "description": "Adds the parser.",
               "head_pipeline": {"status": "success"},
               "web_url": "https://git.example.com/acme/core/api/-/merge_requests/1"}),
        json!({"iid": 2, "title": "fix: crash on empty input", "state": "merged", "draft": false,
               "author": {"username": "sam"}, "merged_by": {"username": "sam"},
               "created_at": "2026-01-10T08:00:00Z", "merged_at": "2026-01-10T09:00:00Z",
               "reviewers": [], "source_branch": "hotfix/empty", "target_branch": "main",
               "references": {"full": "acme/web/site!2"}, "description": "",
               "pipeline": {"status": "failed"},
               "web_url": "https://git.example.com/acme/web/site/-/merge_requests/2"}),
        json!({"iid": 3, "title": "Draft: rework layout", "state": "opened", "draft": true,
               "author": {"username": "ada"},
               "created_at": "2026-01-02T10:00:00Z",
               "reviewers": [{"username": "lin"}], "source_branch": "chore/layout", "target_branch": "develop",
               "references": {"full": "acme/core/api!3"},
               "web_url": "https://git.example.com/acme/core/api/-/merge_requests/3"}),
        json!({"iid": 4, "title": "docs: readme", "state": "opened", "draft": false,
               "author": {"username": "kim"},
               "created_at": "2026-01-19T12:00:00Z",
               "reviewers": [], "source_branch": "docs/readme", "target_branch": "main",
               "references": {"full": "acme/core/worker!4"},
               "web_url": "https://git.example.com/acme/core/worker/-/merge_requests/4"}),
    ]
}

#[test]
fn golden_mr_renderers() {
    let mrs = mr_fixtures();
    assert_golden(
        "mrs/list.md",
        &render_list_merge_requests(false, true, mrs.clone()),
    );
    assert_golden(
        "mrs/list_summary.txt",
        &render_list_merge_requests(true, false, mrs.clone()),
    );
    assert_golden(
        "mrs/turnaround.md",
        &render_get_mr_turnaround("", "acme", 30, mrs.clone()),
    );
    assert_golden(
        "mrs/dashboard.md",
        &render_get_mr_dashboard("acme", false, mrs.clone(), now()),
    );
    assert_golden(
        "mrs/dashboard_summary.txt",
        &render_get_mr_dashboard("acme", true, mrs.clone(), now()),
    );
    assert_golden(
        "mrs/review_load.md",
        &render_get_review_load("", "acme", 30, false, mrs.clone()),
    );
    assert_golden(
        "mrs/review_load_summary.txt",
        &render_get_review_load("", "acme", 30, true, mrs),
    );
}

#[test]
fn golden_mr_discussions() {
    let discussions = vec![
        json!({"notes": [
            {"author": {"username": "lin"}, "body": "Please add a test for the empty case.", "created_at": "2026-01-01T10:00:00Z",
             "resolvable": true, "resolved": true, "system": false},
            {"author": {"username": "ada"}, "body": "Added.", "created_at": "2026-01-01T11:00:00Z",
             "resolvable": true, "resolved": true, "system": false}]}),
        json!({"notes": [
            {"author": {"username": "sam"}, "body": "Naming nit: `x` is unclear.", "created_at": "2026-01-02T09:00:00Z",
             "resolvable": true, "resolved": false, "system": false}]}),
        json!({"notes": [
            {"author": {"username": "bot"}, "body": "added 1 commit", "created_at": "2026-01-02T09:05:00Z",
             "resolvable": false, "system": true}]}),
    ];
    assert_golden(
        "mrs/discussions.md",
        &render_get_mr_discussions("acme/core/api", 1, false, discussions.clone()),
    );
    assert_golden(
        "mrs/discussions_summary.txt",
        &render_get_mr_discussions("acme/core/api", 1, true, discussions),
    );
}

fn merged(
    iid: u64,
    author: &str,
    merger: &str,
    created: &str,
    merged_at: &str,
) -> serde_json::Value {
    json!({"iid": iid, "title": format!("change {iid}"), "author": {"username": author},
           "merged_by": {"username": merger}, "created_at": created, "merged_at": merged_at,
           "web_url": format!("https://git.example.com/acme/api/-/merge_requests/{iid}")})
}

#[test]
fn turnaround_averages_over_several_mrs_and_keeps_a_full_day_in_hours() {
    let out = render_get_mr_turnaround(
        "",
        "acme",
        30,
        vec![
            merged(
                1,
                "ada",
                "lin",
                "2026-01-01T00:00:00Z",
                "2026-01-01T02:00:00Z",
            ), // 2h
            merged(
                2,
                "ada",
                "lin",
                "2026-01-02T00:00:00Z",
                "2026-01-02T06:00:00Z",
            ), // 6h
            merged(
                3,
                "sam",
                "sam",
                "2026-01-03T00:00:00Z",
                "2026-01-04T00:00:00Z",
            ), // exactly 24h
        ],
    );
    assert!(out.contains("- @ada: 2 MRs, avg 4.0h"), "{out}");
    assert!(out.contains("- @lin: 2 MRs merged, avg 4.0h"), "{out}");
    assert!(
        out.contains("— 24.0h"),
        "exactly a day is still shown in hours: {out}"
    );
}

fn opened(iid: u64, created: &str) -> serde_json::Value {
    json!({"iid": iid, "title": "t", "author": {"username": "ada"}, "created_at": created, "reviewers": [],
           "web_url": format!("https://git.example.com/acme/api/-/merge_requests/{iid}")})
}

#[test]
fn an_mr_exactly_a_week_old_is_not_stale() {
    let at_limit = render_get_mr_dashboard(
        "acme",
        false,
        vec![opened(1, "2026-01-13T12:00:00Z")],
        now(),
    );
    assert!(at_limit.contains("| Stale (>7d) | 0 |"), "{at_limit}");
    assert!(
        !at_limit.contains("Stale MRs"),
        "no stale section without stale MRs"
    );
    let over = render_get_mr_dashboard(
        "acme",
        false,
        vec![opened(1, "2026-01-13T11:00:00Z")],
        now(),
    );
    assert!(
        over.contains("| Stale (>7d) | 1 |") && over.contains("Stale MRs"),
        "{over}"
    );
    // With a stale MR present, the one exactly a week old is still not listed.
    let both = render_get_mr_dashboard(
        "acme",
        false,
        vec![
            opened(1, "2026-01-13T11:00:00Z"),
            opened(2, "2026-01-13T12:00:00Z"),
        ],
        now(),
    );
    assert!(
        both.contains("acme/api!1 ") && !both.contains("acme/api!2 "),
        "{both}"
    );
}

fn reviewed(reviewers: &[&str]) -> serde_json::Value {
    json!({"reviewers": reviewers.iter().map(|r| json!({"username": r})).collect::<Vec<_>>()})
}

#[test]
fn review_load_counts_bus_factor_scope_and_the_seventy_percent_line() {
    // 4 + 1 + 1 reviews: the top two reach 80% (5/6), so the bus factor is 2.
    let mrs = vec![
        reviewed(&["ada", "lin"]),
        reviewed(&["ada", "sam"]),
        reviewed(&["ada"]),
        reviewed(&["ada"]),
        reviewed(&[]),
    ];
    let out = render_get_review_load("acme/api", "", 30, false, mrs.clone());
    assert!(
        out.contains("## Code Review Load: acme/api"),
        "project scope when no group: {out}"
    );
    assert!(out.contains("**Bus factor:** 2"), "{out}");
    assert!(
        out.contains("across 4 MRs"),
        "the MR without reviewers is not counted: {out}"
    );
    // Exactly 70% is not flagged; above it is.
    let seventy: Vec<_> = (0..7)
        .map(|_| reviewed(&["ada"]))
        .chain((0..3).map(|_| reviewed(&["lin"])))
        .collect();
    assert!(
        render_get_review_load("", "g", 30, false, seventy.clone())
            .contains("reasonably distributed")
    );
    assert!(!render_get_review_load("", "g", 30, true, seventy).contains(">70%"));
    let heavy: Vec<_> = (0..8)
        .map(|_| reviewed(&["ada"]))
        .chain((0..2).map(|_| reviewed(&["lin"])))
        .collect();
    assert!(
        render_get_review_load("", "g", 30, false, heavy.clone())
            .contains("Distribute reviews more evenly")
    );
    assert!(render_get_review_load("", "g", 30, true, heavy).contains("(top reviewer >70%)"));
}

#[test]
fn empty_inputs_say_so_rather_than_rendering_empty_tables() {
    assert!(!render_get_mr_dashboard("acme", false, vec![], now()).contains('|'));
    assert!(!render_get_review_load("", "acme", 30, false, vec![]).is_empty());
    assert!(!render_get_mr_turnaround("", "acme", 30, vec![]).is_empty());
}

use super::*;
use serde_json::json;

/// `references.full` already carries the `!iid` — it must not be appended twice.
#[test]
fn mr_reference_does_not_duplicate_the_iid() {
    let mr = json!({ "references": { "full": "group/project!42" } });
    assert_eq!(mr_reference(&mr, 42), "group/project!42");
}

#[test]
fn mr_reference_falls_back_when_missing() {
    assert_eq!(mr_reference(&json!({}), 7), "!7");
    assert_eq!(
        mr_reference(&json!({ "references": { "full": "" } }), 7),
        "!7"
    );
}

#[test]
fn assignee_display_prefers_the_assignees_array() {
    let mr = json!({ "assignees": [{ "username": "alice" }] });
    assert_eq!(assignee_display(&mr), "@alice");
}

#[test]
fn assignee_display_joins_multiple_assignees() {
    let mr = json!({ "assignees": [{ "username": "alice" }, { "username": "bob" }] });
    assert_eq!(assignee_display(&mr), "@alice, @bob");
}

#[test]
fn assignee_display_falls_back_to_the_single_field() {
    // No `assignees` array, only the deprecated single `assignee`.
    let mr = json!({ "assignee": { "username": "carol" } });
    assert_eq!(assignee_display(&mr), "@carol");
}

/// The whole point of the fix: an unassigned MR must say so, not render blank.
#[test]
fn assignee_display_shows_unassigned_explicitly() {
    assert_eq!(assignee_display(&json!({})), "(unassigned)");
    assert_eq!(
        assignee_display(&json!({ "assignees": [] })),
        "(unassigned)"
    );
    assert_eq!(
        assignee_display(&json!({ "assignee": null })),
        "(unassigned)"
    );
}

/// Locks down `mr_project_path` behavior across the full surface of
/// realistic inputs. This helper feeds 6 downstream tools — a regression
/// here silently breaks MR analytics across the whole suite.
///
/// Mutations this test catches:
/// - Changing `/-/merge_requests/` → `/merge_requests/` (breaks subgroups)
/// - Replacing `strip_prefix('/')` with `trim_start_matches('/')` (works) vs
///   `replace('/', "")` (silently flattens `group/subgroup/proj` to `groupsubgroupproj`)
/// - Returning `Some("?".to_string())` on parse failure instead of `None`
/// - Returning `Some("".to_string())` for malformed URLs
/// - Skipping the empty-string guard
/// - Using `references.full` first (corrupts on `!` in project names)
/// - Trimming the wrong number of path segments
#[test]
fn mr_project_path_extracts_correctly_across_url_shapes() {
    // Standard project
    let mr = json!({
        "web_url": "https://gitlab.example.com/my-group/my-project/-/merge_requests/42"
    });
    assert_eq!(mr_project_path(&mr).as_deref(), Some("my-group/my-project"));

    // Nested subgroup (the main mutation hazard — `find("/merge_requests/")` would match too early)
    let mr = json!({
        "web_url": "https://gitlab.example.com/org/team/backend/api/-/merge_requests/7"
    });
    assert_eq!(
        mr_project_path(&mr).as_deref(),
        Some("org/team/backend/api")
    );

    // Self-hosted instance with non-default port
    let mr = json!({
        "web_url": "https://gitlab.internal.corp:8443/devops/platform/-/merge_requests/1"
    });
    assert_eq!(mr_project_path(&mr).as_deref(), Some("devops/platform"));

    // Single-segment path (user namespace, no group)
    let mr = json!({
        "web_url": "https://gitlab.com/alice/personal-repo/-/merge_requests/3"
    });
    assert_eq!(mr_project_path(&mr).as_deref(), Some("alice/personal-repo"));

    // Project name containing `!` (would corrupt naive `references.full` parsing)
    let mr = json!({
        "web_url": "https://gitlab.example.com/group/wow!stuff/-/merge_requests/1",
        "references": {"full": "group/wow!stuff!1"}  // ambiguous on .split('!').next()
    });
    // web_url path-decoded keeps the `!` literally; we should still get the right path
    assert_eq!(mr_project_path(&mr).as_deref(), Some("group/wow!stuff"));

    // ── Negative cases — all must return None, NOT Some("?") or Some("") ──

    // Missing web_url
    assert_eq!(mr_project_path(&json!({})), None);

    // web_url present but not a URL
    let mr = json!({"web_url": "not-a-url"});
    assert_eq!(mr_project_path(&mr), None);

    // Wrong URL shape (no /-/merge_requests/ segment)
    let mr = json!({"web_url": "https://gitlab.com/group/proj"});
    assert_eq!(mr_project_path(&mr), None);

    // The /merge_requests/ segment without the /-/ prefix must NOT match
    // (catches the most plausible refactor mutation: dropping `/-/`)
    let mr = json!({"web_url": "https://gitlab.com/group/proj/merge_requests/1"});
    assert_eq!(mr_project_path(&mr), None);

    // Empty path before the marker should yield None, not Some("")
    let mr = json!({"web_url": "https://gitlab.com/-/merge_requests/1"});
    assert_eq!(mr_project_path(&mr), None);

    // web_url is the wrong type (number instead of string)
    let mr = json!({"web_url": 42});
    assert_eq!(mr_project_path(&mr), None);
}
