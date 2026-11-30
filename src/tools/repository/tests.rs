use super::*;

#[test]
fn alternation_is_recognised_only_when_it_is_really_alternation() {
    // These would silently return nothing: GitLab matches the `|` literally,
    // and an empty result reads as "this string appears nowhere".
    assert!(looks_like_alternation("foo|bar"));
    assert!(looks_like_alternation("a|b|c"));
    assert!(looks_like_alternation(" left | right "));

    // A plain term must never be split — the retry costs API calls and would
    // relabel a legitimately empty result as something it is not.
    assert!(!looks_like_alternation("connection_config"));
    // A dangling pipe leaves only one real alternative; splitting adds nothing.
    assert!(!looks_like_alternation("foo|"));
    assert!(!looks_like_alternation("|foo"));
    assert!(!looks_like_alternation("|"));
}

#[test]
fn subject_only_message_has_no_description() {
    let (title, desc) = split_commit_message("docs: add README");
    assert_eq!(title, "docs: add README");
    assert_eq!(desc, None);
}

#[test]
fn body_goes_to_description_not_title() {
    let (title, desc) = split_commit_message(
        "docs: rewrite README\n\nThe old one claimed Xcode 9.4.\nIt has been wrong for years.",
    );
    assert_eq!(title, "docs: rewrite README");
    assert_eq!(
        desc.unwrap(),
        "The old one claimed Xcode 9.4.\nIt has been wrong for years."
    );
}

#[test]
fn overlong_subject_is_truncated_to_gitlab_limit() {
    let long = "x".repeat(400);
    let (title, _) = split_commit_message(&long);
    assert_eq!(title.chars().count(), 255, "GitLab rejects titles over 255");
    assert!(title.ends_with('…'));
}

/// Byte-slicing a Cyrillic subject at 255 would land mid-codepoint and panic.
#[test]
fn overlong_cyrillic_subject_truncates_on_a_char_boundary() {
    let long = "я".repeat(400);
    let (title, _) = split_commit_message(&long);
    assert_eq!(title.chars().count(), 255);
    assert!(title.len() > 255, "sanity: this is multi-byte per char");
}

#[test]
fn empty_subject_yields_empty_title_for_caller_to_backfill() {
    let (title, _) = split_commit_message("\n\nbody only");
    assert!(title.is_empty());
}

#[test]
fn blob_search_passes_ref_through_only_when_given() {
    let with = super::blob_search_params("needle", "release/1.2", 20);
    assert!(with.contains(&("ref", "release/1.2".to_string())));
    assert!(with.contains(&("scope", "blobs".to_string())));
    let without = super::blob_search_params("needle", "", 20);
    assert!(
        without.iter().all(|(k, _)| *k != "ref"),
        "no ref means the default branch"
    );
}

#[test]
fn search_code_params_accept_ref_name() {
    let p: crate::params::SearchCodeParams = serde_json::from_value(
        serde_json::json!({"query": "x", "project_id": "g/p", "ref_name": "feat/a"}),
    )
    .unwrap();
    assert_eq!(p.ref_name.as_deref(), Some("feat/a"));
}

#[test]
fn search_hits_put_source_first_and_collapse_binaries_and_lockfiles() {
    use serde_json::json;
    let out = super::render_search_hits(
        "needle",
        "g/p",
        &[
            json!({"path": "assets/icon.webp", "startline": 1, "data": "RIFF\u{FFFD}\u{FFFD}WEBPVP8"}),
            json!({"path": "bun.lock", "startline": 62, "data": "\"needle\": \"1.0\""}),
            json!({"path": "src/app.ts", "startline": 7, "data": "const needle = 1;"}),
            json!({"path": "data/blob.dat", "startline": 1, "data": "\u{1}\u{2}\u{3}ab"}),
        ],
    );
    assert!(out.contains("4 results"));
    assert!(out.contains("**src/app.ts:7**") && out.contains("const needle = 1;"));
    assert!(out.contains("_Also in lockfiles (1):_ bun.lock:62"));
    assert!(
        out.contains(
            "_Also in binary files (2), preview omitted:_ assets/icon.webp, data/blob.dat"
        )
    );
    assert!(!out.contains("WEBPVP8"), "no raw bytes in the output");
    assert!(out.find("src/app.ts").unwrap() < out.find("bun.lock").unwrap());
}

#[test]
fn binary_detection_by_extension_and_content() {
    assert!(super::is_binary_hit("a/B.PNG", "text"));
    assert!(!super::is_binary_hit(
        "a/b.rs",
        "fn main() {}\n\tlet x = 1;"
    ));
    assert!(super::is_binary_hit("a/b", "\u{0}\u{0}\u{0}x"));
    assert!(!super::is_binary_hit("a/b.txt", ""));
    assert!(super::is_lockfile("web/package-lock.json") && !super::is_lockfile("src/lock.rs"));
}

#[test]
fn binary_threshold_is_more_than_a_tenth_and_short_text_is_text() {
    assert!(
        !super::is_binary_hit("a.txt", "ab"),
        "short plain text is text"
    );
    let one_in_ten = format!("{}{}", "\u{1}", "a".repeat(9));
    assert!(
        !super::is_binary_hit("a.txt", &one_in_ten),
        "exactly 10% junk is not binary"
    );
    let two_in_ten = format!("{}{}", "\u{1}\u{2}", "a".repeat(8));
    assert!(super::is_binary_hit("a.txt", &two_in_ten));
}

#[test]
fn previews_are_cut_only_beyond_two_hundred_characters() {
    let hit = |data: &str| {
        super::render_search_hits(
            "q",
            "p",
            &[serde_json::json!({"path": "a.rs", "startline": 1, "data": data})],
        )
    };
    assert!(hit("short").contains("```\nshort\n```"));
    let exact = "x".repeat(200);
    assert!(
        hit(&exact).contains(&format!("```\n{exact}\n```")),
        "200 characters are shown whole"
    );
    assert!(hit(&"x".repeat(201)).contains(&format!("{}...", "x".repeat(200))));
}

#[test]
fn compare_lists_cap_at_twenty_commits_and_fifty_files() {
    use serde_json::json;
    let commits = |n: usize| {
        (0..n)
            .map(|i| json!({"short_id": format!("c{i}"), "title": "t", "author_name": "a"}))
            .collect::<Vec<_>>()
    };
    let files = |n: usize| {
        (0..n)
            .map(|i| json!({"new_path": format!("f{i}.rs"), "diff": "+x\n"}))
            .collect::<Vec<_>>()
    };
    let render = |c, f| {
        super::render_compare_branches(
            "p",
            "a",
            "b",
            json!({"commits": commits(c), "diffs": files(f)}),
        )
    };
    assert!(
        !render(20, 50).contains("more"),
        "at the caps nothing is elided"
    );
    let over = render(21, 51);
    assert!(
        over.contains("...and 1 more") && over.contains("...and 1 more files"),
        "{over}"
    );
}

#[test]
fn deploy_timeline_needs_more_than_one_day() {
    use serde_json::json;
    let d = |day: &str| json!({"created_at": format!("{day}T10:00:00Z"), "environment": {"name": "prod"}, "user": {"username": "ada"}});
    assert!(
        !super::render_get_deploy_frequency("p", 30, vec![d("2026-01-01"), d("2026-01-01")])
            .contains("**Daily:**")
    );
    assert!(
        super::render_get_deploy_frequency("p", 30, vec![d("2026-01-01"), d("2026-01-02")])
            .contains("**Daily:**")
    );
}
