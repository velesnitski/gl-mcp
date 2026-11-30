use super::*;

#[test]
fn ai_cost_trailers_are_summed_per_repo_and_rendered_only_when_present() {
    let msg = "feat: x (ADR 74)\n\nbody\n\nAI-Model: claude-opus-5-5\nAI-Tokens: in=54 out=32.7k cache-read=9.8M cache-write=1.4M\nAI-Cost: 13.81 USD (API list price, 12 responses)\nCo-Authored-By: Claude <noreply@anthropic.com>";
    assert_eq!(parse_ai_spend(msg), Some((13.81, 32_700, 9_800_000)));
    assert_eq!(parse_ai_spend("chore: no trailers"), None);
    assert_eq!(parse_ai_spend("AI-Cost: n/a"), None);

    let none = repo("acme/a", "t", RepoMarkers::default());
    assert!(html_ai_spend(std::slice::from_ref(&none), "acme").is_empty());
    assert!(md_ai_spend(std::slice::from_ref(&none), "acme").is_empty());

    let mk = |cost: f64, n: usize| RepoMarkers {
        ai_spend_commits: n,
        ai_spend_cost: cost,
        ai_spend_output: 32_700,
        ai_spend_cache_read: 9_800_000,
        ..Default::default()
    };
    let rs = vec![
        repo("acme/cheap", "t", mk(2.0, 1)),
        repo("acme/dear", "t", mk(30.0, 3)),
        none,
    ];
    let md = md_ai_spend(&rs, "acme").join("\n");
    assert!(md.contains("### AI Spend — $32.00 over 4 stamped commits"));
    assert!(
        md.find("| dear |").unwrap() < md.find("| cheap |").unwrap(),
        "most expensive first"
    );
    assert!(md.contains("| dear | 3 | 30.00 | 10.00 | 33k | 9.8M |"));
    let html = html_ai_spend(&rs, "acme");
    assert!(
        html.contains("id=\"ai-spend\"") && html.contains("<td>10.00</td>") && !html.contains('`')
    );
}

// ─── Report renderers: exercised on a synthetic scan, no network ───

fn repo(path: &str, team: &str, m: RepoMarkers) -> RepoResult {
    RepoResult {
        path: path.into(),
        team: team.into(),
        last_activity: "2026-09-01T00:00:00Z".into(),
        web_url: format!("https://git.example.com/{path}"),
        default_branch: "main".into(),
        markers: m,
    }
}

fn dormant(path: &str, team: &str, when: &str) -> DormantRepo {
    DormantRepo {
        path: path.into(),
        team: team.into(),
        last_activity: when.into(),
        web_url: format!("https://git.example.com/{path}"),
    }
}

/// Two teams: one configured repo with AI commits, one invisible-usage repo
/// (commits but no config), one untouched repo, plus a dormant one.
fn scan() -> AdoptionScan {
    let configured = RepoMarkers {
        claude_md: true,
        claude_md_size: 4000,
        agents_count: 2,
        ai_commits: 6,
        total_commits: 10,
        ai_commits_default: 6,
        ..Default::default()
    };

    let invisible = RepoMarkers {
        ai_commits: 3,
        total_commits: 4,
        ..Default::default()
    };

    AdoptionScan {
        group: "acme".into(),
        days: 30,
        dormant_days: 90,
        active: vec![
            repo("acme/core/api", "core", configured),
            repo("acme/web/site", "web", invisible),
            repo("acme/web/docs", "web", RepoMarkers::default()),
        ],
        dormant: vec![dormant("acme/core/legacy", "core", "2025-01-01T00:00:00Z")],
    }
}

/// Every section of both reports populated: L1–L3 repos, in-flight branches,
/// invisible usage, quality flags, stale config, dormant repos, three teams.
fn rich_scan() -> AdoptionScan {
    let l3 = RepoMarkers {
        claude_md: true,
        claude_md_size: 6000,
        agents_count: 3,
        skills_count: 2,
        commands: true,
        shared_settings: true,
        hooks: true,
        mcp_json: true,
        adr_count: 12,
        ai_commits: 40,
        total_commits: 100,
        ai_commits_default: 25,
        tasks_dir: true,
        tasks_recent_commits: 5,
        claude_recent_commits: 3,
        ai_mr_count: 4,
        total_mr_count: 10,
        adr_recent_commits: 2,
        ai_mr_merged: 4,
        ai_mr_unreviewed: 1,
        claude_md_last_touch: Some("2026-08-20T10:00:00Z".into()),
        ai_authors: vec![("ada".into(), 30), ("lin".into(), 10)],
        ai_tools: vec!["Claude".into()],
        ai_sample: Some(("a1b2c3d4".into(), "feat: add parser".into())),
        ai_author_set: vec!["ada".into(), "lin".into()],
        all_author_set: vec!["ada".into(), "lin".into(), "sam".into()],
        ..Default::default()
    };

    let l2_unused = RepoMarkers {
        claude_md: true,
        claude_md_size: 900,
        agents_count: 1,
        total_commits: 20,
        claude_md_stale: true,
        claude_md_lines: 260,
        claude_md_last_touch: Some("2025-11-01T00:00:00Z".into()),
        all_author_set: vec!["sam".into()],
        ..Default::default()
    };

    let l1 = RepoMarkers {
        agents_md: true,
        cursor: true,
        mcp_json: true,
        mcp_json_inline_secret: true,
        tasks_dir: true,
        tasks_recent_commits: 2,
        total_commits: 15,
        all_author_set: vec!["kim".into()],
        ..Default::default()
    };

    let in_flight = RepoMarkers {
        branch_hits: vec!["feature/claude-setup".into()],
        total_commits: 8,
        all_author_set: vec!["kim".into()],
        ..Default::default()
    };

    let invisible = RepoMarkers {
        ai_commits: 12,
        total_commits: 30,
        ai_authors: vec![("joe".into(), 12)],
        ai_tools: vec!["Copilot".into()],
        ai_author_set: vec!["joe".into()],
        all_author_set: vec!["joe".into(), "sam".into()],
        ..Default::default()
    };

    AdoptionScan {
        group: "acme".into(),
        days: 30,
        dormant_days: 90,
        active: vec![
            repo("acme/core/api", "core", l3),
            repo("acme/core/worker", "core", l2_unused),
            repo("acme/web/site", "web", l1),
            repo("acme/web/app", "web", in_flight),
            repo("acme/data/etl", "data", invisible),
            repo("acme/data/notebooks", "data", RepoMarkers::default()),
        ],
        dormant: vec![
            dormant("acme/core/legacy", "core", "2025-01-01T00:00:00Z"),
            dormant("acme/ops/old-infra", "ops", "2024-06-01T00:00:00Z"),
        ],
    }
}

#[test]
fn golden_adoption_reports() {
    crate::golden::assert_golden(
        "adoption/scorecard.md",
        &render_ai_adoption(false, rich_scan()),
    );
    crate::golden::assert_golden(
        "adoption/summary.txt",
        &render_ai_adoption(true, rich_scan()),
    );
    crate::golden::assert_golden(
        "adoption/report.html",
        &render_ai_adoption_html(rich_scan()),
    );
}

#[test]
fn the_markdown_scorecard_rolls_up_teams_and_names_adopters() {
    let out = render_ai_adoption(false, scan());
    assert!(out.contains("acme"), "the group is named");
    assert!(out.contains("### By Team"));
    for team in ["core", "web"] {
        assert!(
            out.lines().any(|l| l.starts_with(&format!("| {team} "))),
            "team row for {team}:\n{out}"
        );
    }
    assert!(out.contains("### Adopting Repos"));
    assert!(
        out.contains("api"),
        "the configured repo is listed as adopting"
    );
    // Invisible usage is surfaced rather than counted as "no AI".
    assert!(
        out.to_lowercase().contains("invisible"),
        "invisible-usage section:\n{out}"
    );
    assert!(out.contains("site"));
}

#[test]
fn the_summary_is_short_and_still_states_the_headline() {
    let full = render_ai_adoption(false, scan());
    let short = render_ai_adoption(true, scan());
    assert!(
        short.len() < full.len() / 2,
        "summary must actually be shorter"
    );
    assert!(!short.contains("### Adopting Repos"));
    assert!(short.contains("core") && short.contains("web"));
}

#[test]
fn empty_and_all_dormant_groups_say_why_nothing_was_scanned() {
    let none = AdoptionScan {
        group: "x".into(),
        days: 30,
        dormant_days: 90,
        active: vec![],
        dormant: vec![],
    };
    assert!(render_ai_adoption(false, none).contains("No projects found for 'x'"));
    let asleep = AdoptionScan {
        group: "x".into(),
        days: 30,
        dormant_days: 90,
        active: vec![],
        dormant: vec![dormant("x/a", "t", "2024-01-01"), dormant("x/b", "t", "")],
    };
    let msg = render_ai_adoption(false, asleep);
    assert!(msg.contains("all 2 repos dormant"), "{msg}");
    assert!(msg.contains("90d"), "the threshold is stated: {msg}");
}

#[test]
fn the_html_report_is_a_complete_escaped_document() {
    let html = render_ai_adoption_html(scan());
    assert!(html.contains("<html") && html.trim_end().ends_with("</html>"));
    assert!(html.contains("acme/core/api") || html.contains("api"));
    assert!(
        html.contains("https://git.example.com/acme/core/api"),
        "repos link to their project"
    );
    // The dormant repo is offered as an archive candidate, not silently dropped.
    assert!(html.contains("legacy"));
    // Hostile content in a path must not become markup.
    let mut s = scan();
    s.active[0].path = "acme/<script>alert(1)</script>".into();
    let evil = render_ai_adoption_html(s);
    assert!(
        !evil.contains("<script>alert(1)</script>"),
        "path must be HTML-escaped"
    );
}

#[test]
fn dormant_helpers_sort_oldest_first_with_unknown_last_and_count_per_team() {
    let d = vec![
        dormant("a", "t1", "2025-06-01"),
        dormant("b", "t2", ""),
        dormant("c", "t1", "2024-02-01"),
    ];
    let order: Vec<&str> = sorted_dormant(&d).iter().map(|r| r.path.as_str()).collect();
    assert_eq!(order, vec!["c", "a", "b"]);
    let by = dormant_by_team(&d);
    assert_eq!(by.get("t1"), Some(&2));
    assert_eq!(by.get("t2"), Some(&1));
}

fn empty() -> RepoMarkers {
    RepoMarkers::default()
}

/// Exact-match flag lookup (quality_flags returns owned Strings).
fn fl(m: &RepoMarkers, flag: &str) -> bool {
    quality_flags(m).iter().any(|f| f == flag)
}

#[test]
fn test_level_0_no_markers() {
    let m = empty();
    assert_eq!(adoption_level(&m), 0);
    assert!(quality_flags(&m).is_empty());
}

#[test]
fn push_other_dedupes_and_caps() {
    let mut m = empty();
    for t in ["aider", "aider", "copilot", "windsurf", "continue", "extra"] {
        push_other(&mut m, t);
    }
    // deduped ("aider" once) and capped at 4
    assert_eq!(m.other_ai, vec!["aider", "copilot", "windsurf", "continue"]);
}

/// A Copilot-/Aider-only repo must not read as L0 "no AI" — tool-agnostic.
#[test]
fn non_claude_tool_counts_as_a_marker() {
    let mut m = empty();
    push_other(&mut m, "copilot");
    assert!(m.has_any_marker());
    assert_eq!(adoption_level(&m), 1); // Exploring, not None
}

/// A committed code-graph index is a marker too.
#[test]
fn codebase_memory_counts_as_a_marker() {
    let mut m = empty();
    m.codebase_memory = true;
    assert!(m.has_any_marker());
    assert_eq!(adoption_level(&m), 1);
}

#[test]
fn marker_list_shows_new_markers() {
    let mut m = empty();
    m.codebase_memory = true;
    m.output_styles = true;
    m.plugins = true;
    m.llms_txt = true;
    push_other(&mut m, "copilot");
    push_other(&mut m, "aider");
    let r = RepoResult {
        path: "x".into(),
        team: "t".into(),
        last_activity: String::new(),
        web_url: String::new(),
        default_branch: "main".into(),
        markers: m,
    };
    let list = r.marker_list();
    assert!(list.contains("agent-memory"), "got: {list}");
    assert!(list.contains("output-styles"), "got: {list}");
    assert!(list.contains("plugins"), "got: {list}");
    assert!(list.contains("llms.txt"), "got: {list}");
    assert!(list.contains("copilot+aider"), "got: {list}");
}

/// JetBrains Junie / Gemini / Cline configs must register (tool-agnostic).
#[test]
fn jetbrains_and_other_assistants_count() {
    for tool in ["junie", "gemini", "cline"] {
        let mut m = empty();
        push_other(&mut m, tool);
        assert!(m.has_any_marker(), "{tool} should be a marker");
        assert_eq!(adoption_level(&m), 1);
    }
}

#[test]
fn maturity_tier_bands() {
    assert_eq!(maturity_tier(0.0), "Nascent");
    assert_eq!(maturity_tier(14.9), "Nascent");
    assert_eq!(maturity_tier(15.0), "Emerging");
    assert_eq!(maturity_tier(20.0), "Emerging"); // backend today
    assert_eq!(maturity_tier(30.0), "Mainstream");
    assert_eq!(maturity_tier(50.0), "Advanced");
    assert_eq!(maturity_tier(75.0), "Leading");
    assert_eq!(maturity_tier(100.0), "Leading");
}

#[test]
fn coverage_band_thresholds() {
    assert_eq!(coverage_band(0.0), "ad-hoc");
    assert_eq!(coverage_band(24.9), "ad-hoc");
    assert_eq!(coverage_band(25.0), "partial");
    assert_eq!(coverage_band(59.9), "partial");
    assert_eq!(coverage_band(60.0), "standardized");
}

fn bench_repo(markers: RepoMarkers) -> RepoResult {
    RepoResult {
        path: "g/r".into(),
        team: "t".into(),
        last_activity: String::new(),
        web_url: String::new(),
        default_branch: "main".into(),
        markers,
    }
}

/// compute_benchmark reflects coverage + the invisible-usage suggestion:
/// one configured repo + one usage-but-no-config repo → 50% coverage and
/// a "1 repo(s) have AI usage but no config" advice line.
#[test]
fn benchmark_coverage_and_invisible_suggestion() {
    // A marker → counts as configured; usage evidence with no config marker.
    let configured = RepoMarkers {
        claude_md: true,
        ..Default::default()
    };
    let invisible = RepoMarkers {
        ai_commits: 7,
        ..Default::default()
    };
    let results = vec![bench_repo(configured), bench_repo(invisible)];

    // org dev rate 20% (1 of 5) → Emerging band, one dev short of Mainstream.
    let b = compute_benchmark(&results, 20.0, 1, 5);
    assert_eq!(b.tier, "Emerging");
    assert_eq!(b.configured_active, 1);
    assert_eq!(b.active_count, 2);
    assert!((b.cov_pct - 50.0).abs() < 1e-9, "cov {}", b.cov_pct);
    assert_eq!(b.cov_band, "partial");
    assert!(
        b.suggestions
            .iter()
            .any(|s| s.contains("1 repo(s) have AI usage but no config")),
        "suggestions: {:?}",
        b.suggestions
    );
    // Plain prose only — no markdown emphasis leaks into the shared strings.
    assert!(b.suggestions.iter().all(|s| !s.contains("**")));
}

/// The drift guard: BOTH renderers must emit the section and the tier.
/// The HTML path silently lacking the whole benchmark was the ADR-042 bug;
/// pin both formats so a future refactor can't drop one again.
#[test]
fn benchmark_rendered_by_both_paths() {
    let m = RepoMarkers {
        claude_md: true,
        ..Default::default()
    };
    let b = compute_benchmark(&[bench_repo(m)], 55.0, 6, 11); // Advanced

    let md = render_benchmark_md(&b).join("\n");
    assert!(md.contains("### Industry Benchmark"));
    assert!(md.contains("Maturity: Advanced"));

    let html = render_benchmark_html(&b, |s| s.to_string());
    assert!(html.contains("Industry Benchmark"));
    assert!(html.contains(">Advanced<"));
    assert!(html.contains("class=\"bench-tier g\"")); // Advanced → green
    // No raw markdown emphasis in HTML output.
    assert!(!html.contains("**"));

    // Reference footer cites substantive AI-adoption sources — the
    // Pragmatic Engineer AI-tooling survey and the DORA 2025 AI report —
    // not homepages, and not the llms.txt file-format convention (which
    // stays only as a detection marker).
    for r in [md.as_str(), html.as_str()] {
        assert!(r.contains("Pragmatic Engineer"));
        assert!(r.contains("/p/ai-tooling-2026"));
        assert!(r.contains("dora.dev/dora-report-2025/"));
        assert!(r.contains("humanlayer/12-factor-agents"));
        assert!(!r.contains("llmstxt.org"));
        // Redundant docs link dropped (best-practices covers it).
        assert!(!r.contains("docs.claude.com"));
    }
}

/// llms.txt and .claude depth (output-styles/plugins) each count as markers.
#[test]
fn llms_txt_and_claude_depth_count() {
    let mut m = empty();
    m.llms_txt = true;
    assert!(m.has_any_marker());
    let mut m2 = empty();
    m2.output_styles = true;
    assert!(m2.has_any_marker());
    let mut m3 = empty();
    m3.plugins = true;
    assert!(m3.has_any_marker());
}

#[test]
fn test_bot_author_detection() {
    assert!(is_bot_author("renovate[bot]"));
    assert!(is_bot_author("Dependabot"));
    assert!(is_bot_author("GitHub Actions"));
    assert!(is_bot_author("release bot"));
    // Humans whose names merely contain "bot" letters must NOT be excluded.
    assert!(!is_bot_author("Abbott Costello"));
    assert!(!is_bot_author("Jane Developer"));
}

#[test]
fn test_collect_author_sets_people_rate() {
    let commits = vec![
        serde_json::json!({"author_name": "Alice Dev",
            "message": "feat: x\n\nCo-Authored-By: Claude <noreply@anthropic.com>"}),
        serde_json::json!({"author_name": "Bob Dev", "message": "fix: y"}),
        serde_json::json!({"author_name": "renovate[bot]", "message": "chore: bump deps"}),
        // Alice again, non-AI — still one distinct dev, still AI-adopting.
        serde_json::json!({"author_name": "Alice Dev", "message": "docs: z"}),
    ];
    let (ai, all) = collect_author_sets(&commits);
    assert_eq!(all, vec!["Alice Dev".to_string(), "Bob Dev".to_string()]);
    assert_eq!(ai, vec!["Alice Dev".to_string()]);
    // The developer-adoption rate for this fixture: 1/2 devs.
}

#[test]
fn test_collect_author_sets_empty_and_missing_author() {
    let commits = vec![
        serde_json::json!({"message": "no author field"}),
        serde_json::json!({"author_name": "", "message": "blank author"}),
    ];
    let (ai, all) = collect_author_sets(&commits);
    assert!(ai.is_empty());
    assert!(all.is_empty());
}

#[test]
fn test_active_counts_usage_without_config() {
    // Config-only repo: a marker → configured (level ≥ 1) and active.
    let mut cfg = empty();
    cfg.claude_md = true;
    assert!(adoption_level(&cfg) >= 1);
    assert!(cfg.is_active());

    // Usage-only: AI-trailed commits, no config markers. Config axis stays L0,
    // but it IS active — the case the roll-up previously dropped.
    let mut usage = empty();
    usage.ai_commits = 5;
    usage.total_commits = 5;
    assert_eq!(adoption_level(&usage), 0);
    assert!(usage.has_usage_evidence());
    assert!(usage.is_active());

    // Squash-hidden: trailers only on a feature branch (0 on default) still count.
    let mut squash = empty();
    squash.ai_commits = 2;
    squash.ai_commits_default = 0;
    squash.total_commits = 40;
    assert_eq!(adoption_level(&squash), 0);
    assert!(squash.is_active());

    // Truly empty: neither configured nor active.
    let none = empty();
    assert_eq!(adoption_level(&none), 0);
    assert!(!none.is_active());
}

#[test]
fn test_trailer_tool_parses_name() {
    let msg =
        "feat: add widget\n\nCo-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>";
    assert_eq!(trailer_tool(msg), Some("Claude Opus 4.7".to_string()));
    let plain = "fix: typo\n\nCo-authored-by: GitHub Copilot <copilot@github.com>";
    assert_eq!(trailer_tool(plain), Some("GitHub Copilot".to_string()));
}

#[test]
fn ai_coauthors_are_recognised_by_domain_or_unambiguous_name() {
    let tool = |l: &str| ai_coauthor_tool(l);
    assert_eq!(
        tool("Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>"),
        Some("Claude")
    );
    assert_eq!(
        tool("Co-authored-by: Claude <noreply@anthropic.com>"),
        Some("Claude")
    );
    assert_eq!(tool("Co-authored-by: Claude Code"), Some("Claude"));
    assert_eq!(
        tool("Co-authored-by: GitHub Copilot <copilot@github.com>"),
        Some("Copilot")
    );
    assert_eq!(
        tool("Co-authored-by: Cursor Agent <cursoragent@cursor.com>"),
        Some("Cursor")
    );
    assert_eq!(
        tool("Co-authored-by: aider (gpt-x) <noreply@aider.chat>"),
        Some("Aider")
    );
    assert_eq!(
        tool("Co-authored-by: openhands <openhands@all-hands.dev>"),
        Some("OpenHands")
    );
    assert_eq!(
        tool("Co-authored-by: Codex <codex@example.com>"),
        Some("Codex")
    );
    assert_eq!(
        tool("Co-authored-by: Devin AI <bot@devin.ai>"),
        Some("Devin")
    );
    assert_eq!(
        tool("    co-authored-by: Gemini <gemini@example.com>"),
        Some("Gemini"),
        "indentation and case"
    );
    // People who share a tool's name stay people.
    assert_eq!(
        tool("Co-authored-by: Claude Dupont <claude.dupont@example.com>"),
        None
    );
    assert_eq!(
        tool("Co-authored-by: Devin Smith <devin@example.com>"),
        None
    );
    assert_eq!(
        tool("Co-authored-by: Patsy Cline <patsy@example.com>"),
        None
    );
    assert_eq!(
        tool("Co-authored-by: Jo Brooks <jo@example.com>"),
        None,
        "no substring matches"
    );
    assert_eq!(
        tool("Reviewed-by: Claude Opus <noreply@anthropic.com>"),
        None,
        "only co-author trailers"
    );
}

#[test]
fn ai_in_the_message_does_not_make_a_human_pairing_an_ai_commit() {
    assert!(!is_ai_commit(
        "fix AI summary endpoint\n\nCo-authored-by: Jane Doe <jane@example.com>"
    ));
    assert!(is_ai_commit(
        "fix: x\n\nCo-authored-by: Cursor Agent <cursoragent@cursor.com>"
    ));
    assert!(
        is_ai_commit("aider: rename helper"),
        "aider's commit prefix"
    );
    assert!(!is_ai_commit("plain commit"));
}

#[test]
fn ai_mr_descriptions_need_a_tool_not_just_a_co_author() {
    assert!(is_ai_mr_description(
        "Adds X.\n\n\u{1F916} Generated with [Claude Code](https://claude.com/claude-code)"
    ));
    assert!(is_ai_mr_description("Generated with Codex"));
    assert!(is_ai_mr_description(
        "Co-authored-by: openhands <openhands@all-hands.dev>"
    ));
    assert!(!is_ai_mr_description(
        "Pairing session.\n\nCo-authored-by: Jane Doe <jane@example.com>"
    ));
    assert!(!is_ai_mr_description(
        "Generated with love by the platform team"
    ));
}

#[test]
fn unreviewed_ai_merges_count_missing_reviewers_and_self_merges() {
    let mr = |state: &str, desc: &str, reviewers: serde_json::Value, author: &str, merger: &str| {
        serde_json::json!({"state": state, "description": desc, "reviewers": reviewers,
                           "author": {"username": author}, "merged_by": {"username": merger}})
    };
    let ai = "\u{1F916} Generated with Claude Code";
    let mrs = vec![
        mr(
            "merged",
            ai,
            serde_json::json!([{"username": "lin"}]),
            "ada",
            "lin",
        ), // reviewed
        mr("merged", ai, serde_json::json!([]), "ada", "lin"), // no reviewer
        mr(
            "merged",
            ai,
            serde_json::json!([{"username": "lin"}]),
            "ada",
            "ada",
        ), // self-merged
        mr("opened", ai, serde_json::json!([]), "ada", ""),    // not merged
        mr(
            "merged",
            "human change",
            serde_json::json!([]),
            "sam",
            "sam",
        ), // not AI
    ];
    assert_eq!(unreviewed_ai_merges(&mrs), (3, 2));
    assert_eq!(unreviewed_ai_merges(&[]), (0, 0));
}

#[test]
fn test_trailer_tool_ignores_humans() {
    let msg = "pair work\n\nCo-Authored-By: Jane Doe <jane@my-org.example>";
    assert_eq!(trailer_tool(msg), None);
    assert_eq!(trailer_tool("no trailer at all"), None);
}

#[test]
fn test_ai_usage_details_authors_tools_sample() {
    let commits = vec![
        serde_json::json!({
            "short_id": "aaaa1111",
            "title": "newest trailed commit",
            "author_name": "Dev One",
            "message": "newest trailed commit\n\nCo-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>"
        }),
        serde_json::json!({
            "short_id": "bbbb2222",
            "title": "untrailed commit",
            "author_name": "Dev Two",
            "message": "untrailed commit"
        }),
        serde_json::json!({
            "short_id": "cccc3333",
            "title": "older trailed commit",
            "author_name": "Dev One",
            "message": "older trailed commit\n\nCo-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>"
        }),
    ];
    let (authors, tools, sample) = ai_usage_details(&commits);
    assert_eq!(authors, vec![("Dev One".to_string(), 2)]);
    assert_eq!(tools, vec!["Claude Opus 4.7".to_string()]);
    // Commits arrive newest-first, so the sample is the first trailed one
    assert_eq!(
        sample,
        Some(("aaaa1111".to_string(), "newest trailed commit".to_string()))
    );
}

#[test]
fn test_ai_who_format() {
    let m = RepoMarkers {
        ai_authors: vec![("Dev One".to_string(), 15), ("Dev Two".to_string(), 2)],
        ai_tools: vec!["Claude Opus 4.7".to_string()],
        ..empty()
    };
    assert_eq!(m.ai_who(), "Dev One (15), Dev Two (2) · Claude Opus 4.7");
    assert_eq!(empty().ai_who(), "");
}

#[test]
fn test_top_author_suffix() {
    let m = RepoMarkers {
        ai_authors: vec![("Dev One".to_string(), 15)],
        ..empty()
    };
    assert_eq!(top_author_suffix(&m), " (Dev One)");
    assert_eq!(top_author_suffix(&empty()), "");
}

#[test]
fn test_truncate_chars() {
    assert_eq!(truncate_chars("short", 10), "short");
    assert_eq!(truncate_chars("abcdefghij", 5), "abcde…");
}

#[test]
fn test_level_0_commits_only() {
    // Commits without markers don't make a repo "adopting" by themselves
    let m = RepoMarkers {
        total_commits: 50,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 0);
}

/// A committed MCP config; the credential value is assembled at runtime.
fn mcp_config(section: &str, key: &str, value: &str) -> String {
    serde_json::json!({"mcpServers": {"tracker": {"command": "x", section: {key: value}}}})
        .to_string()
}

#[test]
fn inline_mcp_credentials_are_flagged_and_references_are_not() {
    let literal = ["fixture", "-credential-", "0042"].concat();
    assert!(mcp_json_inline_secret(&mcp_config(
        "env",
        "API_TOKEN",
        &literal
    )));
    assert!(mcp_json_inline_secret(&mcp_config(
        "headers",
        "Authorization",
        &format!("Bearer {literal}")
    )));
    // References and harmless settings pass.
    assert!(!mcp_json_inline_secret(&mcp_config(
        "env",
        "API_TOKEN",
        "${API_TOKEN}"
    )));
    assert!(!mcp_json_inline_secret(&mcp_config(
        "env",
        "API_TOKEN",
        "$API_TOKEN"
    )));
    assert!(!mcp_json_inline_secret(&mcp_config(
        "headers",
        "Authorization",
        "Bearer ${TOKEN}"
    )));
    assert!(!mcp_json_inline_secret(&mcp_config(
        "env",
        "BASE_URL",
        "https://tracker.example.com"
    )));
    assert!(
        !mcp_json_inline_secret(&mcp_config("env", "API_KEY", "short")),
        "too short to be a credential"
    );
    assert!(!mcp_json_inline_secret("not json"));
    assert!(!mcp_json_inline_secret("{}"));
}

#[test]
fn practice_checks_score_applicable_repos_only() {
    let scan = rich_scan();
    let checks = practice_checks(&scan.active);
    let get = |name: &str| {
        checks
            .iter()
            .find(|c| c.practice == name)
            .unwrap_or_else(|| panic!("{name} missing"))
    };
    // Only core/worker has a known line count, and it is 260 lines.
    let length = get("CLAUDE.md within 200 lines");
    assert_eq!((length.passing, length.applicable), (0, 1));
    assert_eq!(length.failing, vec!["acme/core/worker".to_string()]);
    // Two repos have a CLAUDE.md; only core/api has skills.
    let skills = get("Procedures in skills");
    assert_eq!((skills.passing, skills.applicable), (1, 2));
    // core/api commits commands/agents; core/worker has agents too.
    let shared = get("Team setup committed to the repo");
    assert_eq!((shared.passing, shared.applicable), (2, 2));
    // core/api and web/site have .mcp.json; only web/site carries a credential.
    let secret = get("No credential in committed .mcp.json");
    assert_eq!((secret.passing, secret.applicable), (1, 2));
    assert_eq!(secret.failing, vec!["acme/web/site".to_string()]);
    // With no CLAUDE.md anywhere, the CLAUDE.md checks are left out, not scored 0/0.
    let bare: Vec<RepoResult> = scan
        .active
        .into_iter()
        .filter(|r| !r.markers.claude_md)
        .collect();
    assert!(
        practice_checks(&bare)
            .iter()
            .all(|c| !c.practice.starts_with("CLAUDE.md"))
    );
}

#[test]
fn claude_md_length_is_judged_in_lines_with_a_byte_fallback() {
    let at = |lines: usize, size: u64| RepoMarkers {
        claude_md: true,
        claude_md_lines: lines,
        claude_md_size: size,
        ..empty()
    };
    assert!(
        !has_flag(&quality_flags(&at(200, 9000)), "bloated CLAUDE.md"),
        "200 lines is within guidance"
    );
    assert!(has_flag(
        &quality_flags(&at(201, 9000)),
        "bloated CLAUDE.md"
    ));
    assert!(
        !has_flag(&quality_flags(&at(150, 20_000)), "bloated CLAUDE.md"),
        "long lines, few of them: fine"
    );
    assert!(
        has_flag(&quality_flags(&at(0, 15_001)), "bloated CLAUDE.md"),
        "unread content falls back to bytes"
    );
    assert!(!has_flag(
        &quality_flags(&at(0, 15_000)),
        "bloated CLAUDE.md"
    ));
    assert_eq!(claude_md_extent(&at(240, 9000)), "240 lines");
    assert_eq!(claude_md_extent(&at(0, 20_480)), "20KB");
}

#[test]
fn test_level_1_only_claude_md() {
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 1000,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 1);
}

#[test]
fn test_level_1_other_config_markers() {
    assert_eq!(
        adoption_level(&RepoMarkers {
            agents_md: true,
            ..empty()
        }),
        1
    );
    assert_eq!(
        adoption_level(&RepoMarkers {
            cursor: true,
            ..empty()
        }),
        1
    );
}

#[test]
fn test_level_2_claude_md_plus_adr() {
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 1000,
        adr_count: 3,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 2);
}

mod more;
