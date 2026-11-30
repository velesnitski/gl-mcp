//! adoption: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

pub(crate) fn render_practice_checks_md(checks: &[PracticeCheck], group_path: &str) -> Vec<String> {
    if checks.is_empty() {
        return Vec::new();
    }
    let mut out = vec![
        "### Practice checks".to_string(),
        String::new(),
        "| Practice | Repos following it | Repos to fix | Why |".to_string(),
        "|----------|--------------------|--------------|-----|".to_string(),
    ];
    for c in checks {
        let fix = if c.failing.is_empty() {
            "–".to_string()
        } else {
            some_repos(&c.failing, group_path)
        };
        out.push(format!(
            "| {} | {}/{} | {fix} | {} |",
            c.practice, c.passing, c.applicable, c.why
        ));
    }
    out.push(String::new());
    out.push(format!("_Source: {PRACTICE_SOURCE}_"));
    out.push(String::new());
    out
}

pub(crate) fn render_practice_checks_html(
    checks: &[PracticeCheck],
    group_path: &str,
    esc: impl Fn(&str) -> String,
) -> String {
    if checks.is_empty() {
        return String::new();
    }
    let mut s = String::from(
        "<h2 id=\"practices\">Practice checks</h2>\n<table>\n<tr><th>Practice</th><th>Following</th><th>Repos to fix</th><th>Why</th></tr>\n",
    );
    for c in checks {
        let class = if c.passing == c.applicable { "g" } else { "y" };
        let fix = if c.failing.is_empty() {
            "&ndash;".to_string()
        } else {
            esc(&some_repos(&c.failing, group_path))
        };
        let _ = writeln!(
            s,
            "<tr><td><b>{}</b></td><td class=\"{class}\">{}/{}</td><td>{fix}</td><td>{}</td></tr>",
            esc(c.practice),
            c.passing,
            c.applicable,
            esc(c.why)
        );
    }
    let _ = writeln!(
        s,
        "</table>\n<p class=\"sub\">Source: {}</p>",
        esc(PRACTICE_SOURCE)
    );
    s
}

/// Render the benchmark as markdown lines (for `get_ai_adoption`).
pub(crate) fn render_benchmark_md(b: &Benchmark) -> Vec<String> {
    let mut out = vec![
        "### Industry Benchmark".to_string(),
        String::new(),
        format!(
            "**Maturity: {}** (developer adoption {:.0}%) \u{b7} **Config coverage: {}** ({}/{} active repos, {:.0}%) \u{b7} **Depth: {}**",
            b.tier, b.dev_pct, b.cov_band, b.configured_active, b.active_count, b.cov_pct, b.depth
        ),
        String::new(),
        format!("_{BENCH_BANDS}_"),
        String::new(),
    ];
    if !b.suggestions.is_empty() {
        out.push("**To advance:**".to_string());
        for (i, s) in b.suggestions.iter().enumerate() {
            out.push(format!("{}. {s}", i + 1));
        }
        out.push(String::new());
    }
    out.push(
        "_Benchmarks & practices: [Claude Code best practices](https://www.anthropic.com/engineering/claude-code-best-practices) \u{b7} [AGENTS.md](https://agents.md/) \u{b7} [12-Factor Agents](https://github.com/humanlayer/12-factor-agents) \u{b7} [Pragmatic Engineer: AI tooling survey](https://newsletter.pragmaticengineer.com/p/ai-tooling-2026) \u{b7} [DORA 2025: State of AI-assisted development](https://dora.dev/dora-report-2025/)._"
            .to_string(),
    );
    out.push(String::new());
    out
}

/// Render the benchmark as an HTML fragment (for the emailed report). Takes
/// an html-escaper so it matches the report's escaping of dynamic text.
pub(crate) fn render_benchmark_html(b: &Benchmark, esc: impl Fn(&str) -> String) -> String {
    let cls = tier_css_class(b.tier);
    let mut s = String::new();
    s.push_str("<h2 id=\"benchmark\">Industry Benchmark</h2>\n");
    s.push_str("<div class=\"bench\">\n");
    let _ = write!(
        s,
        "  <div class=\"bench-tier {cls}\">{}</div>\n  <div class=\"bench-line\">Developer adoption <b>{:.0}%</b> &middot; Config coverage <b>{}</b> ({}/{} repos, {:.0}%) &middot; Depth <b>{}</b></div>\n",
        b.tier,
        b.dev_pct,
        b.cov_band,
        b.configured_active,
        b.active_count,
        b.cov_pct,
        esc(b.depth)
    );
    if !b.suggestions.is_empty() {
        s.push_str(
            "  <div class=\"bench-adv\">To advance:</div>\n  <ol class=\"bench-adv-list\">\n",
        );
        for sug in &b.suggestions {
            let _ = writeln!(s, "    <li>{}</li>", esc(sug));
        }
        s.push_str("  </ol>\n");
    }
    let _ = writeln!(s, "  <div class=\"bench-note\">{}</div>", esc(BENCH_BANDS));
    s.push_str(
        "  <div class=\"bench-note\">Benchmarks &amp; practices: <a href=\"https://www.anthropic.com/engineering/claude-code-best-practices\">Claude Code best practices</a> &middot; <a href=\"https://agents.md/\">AGENTS.md</a> &middot; <a href=\"https://github.com/humanlayer/12-factor-agents\">12-Factor Agents</a> &middot; <a href=\"https://newsletter.pragmaticengineer.com/p/ai-tooling-2026\">Pragmatic Engineer: AI tooling survey</a> &middot; <a href=\"https://dora.dev/dora-report-2025/\">DORA 2025: State of AI-assisted development</a></div>\n",
    );
    s.push_str("</div>\n");
    s
}

pub(super) fn md_ai_spend(results: &[RepoResult], group_path: &str) -> Vec<String> {
    let repos = spend_sorted(results);
    if repos.is_empty() {
        return Vec::new();
    }
    let total: f64 = repos.iter().map(|r| r.markers.ai_spend_cost).sum();
    let commits: usize = repos.iter().map(|r| r.markers.ai_spend_commits).sum();
    let mut out = vec![
        String::new(),
        format!("### AI Spend — ${total:.2} over {commits} stamped commits"),
        String::new(),
        "| Repo | Stamped commits | USD | per commit | Output | Cache read |".to_string(),
        "|------|-----------------|-----|------------|--------|------------|".to_string(),
    ];
    for r in repos {
        let m = &r.markers;
        out.push(format!(
            "| {} | {} | {:.2} | {:.2} | {} | {} |",
            short_path(&r.path, group_path),
            m.ai_spend_commits,
            m.ai_spend_cost,
            m.ai_spend_cost / m.ai_spend_commits as f64,
            spend_tokens(m.ai_spend_output),
            spend_tokens(m.ai_spend_cache_read),
        ));
    }
    out.push(String::new());
    out.push(format!("_{SPEND_NOTE}_"));
    out
}

pub(super) fn html_ai_spend(results: &[RepoResult], group_path: &str) -> String {
    let repos = spend_sorted(results);
    if repos.is_empty() {
        return String::new();
    }
    let total: f64 = repos.iter().map(|r| r.markers.ai_spend_cost).sum();
    let commits: usize = repos.iter().map(|r| r.markers.ai_spend_commits).sum();
    let mut html = format!(
        "<h2 id=\"ai-spend\">AI Spend — ${total:.2} over {commits} stamped commits</h2>\n<table>\n<tr><th>Repo</th><th>Stamped commits</th><th>USD</th><th>per commit</th><th>Output</th><th>Cache read</th></tr>\n"
    );
    for r in repos {
        let m = &r.markers;
        let _ = writeln!(
            html,
            "<tr><td><b>{}</b></td><td>{}</td><td>{:.2}</td><td>{:.2}</td><td>{}</td><td>{}</td></tr>",
            link(&r.web_url, &esc(short_path(&r.path, group_path))),
            m.ai_spend_commits,
            m.ai_spend_cost,
            m.ai_spend_cost / m.ai_spend_commits as f64,
            spend_tokens(m.ai_spend_output),
            spend_tokens(m.ai_spend_cache_read),
        );
    }
    let _ = writeln!(
        html,
        "</table>\n<p class=\"sub\">{}</p>",
        esc(&SPEND_NOTE.replace('`', ""))
    );
    html
}

/// AI-adoption report for a scanned group — team roll-up, adopting repos, benchmark.
///
/// Pure: data in, report out — split from the async tool so the logic is
/// verified on plain values instead of through the network call that feeds it.
///
/// The scan is the single source of truth for the group, window and dormancy
/// threshold; passing them alongside it allowed the two to disagree.
pub(crate) fn render_ai_adoption(summary_only: bool, scan: AdoptionScan) -> String {
    let AdoptionScan {
        group,
        days,
        dormant_days,
        active: results,
        dormant: dormant_repos,
    } = scan;
    let group_path = group.as_str();
    if results.is_empty() {
        if dormant_repos.is_empty() {
            return format!(
                "No projects found for '{group_path}' — not a group with projects, and not a project path."
            );
        }
        return format!(
            "Group '{group_path}': all {} repos dormant (no activity in {dormant_days}d). Nothing to scan.",
            dormant_repos.len()
        );
    }

    let dormant = dormant_repos.len();
    let active_count = results.len();

    let mut roll = rollup(&results);
    let (org_dev_pct, org_share_pct) = (roll.org_dev_pct, roll.org_share_pct);

    // Step 5: output
    if summary_only {
        let team_parts: Vec<String> = roll
            .teams
            .iter()
            .map(|(name, s)| {
                format!(
                    "{name}: {}/{} active · {} configured (best L{})",
                    s.ai_active, s.repos, s.adopting, s.best_level
                )
            })
            .collect();
        let in_flight_part = if roll.in_flight.is_empty() {
            String::new()
        } else {
            format!(" | {} in-flight", roll.in_flight.len())
        };
        return format!(
            "{group_path}: {active_count} repos scanned, {dormant} dormant. devs {}/{} ({org_dev_pct:.0}%) · AI share {org_share_pct:.0}%. {}{in_flight_part}",
            roll.org_ai_devs,
            roll.org_all_devs,
            team_parts.join(" | ")
        );
    }

    // Fold dormant repos into the team table (after summary_only, which only
    // reports active teams). Teams with ONLY dormant repos still get a row.
    roll.fold_dormant(&dormant_repos);
    let Rollup {
        in_flight,
        invisible,
        teams,
        org_ai_devs,
        org_all_devs,
        org_ai_commits,
        org_total_commits,
        ..
    } = roll;

    let mut out = vec![
        format!(
            "## AI Adoption: {group_path} (last {days}d, {active_count} active repos, {dormant} dormant skipped)"
        ),
        String::new(),
        // Industry-standard headlines: people-based adoption rate (distinct
        // non-bot devs with ≥1 AI-trailed commit / distinct committers) and
        // commit-weighted AI share. Both are telemetry lower bounds.
        format!(
            "**Developer adoption: {}/{} devs ({org_dev_pct:.0}%) · AI commit share: {org_share_pct:.0}% ({org_ai_commits}/{org_total_commits} commits)**",
            org_ai_devs, org_all_devs
        ),
        String::new(),
    ];

    // ── Industry benchmark: maturity tier + config coverage + depth +
    // gap-driven advice. Computed once (compute_benchmark) and rendered by
    // both output paths so the HTML report can't silently lack it (ADR 042).
    out.extend(render_benchmark_md(&compute_benchmark(
        &results,
        org_dev_pct,
        org_ai_devs,
        org_all_devs,
    )));
    out.extend(render_practice_checks_md(
        &practice_checks(&results),
        group_path,
    ));

    out.extend(md_team_table(&teams));
    out.extend(md_adopting(&results, group_path));
    out.extend(md_ai_spend(&results, group_path));
    out.extend(md_in_flight(&in_flight, group_path));
    out.extend(md_invisible(&invisible, group_path));
    out.extend(md_quality_flags(&results, days));
    out.extend(md_recommendations(&teams, &results, in_flight.len()));
    out.extend(md_dormant(&dormant_repos, group_path, dormant_days));
    out.extend(md_how_to_read());
    out.join("\n")
}

/// Per-team table.
pub(super) fn md_team_table(teams: &BTreeMap<String, TeamStats>) -> Vec<String> {
    let mut out = vec![
        "### By Team".to_string(),
        String::new(),
        "| Team | Repos | Active | Configured | Best level | Devs (AI/all) | AI commits % (avg of configured) | Dormant |".to_string(),
        "|------|-------|--------|-----------|-----------|---------------|----------------------------------|---------|".to_string(),
    ];

    for (name, s) in teams {
        let avg_pct = if s.adopting_ai_pcts.is_empty() {
            "–".to_string()
        } else {
            format!(
                "{:.0}%",
                s.adopting_ai_pcts.iter().sum::<f64>() / s.adopting_ai_pcts.len() as f64
            )
        };
        out.push(format!(
            "| {name} | {} | {} | {} | L{} | {}/{} | {avg_pct} | {} |",
            s.repos,
            s.ai_active,
            s.adopting,
            s.best_level,
            s.ai_devs.len(),
            s.all_devs.len(),
            s.dormant
        ));
    }
    out
}

/// Adopting repos, top 25.
pub(super) fn md_adopting(results: &[RepoResult], group_path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let adopting = adopting_sorted(results);

    out.push(String::new());
    out.push("### Adopting Repos".to_string());
    out.push(String::new());

    if adopting.is_empty() {
        out.push("No repos with AI adoption markers found.".to_string());
    } else {
        out.push("| Repo | Level | Traj | Markers | AI commits | Flags |".to_string());
        out.push("|------|-------|------|---------|-----------|-------|".to_string());

        let shown = adopting.len().min(25);
        for r in adopting.iter().take(25) {
            let m = &r.markers;
            let mut ai_str = if m.total_commits == 0 {
                "0%".to_string()
            } else {
                format!("{:.0}% ({}/{})", m.ai_pct(), m.ai_commits, m.total_commits)
            };
            if m.ai_mr_count > 0 {
                // Squash-proof signal: AI markers in MR descriptions
                let _ = write!(ai_str, " +{} MRs", m.ai_mr_count);
            }
            if m.tasks_recent_commits > 0 {
                // Agent activity visible even when attribution is missing
                let _ = write!(ai_str, " +{} task commits", m.tasks_recent_commits);
            }
            let flags = quality_flags(m);
            let flags_str = if flags.is_empty() {
                "–".to_string()
            } else {
                flags.join(", ")
            };
            let short_path = short_path(&r.path, group_path);
            out.push(format!(
                "| {short_path} | L{} | {} | {} | {ai_str} | {flags_str} |",
                r.level(),
                trajectory(m),
                r.marker_list()
            ));
        }
        if adopting.len() > shown {
            out.push(format!(
                "\n*Showing top {shown} of {} adopting repos.*",
                adopting.len()
            ));
        }
    }
    out
}

/// AI work on feature branches before any config lands.
pub(super) fn md_in_flight(in_flight: &[&RepoResult], group_path: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !in_flight.is_empty() {
        out.push(String::new());
        out.push("### In-flight (branch signals only)".to_string());
        out.push(String::new());
        out.push("| Repo | Branch | Last activity |".to_string());
        out.push("|------|--------|---------------|".to_string());
        for r in in_flight {
            let short_path = short_path(&r.path, group_path);
            let branch = r
                .markers
                .branch_hits
                .first()
                .map(String::as_str)
                .unwrap_or("?");
            let last = if r.last_activity.is_empty() {
                "–"
            } else {
                &r.last_activity
            };
            out.push(format!("| {short_path} | {branch} | {last} |"));
        }
    }
    out
}

/// Heavy AI users with zero config.
pub(super) fn md_invisible(invisible: &[&RepoResult], group_path: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !invisible.is_empty() {
        out.push(String::new());
        out.push("### Invisible usage (no config)".to_string());
        out.push(String::new());
        out.push("Devs adopted Claude on their own — the repo gives it no context. Cheapest win: add a CLAUDE.md.".to_string());
        out.push(String::new());
        out.push("| Repo | AI commits | Who | Attribution |".to_string());
        out.push("|------|-----------|-----|-------------|".to_string());
        for r in invisible {
            let short_path = short_path(&r.path, group_path);
            let m = &r.markers;
            let attribution = if m.ai_commits_default == 0 {
                "squash-hidden (branches only)"
            } else {
                "visible on default"
            };
            let who = m.ai_who();
            let who = if who.is_empty() { "–" } else { &who };
            out.push(format!(
                "| {short_path} | {:.0}% ({}/{}) | {who} | {attribution} |",
                m.ai_pct(),
                m.ai_commits,
                m.total_commits
            ));
        }
    }
    out
}

/// One line per quality flag.
pub(super) fn md_quality_flags(results: &[RepoResult], days: u32) -> Vec<String> {
    let mut out = Vec::new();
    let mut flag_lines: Vec<String> = Vec::new();
    for r in results {
        let m = &r.markers;
        for flag in quality_flags(m) {
            match flag.as_str() {
                "bloated CLAUDE.md" => flag_lines.push(format!(
                    "- {}: bloated CLAUDE.md ({}) — keep it under {CLAUDE_MD_MAX_LINES} lines: what the repo is and its gotchas; move procedures into skills",
                    r.path,
                    claude_md_extent(m)
                )),
                "secret in .mcp.json" => flag_lines.push(format!(
                    "- {}: credential committed in .mcp.json — reference an environment variable (`${{VAR}}`) instead; the file is shared and travels to cloud sessions",
                    r.path
                )),
                "stub CLAUDE.md" => flag_lines.push(format!(
                    "- {}: stub CLAUDE.md ({}B) — add real project context",
                    r.path, m.claude_md_size
                )),
                "setup unused" => flag_lines.push(format!(
                    "- {}: setup unused — .claude/agents present, 0 AI commits in {days}d",
                    r.path
                )),
                "no attribution" => flag_lines.push(format!(
                    "- {}: no attribution — {} .tasks / {} .claude commits in {days}d but 0 AI-trailed commits — enable Co-Authored-By attribution for measurable adoption",
                    r.path, m.tasks_recent_commits, m.claude_recent_commits
                )),
                "unreviewed AI changes" => flag_lines.push(format!(
                    "- {}: unreviewed AI changes — {} of {} AI-marked MRs merged without a reviewer or by their author; review the intent of AI changes",
                    r.path, m.ai_mr_unreviewed, m.ai_mr_merged
                )),
                "usage w/o config" => flag_lines.push(format!(
                    "- {}: usage w/o config — {:.0}% AI commits{} but no CLAUDE.md (add one)",
                    r.path,
                    m.ai_pct(),
                    top_author_suffix(m)
                )),
                "squash-hidden usage" => flag_lines.push(format!(
                    "- {}: squash-hidden usage — {} AI-trailed commits{} on feature branches, 0 on default — squash strips attribution at merge",
                    r.path, m.ai_commits, top_author_suffix(m)
                )),
                "stale config (30+ commits behind)" => flag_lines.push(format!(
                    "- {}: stale config — CLAUDE.md last touched {} but {}+ commits since — refresh it",
                    r.path,
                    m.claude_md_last_touch
                        .as_deref()
                        .map(|t| t.get(..10).unwrap_or(t))
                        .unwrap_or("?"),
                    m.total_commits
                )),
                f if f.starts_with("in-flight") => flag_lines.push(format!(
                    "- {}: {f} — AI work on feature branches, no config on default yet",
                    r.path
                )),
                _ => {}
            }
        }
    }
    if !flag_lines.is_empty() {
        out.push(String::new());
        out.push("### Quality Flags".to_string());
        out.extend(flag_lines);
    }
    out
}

/// Recommendations.
pub(super) fn md_recommendations(
    teams: &BTreeMap<String, TeamStats>,
    results: &[RepoResult],
    in_flight: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut recs: Vec<String> = Vec::new();
    // A committed credential outranks every adoption suggestion.
    let secret_count = flag_count(results, "secret in .mcp.json");
    if secret_count > 0 {
        recs.push(format!(
            "- {secret_count} repo(s) commit a credential in .mcp.json — rotate it and switch to an environment reference"
        ));
    }
    for (name, s) in teams {
        if s.adopting == 0 && s.repos > 0 {
            let pilot = pilot_candidate(results, name).map_or("?", |r| r.path.as_str());
            recs.push(format!(
                "- {name} team: 0 adoption across {} active repos — pilot candidate: {pilot}",
                s.repos
            ));
        }
    }
    let unreviewed = flag_count(results, "unreviewed AI changes");
    if unreviewed > 0 {
        recs.push(format!(
            "- {unreviewed} repo(s) merge AI-marked MRs without review — require a reviewer other than the author"
        ));
    }
    let no_config_count = flag_count(results, "usage w/o config");
    if no_config_count > 0 {
        recs.push(format!(
            "- {no_config_count} repos have AI commits but no CLAUDE.md — quick win: add one"
        ));
    }
    let no_attribution_count = flag_count(results, "no attribution");
    if no_attribution_count > 0 {
        recs.push(format!(
            "- {no_attribution_count} repos show agent activity without commit attribution — standardize Co-Authored-By trailers to measure adoption"
        ));
    }
    let squash_hidden_count = flag_count(results, "squash-hidden usage");
    if squash_hidden_count > 0 {
        recs.push(format!(
            "- {squash_hidden_count} repos lose attribution at merge — check squash settings or rely on MR descriptions"
        ));
    }
    if in_flight > 0 {
        recs.push(format!(
            "- {in_flight} repos have AI work on feature branches — adoption pipeline"
        ));
    }
    if !recs.is_empty() {
        out.push(String::new());
        out.push("### Recommendations".to_string());
        out.extend(recs);
    }
    out
}

/// Dormant repos: archive candidates, oldest first.
pub(super) fn md_dormant(
    dormant: &[DormantRepo],
    group_path: &str,
    dormant_days: u32,
) -> Vec<String> {
    let mut out = Vec::new();
    if !dormant.is_empty() {
        let sorted = sorted_dormant(dormant);
        out.push(String::new());
        out.push("### Dormant repos (archive candidates)".to_string());
        out.push(String::new());
        out.push(format!(
            "Inactive {dormant_days}+ days and not archived — consider archiving to reduce noise."
        ));
        out.push(String::new());
        out.push("| Repo | Team | Last activity |".to_string());
        out.push("|------|------|---------------|".to_string());
        let shown = sorted.len().min(20);
        for d in sorted.iter().take(20) {
            let short_path = short_path(&d.path, group_path);
            let last = if d.last_activity.is_empty() {
                "–"
            } else {
                &d.last_activity
            };
            out.push(format!("| {short_path} | {} | {last} |", d.team));
        }
        if sorted.len() > shown {
            out.push(format!("\n*+{} more dormant repos.*", sorted.len() - shown));
        }
    }
    out
}

/// Reading-the-report caveats.
pub(super) fn md_how_to_read() -> Vec<String> {
    // Reading-the-report caveats: the three axes are distinct, and the numbers are
    // a lower bound. Stated so a reader never mistakes "configured" for "used" or
    // treats the commit share as total AI usage.
    let mut out = vec![String::new(), "### How to read this".to_string()];
    out.push(
        "- **Config, usage, and visibility are three separate axes.** A repo can be fully \
         configured yet unused (setup present, 0 AI commits — flagged), or heavily used with no \
         config (invisible-usage section). Don't read \"has `.claude/`\" as \"adopting\"."
            .to_string(),
    );
    out.push(
        "- **The commit share is a lower bound.** Squash-merge strips Co-Authored-By trailers \
         (flagged as squash-hidden), teams disable attribution, and local-only tooling \
         (a dev's own `.codebase-memory/`, hooks, or commands that are never committed) is \
         invisible to any repo scan. Real usage is ≥ what's shown."
            .to_string(),
    );
    out.push(
        "- **Tool-agnostic.** Markers cover Claude (`.claude/` incl. agents, skills, commands, \
         output-styles, plugins; `CLAUDE.md`), plus Cursor, Copilot, Aider, Windsurf, Continue, \
         Cline, JetBrains Junie, Gemini, Kilo Code, Roo Code, opencode, OpenHands (`AGENTS.md`, \
         `.mcp.json`), agent-memory infra (`.codebase-memory/`, `memory-bank/`, `.serena/`), hooks, \
         and `llms.txt` — so a non-Claude repo isn't misreported as \"no AI\". A commit counts as \
         AI-assisted only when a `Co-authored-by` trailer names an AI tool (by its email domain, or \
         by name where the name can't be a person's). Known gap: only **root** `CLAUDE.md` is \
         detected, so nested per-directory memory in a monorepo is undercounted."
            .to_string(),
    );
    out.push(
        "- **What a repository scan cannot see.** Prompts and their content, chat or IDE use that \
         never reaches a commit, and per-person usage outside git. Endpoint tools (browser or \
         desktop sensors) see those; this report sees what landed in the code."
            .to_string(),
    );
    out
}

/// Printable HTML AI-adoption report for a scanned group.
///
/// Pure: data in, report out — split from the async tool so the logic is
/// verified on plain values instead of through the network call that feeds it.
pub(crate) fn render_ai_adoption_html(scan: AdoptionScan) -> String {
    // The scan carries its own identity — single source of truth from here on.
    let group_path = scan.group.as_str();
    let days = scan.days;
    let dormant_days = scan.dormant_days;

    if scan.active.is_empty() {
        if scan.dormant_count() == 0 {
            return format!(
                "No projects found for '{group_path}' — not a group with projects, and not a project path."
            );
        }
        return format!(
            "Group '{group_path}': all {} repos dormant (no activity in {dormant_days}d). Nothing to scan.",
            scan.dormant_count()
        );
    }

    let results = &scan.active;
    let active_count = results.len();
    let dormant = scan.dormant_count();
    let date_str = chrono::Utc::now().format("%A, %d %B %Y").to_string();

    // ── Aggregates ──

    let mut level_counts = [0usize; 4];
    for r in results {
        level_counts[r.level() as usize] += 1;
    }
    let mut roll = rollup(results);
    roll.fold_dormant(&scan.dormant);
    let Rollup {
        in_flight,
        invisible,
        teams,
        org_ai_devs,
        org_all_devs,
        org_dev_pct,
        org_share_pct,
        org_ai_commits,
        org_total_commits,
    } = roll;
    let adopting_count = level_counts[1] + level_counts[2] + level_counts[3];
    // AI-active = config markers OR any usage evidence (trailed commits on any
    // branch incl. squash-hidden, .tasks activity, AI-marked MRs). The usage
    // axis the marker-based "Adopting (L1+)" figure misses.
    let ai_active_count = results.iter().filter(|r| r.markers.is_active()).count();

    let adopting_markers: Vec<&RepoMarkers> = results
        .iter()
        .filter(|r| r.level() >= 1)
        .map(|r| &r.markers)
        .collect();
    let attr_rate = attribution_rate(&adopting_markers);
    let attr_str = attr_rate
        .map(|p| format!("{p:.0}%"))
        .unwrap_or_else(|| "&ndash;".to_string());

    // ── HTML head + summary cards ──

    let group_esc = esc(group_path);
    let adopting_pct = adopting_count as f64 / active_count as f64 * 100.0;
    let ai_active_pct = ai_active_count as f64 / active_count as f64 * 100.0;

    // "N dormant skipped" links to the dormant details only when that section
    // renders (non-empty); same string is reused in the Active Repos card.
    let dormant_skipped = if dormant > 0 {
        anchor("#dormant", &format!("{dormant} dormant skipped"))
    } else {
        format!("{dormant} dormant skipped")
    };
    // The In-flight section only renders when non-empty — don't link to a
    // missing anchor. The other card targets (by-team, adopting, methodology)
    // always render.
    let in_flight_card = if in_flight.is_empty() {
        in_flight.len().to_string()
    } else {
        anchor("#in-flight", &in_flight.len().to_string())
    };

    let mut html = format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>AI Adoption Report — {group_esc} — {date_str}</title>
<style>
{ADOPTION_CSS}{PRINT_CSS}
{ADOPTION_PRINT_CSS}</style>
</head>
<body>
{EXPORT_BUTTON}
<script>
function openTarget(){{var el=document.getElementById(location.hash.slice(1));while(el){{if(el.tagName==='DETAILS'){{el.open=true;break}}el=el.parentElement}}}}
window.addEventListener('hashchange',openTarget);openTarget();
</script>

<h1>AI Adoption Report — {group_esc}</h1>
<div class="sub">Last {days} days &middot; {date_str} &middot; {active_count} active repos scanned, {dormant_skipped}</div>

<!-- Summary Cards -->
<div class="grid">
  <div class="card"><div class="card-t">Developer Adoption</div><div class="card-v g"><a href="#by-team">{org_dev_pct:.0}%</a></div><div class="card-s">{org_ai_dev_count}/{org_all_dev_count} devs with AI-assisted commits</div></div>
  <div class="card"><div class="card-t">AI Commit Share</div><div class="card-v g"><a href="#methodology">{org_share_pct:.0}%</a></div><div class="card-s">{org_ai_commits}/{org_total_commits} commits carry AI trailers</div></div>
  <div class="card"><div class="card-t">Active Repos</div><div class="card-v b"><a href="#by-team">{active_count}</a></div><div class="card-s">{dormant_skipped}</div></div>
  <div class="card"><div class="card-t">AI-Active</div><div class="card-v g"><a href="#by-team">{ai_active_count}</a></div><div class="card-s">{ai_active_pct:.0}% of active &middot; config or usage evidence</div></div>
  <div class="card"><div class="card-t">Configured (L1+)</div><div class="card-v b"><a href="#adopting">{adopting_count}</a></div><div class="card-s">{adopting_pct:.0}% of active &middot; marker-based</div></div>
  <div class="card"><div class="card-t">In-flight</div><div class="card-v y">{in_flight_card}</div><div class="card-s">branch signals only</div></div>
  <div class="card"><div class="card-t">Scaling (L3)</div><div class="card-v g"><a href="#adopting">{l3}</a></div><div class="card-s">agents + active usage</div></div>
  <div class="card"><div class="card-t">Attribution Rate</div><div class="card-v{attr_class}"><a href="#methodology">{attr_str}</a></div><div class="card-s">usage visible via commit trailers</div></div>
</div>
"##,
        org_ai_dev_count = org_ai_devs,
        org_all_dev_count = org_all_devs,
        l3 = level_counts[3],
        attr_class = match attr_rate {
            Some(p) if p < 50.0 => " y",
            Some(_) => " g",
            None => "",
        },
    );

    // ── Industry Benchmark ──
    // Same verdict the markdown path renders, from the same compute_benchmark
    // (ADR 042). Placed right after the headline cards, before the funnel.
    html.push_str(&render_benchmark_html(
        &compute_benchmark(results, org_dev_pct, org_ai_devs, org_all_devs),
        esc,
    ));
    html.push_str(&render_practice_checks_html(
        &practice_checks(results),
        group_path,
        esc,
    ));

    html.push_str(&html_funnel(level_counts, in_flight.len(), active_count));
    html.push_str(&html_team_table(
        &teams,
        instance_origin(&scan).as_deref(),
        group_path,
    ));
    html.push_str(&html_adopting(results, group_path));
    html.push_str(&html_ai_spend(results, group_path));
    html.push_str(&html_in_flight(&in_flight, group_path));
    html.push_str(&html_invisible(&invisible, group_path));
    html.push_str(&html_quality_flags(results, days));
    html.push_str(&html_recommendations(&teams, results, in_flight.len()));
    html.push_str(&html_dormant(&scan.dormant, group_path, dormant_days));
    html.push_str(&html_methodology(days, dormant_days));
    let _ = write!(
        html,
        "\n<footer>gl-mcp v{} &middot; {date_str}</footer>\n\n</body>\n</html>",
        env!("CARGO_PKG_VERSION"),
    );
    html
}

/// Level funnel. In-flight repos are L0 by level — split out of the L0 bucket so
/// the rows are disjoint.
pub(super) fn html_funnel(
    level_counts: [usize; 4],
    in_flight: usize,
    active_count: usize,
) -> String {
    let l0_plain = level_counts[0] - in_flight;
    let mut html = String::from("<h2>Adoption Levels</h2>\n");
    let funnel = [
        ("L3 Scaling", level_counts[3], "#3fb950", "#adopting"),
        ("L2 Practicing", level_counts[2], "#58a6ff", "#adopting"),
        ("L1 Exploring", level_counts[1], "#d29922", "#adopting"),
        ("In-flight", in_flight, "#8b949e", "#in-flight"),
        ("L0 None", l0_plain, "#f85149", "#by-team"),
    ];
    let max_count = funnel
        .iter()
        .map(|(_, c, _, _)| *c)
        .max()
        .unwrap_or(1)
        .max(1);
    let bar_max = 300usize;
    for (label, count, color, target) in funnel {
        let width = count * bar_max / max_count;
        let pct = count as f64 / active_count as f64 * 100.0;
        let count_text = format!("{count} ({pct:.0}%)");
        // Empty rows have no evidence to jump to — leave them unlinked.
        let count_html = if count > 0 {
            anchor(target, &count_text)
        } else {
            count_text
        };
        let _ = writeln!(
            html,
            "<div style=\"margin:6px 0;display:flex;align-items:center;gap:10px\"><span style=\"width:110px;font-weight:700;color:{color}\">{label}</span><span class=\"bar\" style=\"width:{width}px;background:{color}\"></span><span style=\"color:#8b949e;font-size:13px\">{count_html}</span></div>"
        );
    }
    html
}

/// Per-team table.
pub(super) fn html_team_table(
    teams: &BTreeMap<String, TeamStats>,
    origin: Option<&str>,
    group_path: &str,
) -> String {
    let mut html = String::from(
        "<h2 id=\"by-team\">By Team</h2>\n<table>\n<tr><th>Team</th><th>Repos</th><th>Devs (AI/all)</th><th>AI-Active</th><th>Configured</th><th>Best Level</th><th>Trajectory</th><th>AI-visible Usage</th><th>Dormant</th></tr>\n",
    );
    for (name, s) in teams {
        let team_url = match origin {
            Some(o) if name != "(root)" => format!("{o}/{group_path}/{name}"),
            _ => String::new(),
        };
        let level_class = match s.best_level {
            3 => "g",
            2 => "b",
            1 => "y",
            _ => "r",
        };
        let mut traj_parts: Vec<String> = Vec::new();
        if s.up > 0 {
            traj_parts.push(format!("<span class=\"g\">{}&uarr;</span>", s.up));
        }
        if s.steady > 0 {
            traj_parts.push(format!("<span class=\"gr\">{}&rarr;</span>", s.steady));
        }
        if s.down > 0 {
            traj_parts.push(format!("<span class=\"r\">{}&darr;</span>", s.down));
        }
        let traj_str = if traj_parts.is_empty() {
            "&ndash;".to_string()
        } else {
            traj_parts.join(" ")
        };
        let avg_pct = if s.adopting_ai_pcts.is_empty() {
            "&ndash;".to_string()
        } else {
            format!(
                "{:.0}%",
                s.adopting_ai_pcts.iter().sum::<f64>() / s.adopting_ai_pcts.len() as f64
            )
        };
        // Non-zero counts jump to their evidence section; zeros stay plain.
        let adopting_cell = if s.adopting > 0 {
            anchor("#adopting", &s.adopting.to_string())
        } else {
            s.adopting.to_string()
        };
        // AI-active exceeding configured = usage-without-config repos; highlight
        // the gap in green (real adoption the config number misses).
        let ai_active_cell = if s.ai_active > s.adopting {
            format!("<span class=\"g\"><b>{}</b></span>", s.ai_active)
        } else {
            s.ai_active.to_string()
        };
        let dormant_cell = if s.dormant > 0 {
            anchor("#dormant", &s.dormant.to_string())
        } else {
            s.dormant.to_string()
        };
        // People-based rate per team; green when every active committer has
        // AI-assisted work in the window.
        let devs_cell = if s.all_devs.is_empty() {
            "&ndash;".to_string()
        } else if s.ai_devs.len() == s.all_devs.len() {
            format!(
                "<span class=\"g\"><b>{}/{}</b></span>",
                s.ai_devs.len(),
                s.all_devs.len()
            )
        } else {
            format!("{}/{}", s.ai_devs.len(), s.all_devs.len())
        };
        let _ = writeln!(
            html,
            "<tr><td><b>{}</b></td><td>{}</td><td>{devs_cell}</td><td>{ai_active_cell}</td><td>{adopting_cell}</td><td class=\"{level_class}\"><b>L{}</b></td><td>{traj_str}</td><td>{avg_pct}</td><td>{dormant_cell}</td></tr>",
            link(&team_url, &esc(name)),
            s.repos,
            s.best_level,
        );
    }
    html.push_str("</table>\n");
    html
}
