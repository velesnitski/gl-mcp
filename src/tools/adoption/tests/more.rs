#[allow(unused_imports)]
use super::*;

#[test]
fn test_level_2_claude_md_plus_commands() {
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 1000,
        commands: true,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 2);
}

#[test]
fn test_level_2_agents_without_ai_commits() {
    let m = RepoMarkers {
        agents_count: 4,
        total_commits: 30,
        ai_commits: 0,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 2);
}

#[test]
fn test_level_3_full_agentic_workflow() {
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 2000,
        agents_count: 6,
        skills_count: 9,
        total_commits: 50,
        ai_commits: 17, // 34% >= 10%
        ..empty()
    };
    assert_eq!(adoption_level(&m), 3);
}

#[test]
fn test_level_3_via_recent_task_commits() {
    // Real-world case: agents in use, attribution disabled/squash-stripped —
    // live .tasks activity is the usage evidence.
    let m = RepoMarkers {
        agents_count: 2,
        tasks_dir: true,
        tasks_recent_commits: 2,
        total_commits: 30,
        ai_commits: 0,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 3);
    assert!(!fl(&m, "setup unused"));
    assert!(fl(&m, "no attribution"));
}

#[test]
fn test_level_2_tasks_dir_without_recent_commits() {
    // A stale .tasks dir is a marker, not active usage
    let m = RepoMarkers {
        agents_count: 2,
        skills_count: 1,
        tasks_dir: true,
        tasks_recent_commits: 0,
        total_commits: 0,
        ai_commits: 0,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 2);
    assert!(fl(&m, "setup unused"));
}

#[test]
fn test_level_3_agents_with_ai_pct_no_skills() {
    // Skills are a marker, not a gate: agents + measurable usage = scaling
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 2_000,
        agents_count: 3,
        skills_count: 0,
        total_commits: 50,
        ai_commits: 10, // 20% >= 10%
        ai_commits_default: 10,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 3);
    assert!(quality_flags(&m).is_empty());
}

#[test]
fn test_flag_setup_unused() {
    let m = RepoMarkers {
        agents_count: 3,
        total_commits: 40,
        ai_commits: 0,
        tasks_recent_commits: 0,
        claude_recent_commits: 0,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 2);
    assert!(fl(&m, "setup unused"));
}

#[test]
fn test_no_setup_unused_when_claude_dir_active() {
    // Recent .claude commits mean the setup is being maintained, not abandoned
    let m = RepoMarkers {
        agents_count: 3,
        total_commits: 40,
        ai_commits: 0,
        claude_recent_commits: 4,
        ..empty()
    };
    assert!(!fl(&m, "setup unused"));
    assert!(fl(&m, "no attribution"));
    // .claude activity alone is not usage evidence — stays L2
    assert_eq!(adoption_level(&m), 2);
}

#[test]
fn test_no_attribution_not_flagged_when_ai_commits_present() {
    let m = RepoMarkers {
        agents_count: 2,
        tasks_recent_commits: 5,
        total_commits: 40,
        ai_commits: 8, // 20%
        ai_commits_default: 8,
        ..empty()
    };
    assert!(!fl(&m, "no attribution"));
    assert_eq!(adoption_level(&m), 3);
}

#[test]
fn test_flag_usage_without_config() {
    let m = RepoMarkers {
        claude_md: false,
        total_commits: 100,
        ai_commits: 15, // 15% > 10%
        ..empty()
    };
    assert!(fl(&m, "usage w/o config"));
    // Has AI commits but no config markers — still L0 by marker rules
    assert_eq!(adoption_level(&m), 0);
}

#[test]
fn test_flag_stub_claude_md() {
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 50,
        ..empty()
    };
    assert!(fl(&m, "stub CLAUDE.md"));
}

#[test]
fn test_flag_bloated_claude_md() {
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 22_000,
        ..empty()
    };
    assert!(fl(&m, "bloated CLAUDE.md"));
}

#[test]
fn test_healthy_claude_md_no_flags() {
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 3_000,
        total_commits: 20,
        ai_commits: 5,
        ai_commits_default: 5,
        ..empty()
    };
    assert!(quality_flags(&m).is_empty());
}

#[test]
fn test_ai_pct() {
    let m = RepoMarkers {
        total_commits: 50,
        ai_commits: 17,
        ..empty()
    };
    assert!((m.ai_pct() - 34.0).abs() < 0.01);
    assert_eq!(empty().ai_pct(), 0.0);
}

#[test]
fn test_team_of() {
    assert_eq!(team_of("my-org/wordpress/site-repo"), "wordpress");
    assert_eq!(team_of("group/repo"), "(root)");
    assert_eq!(team_of("a/b/c/d"), "b");
}

// ── v2 signals ──────────────────────────────────────────────────────────

#[test]
fn test_flag_squash_hidden_usage() {
    // Trailers on feature branches but none on default = squash strips them
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 1_000,
        total_commits: 50,
        ai_commits: 5,
        ai_commits_default: 0,
        ..empty()
    };
    assert!(fl(&m, "squash-hidden usage"));

    let ok = RepoMarkers {
        ai_commits_default: 5,
        ..m
    };
    assert!(!fl(&ok, "squash-hidden usage"));
}

#[test]
fn test_in_flight_branch_only() {
    // No markers at all — only an AI-named feature branch
    let m = RepoMarkers {
        branch_hits: vec!["feature/claude-import".into()],
        total_commits: 12,
        ..empty()
    };
    assert_eq!(adoption_level(&m), 0);
    assert_eq!(trajectory(&m), "↑");
    assert!(fl(&m, "in-flight (branch: feature/claude-import)"));

    // With a marker present, the repo is no longer "in-flight only"
    let with_marker = RepoMarkers {
        claude_md: true,
        claude_md_size: 1_000,
        branch_hits: vec!["feature/claude-import".into()],
        ..empty()
    };
    assert!(
        !quality_flags(&with_marker)
            .iter()
            .any(|f| f.starts_with("in-flight"))
    );
}

#[test]
fn test_level_3_via_ai_mr_descriptions() {
    // Squash drops trailers, but MR descriptions survive — usage evidence
    let m = RepoMarkers {
        agents_count: 2,
        total_commits: 40,
        ai_commits: 0,
        ai_mr_count: 2,
        total_mr_count: 10,
        ..empty()
    };
    assert!(has_active_usage(&m));
    assert_eq!(adoption_level(&m), 3);
    assert!(!fl(&m, "setup unused"));
}

#[test]
fn test_flag_stale_config() {
    // Precomputed during scan: last touch before window AND >= 30 commits
    let stale = RepoMarkers {
        claude_md: true,
        claude_md_size: 1_000,
        claude_md_last_touch: Some("2025-01-15T10:00:00Z".into()),
        claude_md_stale: true,
        total_commits: 45,
        ..empty()
    };
    assert!(fl(&stale, "stale config (30+ commits behind)"));

    let fresh = RepoMarkers {
        claude_md_stale: false,
        ..stale
    };
    assert!(!fl(&fresh, "stale config (30+ commits behind)"));
}

#[test]
fn test_trajectory_up_via_maintenance() {
    // Markers + recent .claude or docs/adr commits = actively building
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 1_000,
        claude_recent_commits: 3,
        ..empty()
    };
    assert_eq!(trajectory(&m), "↑");

    let adr = RepoMarkers {
        claude_md: true,
        claude_md_size: 1_000,
        adr_count: 4,
        adr_recent_commits: 2,
        claude_recent_commits: 0,
        ..empty()
    };
    assert_eq!(trajectory(&adr), "↑");
}

#[test]
fn test_trajectory_up_wins_over_down() {
    // Decaying usage but a live AI branch → still "↑" (building beats decaying)
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 1_000,
        branch_hits: vec!["agentic-refactor".into()],
        total_commits: 30,
        ai_commits: 0,
        ..empty()
    };
    assert_eq!(trajectory(&m), "↑");
}

#[test]
fn test_trajectory_steady() {
    // Markers + active usage, no config churn = steady
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 1_000,
        total_commits: 50,
        ai_commits: 20,
        ai_commits_default: 20,
        ..empty()
    };
    assert_eq!(trajectory(&m), "→");
}

#[test]
fn test_trajectory_decaying() {
    // Markers but no usage and no maintenance = decaying
    let m = RepoMarkers {
        claude_md: true,
        claude_md_size: 1_000,
        total_commits: 30,
        ai_commits: 0,
        ..empty()
    };
    assert_eq!(trajectory(&m), "↓");
}

#[test]
fn test_trajectory_empty_for_no_signals() {
    assert_eq!(trajectory(&empty()), "");
    // Commits alone are not a signal
    let m = RepoMarkers {
        total_commits: 80,
        ..empty()
    };
    assert_eq!(trajectory(&m), "");
}

#[test]
fn test_ai_branch_regex() {
    assert!(is_ai_branch("feature/claude-import"));
    assert!(is_ai_branch("COPILOT-fixes"));
    assert!(is_ai_branch("llm-experiments"));
    assert!(is_ai_branch("agentic-refactor"));
    assert!(is_ai_branch("agent/task-42"));
    assert!(is_ai_branch("ai-assist"));
    assert!(is_ai_branch("ai_review"));
    assert!(!is_ai_branch("main"));
    assert!(!is_ai_branch("fix/email-validation")); // "ai" inside a word, no -/_
    assert!(!is_ai_branch("release/2.0"));
    // Browser user-agent branches are NOT AI work (real-world false positive)
    assert!(!is_ai_branch(
        "Feature/x-775-script-loading-rocket/UserAgent"
    ));
    assert!(!is_ai_branch("fix/user-agent-parsing"));
    assert!(!is_ai_branch("feature/user_agents-table"));
    assert!(!is_ai_branch("marketing/agency-page"));
    // But a genuine agent branch alongside the word still matches
    assert!(is_ai_branch("user-agent-and-claude-agents"));
}

// ── HTML report helpers ──────────────────────────────────────────────────

#[test]
fn test_attribution_rate() {
    // Trailer-visible usage
    let visible = RepoMarkers {
        claude_md: true,
        total_commits: 50,
        ai_commits: 10, // 20% — active usage AND trailer-visible
        ..empty()
    };
    // Active usage via .tasks, but zero trailers — invisible to attribution
    let hidden = RepoMarkers {
        agents_count: 2,
        tasks_dir: true,
        tasks_recent_commits: 3,
        total_commits: 40,
        ai_commits: 0,
        ..empty()
    };
    // Adopting (markers) but no usage at all — excluded from the denominator
    let no_usage = RepoMarkers {
        claude_md: true,
        claude_md_size: 1_000,
        total_commits: 30,
        ..empty()
    };

    let rate = attribution_rate(&[&visible, &hidden, &no_usage]).unwrap();
    assert!((rate - 50.0).abs() < 0.01); // 1 of 2 usage repos is trailer-visible

    // All visible → 100%
    assert!((attribution_rate(&[&visible]).unwrap() - 100.0).abs() < 0.01);
    // No usage evidence anywhere → None (nothing to attribute)
    assert!(attribution_rate(&[&no_usage]).is_none());
    assert!(attribution_rate(&[]).is_none());
}

// ── Dormant repo visibility ──────────────────────────────────────────────

fn dr(path: &str, last: &str) -> DormantRepo {
    DormantRepo {
        path: path.into(),
        team: team_of(path),
        last_activity: last.into(),
        web_url: String::new(),
    }
}

#[test]
fn test_link_helper() {
    // Empty URL → plain text passthrough (no anchor)
    assert_eq!(link("", "my-org/repo"), "my-org/repo");
    // URL is escaped; text is passed through as-is (pre-escaped by callers)
    assert_eq!(
        link("https://gitlab.example.com/my-org/repo?a=1&b=2", "repo"),
        "<a href=\"https://gitlab.example.com/my-org/repo?a=1&amp;b=2\">repo</a>"
    );
}

#[test]
fn test_dormant_team_mapping() {
    // Same team_of() mapping as active repos
    assert_eq!(dr("my-org/backend/old-api", "2025-06-01").team, "backend");
    assert_eq!(dr("my-org/legacy-site", "2024-11-20").team, "(root)");

    let dormant = vec![
        dr("my-org/backend/old-api", "2025-06-01"),
        dr("my-org/legacy-site", "2024-11-20"),
        dr("my-org/mobile/abandoned-app", "2025-01-03"),
        dr("my-org/backend/dead-cron", "2025-02-10"),
    ];
    let by_team = dormant_by_team(&dormant);
    assert_eq!(by_team.get("backend"), Some(&2));
    assert_eq!(by_team.get("mobile"), Some(&1));
    assert_eq!(by_team.get("(root)"), Some(&1));
    assert!(dormant_by_team(&[]).is_empty());
}

#[test]
fn test_sorted_dormant_oldest_first() {
    let dormant = vec![
        dr("my-org/backend/old-api", "2025-06-01"),
        dr("my-org/legacy-site", "2024-11-20"),
        dr("my-org/backend/dead-cron", ""), // unknown date sorts last
        dr("my-org/mobile/abandoned-app", "2025-01-03"),
    ];
    let order: Vec<&str> = sorted_dormant(&dormant)
        .iter()
        .map(|d| d.path.as_str())
        .collect();
    assert_eq!(
        order,
        vec![
            "my-org/legacy-site",
            "my-org/mobile/abandoned-app",
            "my-org/backend/old-api",
            "my-org/backend/dead-cron",
        ]
    );
}
