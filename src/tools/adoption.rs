//! AI-assisted development adoption scanner.
//!
//! Scans a GitLab group's repos for AI tooling markers (CLAUDE.md, .claude/agents,
//! skills, MCP configs, ADR practice, AI co-authored commits) and produces a
//! per-team adoption scorecard with levels L0-L3 and quality flags.

use crate::client::GitLabClient;
use crate::error::{Result, ResultExt};
use crate::tools::reports::{EXPORT_BUTTON, PRINT_CSS, htmlescape as esc};
use futures::future::join_all;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::LazyLock;

/// Default for `dormant_days`: repos with no activity in this many days are
/// skipped as dormant.
pub const DORMANT_DAYS: u32 = 180;

/// Branch names that signal in-flight AI work (feature branches created by/for agents).
static AI_BRANCH_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)(claude|copilot|llm|agentic|agent|ai[-_])").unwrap());

/// "agent" matches that are NOT about AI: browser user agents, agency, etc.
static AI_BRANCH_EXCLUDE_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)(user[-_ ]?agents?|agency|agenda)").unwrap());

/// True when a branch name looks AI-related.
pub(crate) fn is_ai_branch(name: &str) -> bool {
    // Strip known false-positive phrases first so the remainder is judged on its own.
    let cleaned = AI_BRANCH_EXCLUDE_RE.replace_all(name, "");
    AI_BRANCH_RE.is_match(&cleaned)
}

/// Markers detected for a single repository.
#[derive(Debug, Default)]
pub(crate) struct RepoMarkers {
    pub claude_md: bool,
    pub claude_md_size: u64,
    pub agents_count: usize,
    pub skills_count: usize,
    pub commands: bool,
    pub shared_settings: bool,
    pub hooks: bool,
    pub mcp_json: bool,
    pub agents_md: bool,
    pub cursor: bool,
    /// Committed **agent-memory infra**: a code-graph index (`.codebase-memory/`),
    /// a Cline-style `memory-bank/`, or Serena's `.serena/`. Persistent AI memory
    /// across sessions — a power-user signal.
    pub codebase_memory: bool,
    /// `.claude/output-styles/` — customized Claude Code output styles.
    pub output_styles: bool,
    /// `.claude/plugins/` — Claude Code plugins.
    pub plugins: bool,
    /// `llms.txt` / `llms-full.txt` — the emerging LLM-readable-repo standard.
    pub llms_txt: bool,
    /// Non-Claude AI-assistant configs found in the repo (copilot, aider,
    /// continue, windsurf, …). Capped, deduped. Makes the scan tool-agnostic so a
    /// Copilot- or Aider-only repo isn't reported as "no AI".
    pub other_ai: Vec<String>,
    pub tasks_dir: bool,
    pub adr_count: usize,
    /// AI-trailed commits across ALL branches in the scan window.
    pub ai_commits: usize,
    /// All commits across ALL branches in the scan window.
    pub total_commits: usize,
    /// AI-trailed commits on the default branch only (squash/merge can strip trailers).
    pub ai_commits_default: usize,
    /// Commits touching `.tasks/` in the scan window — agent activity even without attribution.
    pub tasks_recent_commits: usize,
    /// Commits touching `.claude/` in the scan window.
    pub claude_recent_commits: usize,
    /// AI-related branch names found (capped at 3).
    pub branch_hits: Vec<String>,
    /// MRs in the window whose description carries AI markers (survives squash).
    pub ai_mr_count: usize,
    pub total_mr_count: usize,
    /// Commits touching `docs/adr` in the scan window.
    pub adr_recent_commits: usize,
    /// ISO date of the last commit touching CLAUDE.md (any time, not window-bound).
    pub claude_md_last_touch: Option<String>,
    /// CLAUDE.md last touched before the scan window started AND >= 30 commits since (lower bound).
    pub claude_md_stale: bool,
    /// Top authors of AI-trailed commits: (name, count) sorted by count desc, cap 3.
    pub ai_authors: Vec<(String, usize)>,
    /// Distinct AI tool names parsed from Co-Authored-By trailers, cap 3.
    pub ai_tools: Vec<String>,
    /// Most recent AI-trailed commit as (short_sha, subject) — linkable evidence.
    pub ai_sample: Option<(String, String)>,
    /// Distinct non-bot authors of AI-trailed commits in the window (uncapped —
    /// feeds the people-based developer-adoption rate).
    pub ai_author_set: Vec<String>,
    /// Distinct non-bot authors of ANY commit in the window (the denominator
    /// for the developer-adoption rate).
    pub all_author_set: Vec<String>,
    /// Commits in the window stamped with an `AI-Cost:` trailer (ai-spend /
    /// claude-token-trailers convention), and what they add up to.
    pub ai_spend_commits: usize,
    pub ai_spend_cost: f64,
    pub ai_spend_output: u64,
    pub ai_spend_cache_read: u64,
    /// AI-marked MRs merged in the window.
    pub ai_mr_merged: usize,
    /// Of those, merged with no reviewer or by their own author.
    pub ai_mr_unreviewed: usize,
    /// Lines in the root CLAUDE.md; 0 when its content could not be read.
    pub claude_md_lines: usize,
    /// A committed `.mcp.json` holds a credential-shaped literal instead of an
    /// environment reference.
    pub mcp_json_inline_secret: bool,
}

impl RepoMarkers {
    /// "Name (n), Name2 (n) · Tool" — who drives the AI usage and with what.
    /// Empty string when no trailed commits.
    pub(crate) fn ai_who(&self) -> String {
        if self.ai_authors.is_empty() {
            return String::new();
        }
        let authors = self
            .ai_authors
            .iter()
            .map(|(name, n)| format!("{name} ({n})"))
            .collect::<Vec<_>>()
            .join(", ");
        if self.ai_tools.is_empty() {
            authors
        } else {
            format!("{authors} · {}", self.ai_tools.join(", "))
        }
    }

    pub(crate) fn ai_pct(&self) -> f64 {
        if self.total_commits == 0 {
            0.0
        } else {
            self.ai_commits as f64 / self.total_commits as f64 * 100.0
        }
    }

    fn has_any_marker(&self) -> bool {
        self.claude_md
            || self.agents_md
            || self.cursor
            || self.mcp_json
            || self.agents_count > 0
            || self.skills_count > 0
            || self.commands
            || self.shared_settings
            || self.hooks
            || self.tasks_dir
            || self.codebase_memory
            || self.output_styles
            || self.plugins
            || self.llms_txt
            || !self.other_ai.is_empty()
    }

    /// Any usage evidence, regardless of the 10% threshold used for the L3
    /// "Scaling" level: an AI-trailed commit on ANY branch (so squash-hidden
    /// feature-branch commits count), `.tasks/` activity, or an AI-marked MR.
    pub(crate) fn has_usage_evidence(&self) -> bool {
        self.ai_commits > 0 || self.tasks_recent_commits > 0 || self.ai_mr_count > 0
    }

    /// Active for the adoption roll-up: configured OR has usage evidence. Config
    /// presence and actual usage are separate axes; a repo is active if either
    /// holds, so a repo with AI-trailed commits but no CLAUDE.md still counts.
    pub(crate) fn is_active(&self) -> bool {
        self.has_any_marker() || self.has_usage_evidence()
    }
}

/// Active usage = measurable AI commit share OR recent commits touching `.tasks/`
/// OR MRs with AI markers in the description. Teams often disable Co-Authored-By
/// attribution (or squash strips it), so task-state files and MR descriptions are
/// first-class usage evidence.
pub(crate) fn has_active_usage(m: &RepoMarkers) -> bool {
    m.ai_pct() >= 10.0 || m.tasks_recent_commits > 0 || m.ai_mr_count > 0
}

/// Adoption trajectory for a repo:
/// - "↑" actively building: AI feature branches in flight, or markers with recent
///   `.claude/` or `docs/adr` maintenance
/// - "↓" decaying: markers present but no usage and no maintenance
/// - "→" steady: markers present, in use
/// - ""  no signals at all
pub(crate) fn trajectory(m: &RepoMarkers) -> &'static str {
    let has_markers = m.has_any_marker();
    if !has_markers && m.branch_hits.is_empty() {
        return "";
    }
    if !m.branch_hits.is_empty()
        || (has_markers && (m.claude_recent_commits > 0 || m.adr_recent_commits > 0))
    {
        return "↑";
    }
    if has_markers
        && !has_active_usage(m)
        && m.claude_recent_commits == 0
        && m.tasks_recent_commits == 0
    {
        return "↓";
    }
    "→"
}

/// Org-level maturity tier from the developer-adoption rate (%). Directional
/// reference bands, not a cited statistic; the tier is a floor (squash-hidden and
/// local-only usage sit above the measured rate).
pub(crate) fn maturity_tier(dev_pct: f64) -> &'static str {
    match dev_pct {
        p if p >= 75.0 => "Leading",
        p if p >= 50.0 => "Advanced",
        p if p >= 30.0 => "Mainstream",
        p if p >= 15.0 => "Emerging",
        _ => "Nascent",
    }
}

/// Config-coverage band from the share of active repos that are configured (%).
pub(crate) fn coverage_band(cov_pct: f64) -> &'static str {
    if cov_pct >= 60.0 {
        "standardized"
    } else if cov_pct >= 25.0 {
        "partial"
    } else {
        "ad-hoc"
    }
}

/// The industry-benchmark verdict: maturity tier + config coverage + depth,
/// plus gap-driven advice. Computed once and rendered by BOTH the markdown
/// (`get_ai_adoption`) and HTML (`generate_ai_adoption_report`) paths — the
/// HTML path silently lacking this whole section was exactly a two-copies
/// drift bug (ADR 042). One source of truth, thin per-format renderers.
pub(crate) struct Benchmark {
    pub tier: &'static str,
    pub cov_band: &'static str,
    pub depth: &'static str,
    pub configured_active: usize,
    pub active_count: usize,
    pub cov_pct: f64,
    pub dev_pct: f64,
    /// Top-3 gap-driven suggestions, plain prose (each renderer adds its own
    /// emphasis). Empty when nothing actionable applies.
    pub suggestions: Vec<String>,
}

/// Build the benchmark from scan results + org-level people metrics. Pure.
pub(crate) fn compute_benchmark(
    results: &[RepoResult],
    org_dev_pct: f64,
    org_ai_dev_count: usize,
    org_all_dev_count: usize,
) -> Benchmark {
    let active_count = results.len();
    let configured_active = results
        .iter()
        .filter(|r| r.markers.has_any_marker())
        .count();
    let cov_pct = if active_count > 0 {
        configured_active as f64 / active_count as f64 * 100.0
    } else {
        0.0
    };
    let has_agents = results.iter().any(|r| r.markers.agents_count > 0);
    let has_memory = results.iter().any(|r| r.markers.codebase_memory);
    let max_level = results.iter().map(|r| r.level()).max().unwrap_or(0);
    let depth = if has_agents {
        "agentic (subagents in use)"
    } else if has_memory {
        "memory-backed"
    } else if max_level >= 2 {
        "structured"
    } else if max_level >= 1 {
        "exploratory"
    } else {
        "none"
    };

    // Gap-driven suggestions, top 3 by leverage — selection logic lives here
    // so both output formats agree on what to recommend.
    let mut suggestions: Vec<String> = Vec::new();
    let invisible = results
        .iter()
        .filter(|r| !r.markers.has_any_marker() && r.markers.has_usage_evidence())
        .count();
    if invisible > 0 {
        suggestions.push(format!(
            "{invisible} repo(s) have AI usage but no config — add a short CLAUDE.md: what the repo is for and its gotchas, not a generic template. Cheapest tier win, and it makes the usage visible."
        ));
    }
    let squash_hidden = results.iter().any(|r| {
        quality_flags(&r.markers)
            .iter()
            .any(|f| f.contains("squash-hidden"))
    });
    if squash_hidden {
        suggestions.push(
            "Attribution is lost at merge (squash-hidden usage) — disable trailer-stripping squash or standardize on MR-description attribution, so the dashboard stops under-reading real usage."
                .to_string(),
        );
    }
    let next = if org_dev_pct < 15.0 {
        Some((15.0, "Emerging"))
    } else if org_dev_pct < 30.0 {
        Some((30.0, "Mainstream"))
    } else if org_dev_pct < 50.0 {
        Some((50.0, "Advanced"))
    } else if org_dev_pct < 75.0 {
        Some((75.0, "Leading"))
    } else {
        None
    };
    if let Some((thr, name)) = next {
        let target = (thr / 100.0 * org_all_dev_count as f64).ceil() as usize;
        let need = target.saturating_sub(org_ai_dev_count);
        if need > 0 {
            suggestions.push(format!(
                "Activate {need} more developer(s) with AI to reach the {name} band ({thr:.0}%)."
            ));
        }
    }
    if cov_pct < 60.0 && configured_active > 0 && suggestions.len() < 3 {
        suggestions.push(format!(
            "Config coverage is {cov_pct:.0}% — make an AI config part of repo scaffolding to reach standardized (≥60%)."
        ));
    }
    suggestions.truncate(3);

    Benchmark {
        tier: maturity_tier(org_dev_pct),
        cov_band: coverage_band(cov_pct),
        depth,
        configured_active,
        active_count,
        cov_pct,
        dev_pct: org_dev_pct,
        suggestions,
    }
}

/// Reference-band caption shared by both renderers (kept identical so the
/// framing can't diverge between formats).
const BENCH_BANDS: &str = "Reference bands (directional, not a cited statistic): Nascent <15% \u{b7} Emerging 15\u{2013}29% \u{b7} Mainstream 30\u{2013}49% \u{b7} Advanced 50\u{2013}74% \u{b7} Leading \u{2265}75% developer adoption. The grade is a floor \u{2014} squash-hidden and local-only usage sit above it.";

/// Colour class (matches the report CSS: g/b/y/r) for a maturity tier.
fn tier_css_class(tier: &str) -> &'static str {
    match tier {
        "Leading" | "Advanced" => "g",
        "Mainstream" => "b",
        "Emerging" => "y",
        _ => "r",
    }
}

/// One org-level practice check: how many applicable repos follow it, and which don't.
pub(crate) struct PracticeCheck {
    pub practice: &'static str,
    pub why: &'static str,
    pub passing: usize,
    pub applicable: usize,
    /// Repos that miss it, most recently active first (results keep API order).
    pub failing: Vec<String>,
}

/// Where the practice checks come from — stated in both renderings.
const PRACTICE_SOURCE: &str = "Anthropic's Claude Code guidance (claude.dev, 2026: context engineering for Claude 5 models, what a task costs, Claude Code in the cloud).";

/// Score the configured repos against published Claude Code practices.
///
/// Only practices a repository scan can verify are listed; a check with no applicable
/// repo is left out rather than shown as a perfect score.
pub(crate) fn practice_checks(results: &[RepoResult]) -> Vec<PracticeCheck> {
    let check = |practice,
                 why,
                 applies: &dyn Fn(&RepoMarkers) -> bool,
                 passes: &dyn Fn(&RepoMarkers) -> bool| {
        let applicable: Vec<&RepoResult> = results.iter().filter(|r| applies(&r.markers)).collect();
        let failing: Vec<String> = applicable
            .iter()
            .filter(|r| !passes(&r.markers))
            .map(|r| r.path.clone())
            .collect();
        PracticeCheck {
            practice,
            why,
            passing: applicable.len() - failing.len(),
            applicable: applicable.len(),
            failing,
        }
    };
    let has_claude_md = |m: &RepoMarkers| m.claude_md;
    vec![
        check(
            "CLAUDE.md within 200 lines",
            "It loads on every request; procedures belong in skills.",
            &|m| m.claude_md && m.claude_md_lines > 0,
            &|m| m.claude_md_lines <= CLAUDE_MD_MAX_LINES,
        ),
        check(
            "CLAUDE.md says what the repo is",
            "A stub gives no context; the useful part is purpose and gotchas.",
            &has_claude_md,
            &|m| m.claude_md_size >= 200,
        ),
        check(
            "AI changes reviewed by someone else",
            "Reviewing the intent of an AI change is the human check that remains.",
            &|m| m.ai_mr_merged > 0,
            &|m| m.ai_mr_unreviewed == 0,
        ),
        check(
            "Procedures in skills",
            "Skills load only when needed instead of on every request.",
            &has_claude_md,
            &|m| m.skills_count > 0,
        ),
        check(
            "Team setup committed to the repo",
            "Personal ~/.claude config reaches neither teammates nor cloud sessions.",
            &has_claude_md,
            &|m| m.skills_count > 0 || m.commands || m.agents_count > 0 || m.mcp_json,
        ),
        check(
            "No credential in committed .mcp.json",
            "The file is shared with every clone and travels to cloud sessions.",
            &|m| m.mcp_json,
            &|m| !m.mcp_json_inline_secret,
        ),
    ]
    .into_iter()
    .filter(|c| c.applicable > 0)
    .collect()
}

/// Up to five repo paths, then "+N more".
fn some_repos(paths: &[String], group_path: &str) -> String {
    let mut shown: Vec<&str> = paths
        .iter()
        .take(5)
        .map(|p| {
            p.strip_prefix(group_path)
                .and_then(|s| s.strip_prefix('/'))
                .unwrap_or(p)
        })
        .collect();
    let more = paths.len().saturating_sub(5);
    let more_text = format!("+{more} more");
    if more > 0 {
        shown.push(&more_text);
    }
    shown.join(", ")
}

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

/// Compute the adoption level (0-3) for a repo from its markers.
///
/// - L0 None: no markers at all
/// - L1 Exploring: any config marker (CLAUDE.md / AGENTS.md / cursorrules / mcp.json)
/// - L2 Practicing: CLAUDE.md + one of commands/settings/mcp/adr/hooks — OR agents with no AI commits
/// - L3 Scaling: agents + active usage (ai_pct >= 10 OR recent .tasks commits) — agentic workflow in use
pub(crate) fn adoption_level(m: &RepoMarkers) -> u8 {
    if m.agents_count > 0 && has_active_usage(m) {
        return 3;
    }
    let practicing = m.claude_md
        && (m.commands || m.shared_settings || m.mcp_json || m.adr_count > 0 || m.hooks);
    if practicing || (m.agents_count > 0 && m.ai_commits == 0) {
        return 2;
    }
    if m.has_any_marker() {
        return 1;
    }
    0
}

/// "Keep it under 200 lines" — Anthropic's guidance on CLAUDE.md, which loads on
/// every request.
pub(crate) const CLAUDE_MD_MAX_LINES: usize = 200;

/// True when a `.mcp.json` carries a literal credential in a server's `env` or
/// `headers`, rather than a `${VAR}` reference.
///
/// The file is committed: it is shared with every clone and travels into cloud
/// sessions, so a literal there is a published secret. Only presence is reported,
/// never the value.
pub(crate) fn mcp_json_inline_secret(text: &str) -> bool {
    const SECRETISH: &[&str] = &[
        "TOKEN",
        "KEY",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "AUTH",
        "CREDENTIAL",
        "COOKIE",
    ];
    let Ok(doc) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    let Some(servers) = doc["mcpServers"].as_object() else {
        return false;
    };
    servers.values().any(|server| {
        ["env", "headers"].iter().any(|section| {
            server[*section].as_object().is_some_and(|vars| {
                vars.iter().any(|(k, v)| {
                    let Some(value) = v.as_str().map(str::trim) else {
                        return false;
                    };
                    // `${VAR}`, `$VAR`, or a scheme followed by a reference.
                    let referenced = value.is_empty()
                        || value
                            .split_whitespace()
                            .last()
                            .is_some_and(|t| t.starts_with('$'));
                    let key = k.to_ascii_uppercase();
                    !referenced && value.len() >= 8 && SECRETISH.iter().any(|m| key.contains(m))
                })
            })
        })
    })
}

/// Quality flags for a repo: anti-patterns and easy wins.
pub(crate) fn quality_flags(m: &RepoMarkers) -> Vec<String> {
    let mut flags: Vec<String> = Vec::new();
    if m.claude_md && m.claude_md_size < 200 {
        flags.push("stub CLAUDE.md".into());
    }
    // Procedures belong in skills or nested CLAUDE.md files, loaded when needed.
    // Bytes are the fallback when the content could not be read.
    let too_long = if m.claude_md_lines > 0 {
        m.claude_md_lines > CLAUDE_MD_MAX_LINES
    } else {
        m.claude_md_size > 15000
    };
    if m.claude_md && too_long {
        flags.push("bloated CLAUDE.md".into());
    }
    if m.ai_mr_unreviewed > 0 {
        flags.push("unreviewed AI changes".into());
    }
    if m.mcp_json_inline_secret {
        flags.push("secret in .mcp.json".into());
    }
    if m.agents_count > 0
        && m.ai_commits == 0
        && m.tasks_recent_commits == 0
        && m.claude_recent_commits == 0
        && m.ai_mr_count == 0
    {
        flags.push("setup unused".into());
    }
    if (m.tasks_recent_commits > 0 || m.claude_recent_commits > 0) && m.ai_commits == 0 {
        // Workflow is active but commits carry no Co-Authored-By trailer.
        flags.push("no attribution".into());
    }
    if m.ai_pct() > 10.0 && !m.claude_md {
        flags.push("usage w/o config".into());
    }
    if m.ai_commits > 0 && m.ai_commits_default == 0 {
        // Trailers exist on feature branches but merge/squash strips them from default.
        flags.push("squash-hidden usage".into());
    }
    if !m.has_any_marker() && !m.branch_hits.is_empty() {
        // No config landed yet, but AI work is happening on feature branches.
        flags.push(format!("in-flight (branch: {})", m.branch_hits[0]));
    }
    if m.claude_md && m.claude_md_stale {
        flags.push("stale config (30+ commits behind)".into());
    }
    flags
}

/// "240 lines" when the content was read, else the byte size.
fn claude_md_extent(m: &RepoMarkers) -> String {
    if m.claude_md_lines > 0 {
        format!("{} lines", m.claude_md_lines)
    } else {
        format!("{}KB", m.claude_md_size / 1024)
    }
}

/// True if `flags` contains `flag` (exact match).
fn has_flag(flags: &[String], flag: &str) -> bool {
    flags.iter().any(|f| f == flag)
}

/// " (Top Author)" for flag detail lines, or "" when authors are unknown.
fn top_author_suffix(m: &RepoMarkers) -> String {
    m.ai_authors
        .first()
        .map(|(name, _)| format!(" ({name})"))
        .unwrap_or_default()
}

/// Scan result for one repository.
pub(crate) struct RepoResult {
    pub path: String,
    pub team: String,
    /// ISO date of last project activity (for the In-flight section).
    pub last_activity: String,
    /// Browser URL of the project (from the listing; empty when missing).
    pub web_url: String,
    /// Default branch (from the listing; "main" fallback).
    pub default_branch: String,
    pub markers: RepoMarkers,
}

impl RepoResult {
    pub(crate) fn level(&self) -> u8 {
        adoption_level(&self.markers)
    }

    /// Compact marker list for the table, e.g. "CLAUDE.md, agents(6), skills(9), tasks".
    pub(crate) fn marker_list(&self) -> String {
        let m = &self.markers;
        let mut parts: Vec<String> = Vec::new();
        if m.claude_md {
            parts.push("CLAUDE.md".into());
        }
        if m.agents_md {
            parts.push("AGENTS.md".into());
        }
        if m.agents_count > 0 {
            parts.push(format!("agents({})", m.agents_count));
        }
        if m.skills_count > 0 {
            parts.push(format!("skills({})", m.skills_count));
        }
        if m.commands {
            parts.push("commands".into());
        }
        if m.shared_settings {
            parts.push("settings".into());
        }
        if m.hooks {
            parts.push("hooks".into());
        }
        if m.mcp_json {
            parts.push(".mcp.json".into());
        }
        if m.cursor {
            parts.push("cursor".into());
        }
        if m.output_styles {
            parts.push("output-styles".into());
        }
        if m.plugins {
            parts.push("plugins".into());
        }
        if m.codebase_memory {
            parts.push("agent-memory".into());
        }
        if m.llms_txt {
            parts.push("llms.txt".into());
        }
        if !m.other_ai.is_empty() {
            parts.push(m.other_ai.join("+"));
        }
        if m.tasks_dir {
            parts.push("tasks".into());
        }
        if m.adr_count > 0 {
            if m.adr_recent_commits > 0 {
                parts.push(format!("ADR active({})", m.adr_recent_commits));
            } else {
                parts.push("ADR stale".into());
            }
        }
        if parts.is_empty() {
            "–".into()
        } else {
            parts.join(", ")
        }
    }
}

/// Count `.md` blobs in a repository tree path. Returns 0 on any error (404 is normal).
async fn count_md_files(
    client: &GitLabClient,
    project_id: u64,
    path: &str,
    per_page: &str,
) -> usize {
    let entries: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/tree"),
            &[("path", path), ("per_page", per_page)],
        )
        .await
        .or_default_logged();
    entries
        .iter()
        .filter(|e| {
            e["type"].as_str() == Some("blob")
                && e["name"].as_str().is_some_and(|n| n.ends_with(".md"))
        })
        .count()
}

/// Count skills under `.claude/skills`. Supports both layouts: flat `<name>.md`
/// files and the directory format `<name>/SKILL.md` (each subdirectory = one skill).
async fn count_skills(client: &GitLabClient, project_id: u64) -> usize {
    let entries: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/tree"),
            &[("path", ".claude/skills"), ("per_page", "100")],
        )
        .await
        .or_default_logged();
    entries
        .iter()
        .filter(|e| match e["type"].as_str() {
            Some("blob") => e["name"].as_str().is_some_and(|n| n.ends_with(".md")),
            Some("tree") => true, // directory-format skill
            _ => false,
        })
        .count()
}

/// Detect all AI adoption markers for a single repo. Never fails — a broken
/// repo just yields default (empty) markers so the group scan continues.
/// Record a non-Claude AI-assistant tool, deduped and capped at 4.
fn push_other(m: &mut RepoMarkers, tool: &str) {
    if m.other_ai.len() < 4 && !m.other_ai.iter().any(|t| t == tool) {
        m.other_ai.push(tool.to_string());
    }
}

async fn scan_repo(
    client: &GitLabClient,
    project_id: u64,
    default_branch: &str,
    since: &str,
) -> RepoMarkers {
    let mut m = RepoMarkers::default();

    // 1. Root tree
    let root: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/tree"),
            &[("per_page", "100")],
        )
        .await
        .or_default_logged();

    let mut has_claude_dir = false;
    let mut need_docs_check = false;
    let mut need_github_check = false;

    for entry in &root {
        let name = entry["name"].as_str().unwrap_or("");
        let is_tree = entry["type"].as_str() == Some("tree");
        match (name, is_tree) {
            ("CLAUDE.md", false) => m.claude_md = true,
            ("AGENTS.md", false) => m.agents_md = true,
            (".claude", true) => has_claude_dir = true,
            (".mcp.json", false) => m.mcp_json = true,
            (".cursorrules", false) | (".cursor", true) => m.cursor = true,
            // Tool-agnostic: non-Claude assistants leave their own configs. Detect
            // them so a Copilot-/Aider-/Windsurf-only repo isn't scored "no AI".
            (".windsurfrules", false) | (".windsurf", true) => push_other(&mut m, "windsurf"),
            (".aider.conf.yml", false) | (".aiderignore", false) => push_other(&mut m, "aider"),
            (".continue", true) => push_other(&mut m, "continue"),
            (".clinerules", false) => push_other(&mut m, "cline"),
            (".junie", true) => push_other(&mut m, "junie"), // JetBrains agent
            ("GEMINI.md", false) | (".gemini", true) => push_other(&mut m, "gemini"),
            (".kilocode", true) => push_other(&mut m, "kilo code"),
            (".roo", true) | (".roomodes", false) => push_other(&mut m, "roo code"),
            ("opencode.json", false) | (".opencode", true) => push_other(&mut m, "opencode"),
            (".openhands", true) => push_other(&mut m, "openhands"),
            // Committed agent-memory infra (persistent across sessions): a code
            // graph, a Cline memory-bank, or Serena's store.
            (".codebase-memory", true) | ("memory-bank", true) | (".serena", true) => {
                m.codebase_memory = true
            }
            ("llms.txt", false) | ("llms-full.txt", false) => m.llms_txt = true,
            // Hook-driven automation living in a root hooks dir under a few names.
            ("githooks", true) | (".githooks", true) => m.hooks = true,
            (".github", true) => need_github_check = true,
            (".tasks", true) => m.tasks_dir = true,
            ("docs", true) => need_docs_check = true,
            _ => {}
        }
    }

    // Copilot's instructions live nested under `.github/`; one cheap tree read,
    // only when a `.github/` dir exists.
    if need_github_check {
        let gh_tree: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/tree"),
                &[("path", ".github"), ("per_page", "100")],
            )
            .await
            .or_default_logged();
        if gh_tree
            .iter()
            .any(|e| e["name"].as_str() == Some("copilot-instructions.md"))
        {
            push_other(&mut m, "copilot");
        }
    }

    // 2. .claude directory contents
    if has_claude_dir {
        let claude_tree: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/tree"),
                &[("path", ".claude"), ("per_page", "100")],
            )
            .await
            .or_default_logged();

        let mut has_agents = false;
        let mut has_skills = false;
        for entry in &claude_tree {
            let name = entry["name"].as_str().unwrap_or("");
            let is_tree = entry["type"].as_str() == Some("tree");
            match (name, is_tree) {
                ("agents", true) => has_agents = true,
                ("skills", true) => has_skills = true,
                ("commands", true) => m.commands = true,
                ("hooks", true) => m.hooks = true,
                ("output-styles", true) => m.output_styles = true,
                ("plugins", true) => m.plugins = true,
                ("settings.json", false) => m.shared_settings = true,
                _ => {}
            }
        }

        if has_agents {
            m.agents_count = count_md_files(client, project_id, ".claude/agents", "100").await;
        }
        if has_skills {
            m.skills_count = count_skills(client, project_id).await;
        }
    }

    // 3. ADR practice — 404 is normal (no docs/adr dir), treated as 0
    if need_docs_check {
        m.adr_count = count_md_files(client, project_id, "docs/adr", "20").await;
    }

    // 4. CLAUDE.md size (quality check)
    if m.claude_md {
        let ref_name = if default_branch.is_empty() {
            "HEAD"
        } else {
            default_branch
        };
        let file: Option<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/files/CLAUDE.md"),
                &[("ref", ref_name)],
            )
            .await
            .ok();
        m.claude_md_size = file.as_ref().and_then(|f| f["size"].as_u64()).unwrap_or(0);
        // The response already carries the content: count lines at no extra request.
        m.claude_md_lines = file
            .as_ref()
            .and_then(|f| crate::tools::encoding::file_text(f).ok())
            .map(|t| t.lines().count())
            .unwrap_or(0);
    }

    // 4b. Committed MCP config: a literal credential there is a published secret.
    if m.mcp_json {
        let ref_name = if default_branch.is_empty() {
            "HEAD"
        } else {
            default_branch
        };
        let raw = client
            .get_text(
                &format!("/projects/{project_id}/repository/files/.mcp.json/raw"),
                &[("ref", ref_name)],
            )
            .await;
        m.mcp_json_inline_secret = raw.is_ok_and(|text| mcp_json_inline_secret(&text));
    }

    // 5. AI commit usage across ALL branches (one page is enough). Feature branches
    // carry trailers that squash-merge strips from the default branch.
    let commits: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/commits"),
            &[("since", since), ("per_page", "100"), ("all", "true")],
        )
        .await
        .or_default_logged();

    m.total_commits = commits.len();
    m.ai_commits = count_ai_commits(&commits);
    for (cost, output, cache_read) in commits
        .iter()
        .filter_map(|c| parse_ai_spend(c["message"].as_str().unwrap_or("")))
    {
        m.ai_spend_commits += 1;
        m.ai_spend_cost += cost;
        m.ai_spend_output += output;
        m.ai_spend_cache_read += cache_read;
    }
    let (ai_set, all_set) = collect_author_sets(&commits);
    m.ai_author_set = ai_set;
    m.all_author_set = all_set;
    if m.ai_commits > 0 {
        let (authors, tools, sample) = ai_usage_details(&commits);
        m.ai_authors = authors;
        m.ai_tools = tools;
        m.ai_sample = sample;
    }

    // 5b. Default-branch-only recount — detects squash-hidden usage. Only worth a
    // call when all-branch trailers exist at all.
    if m.ai_commits > 0 {
        let default_commits: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/commits"),
                &[("since", since), ("per_page", "100")],
            )
            .await
            .or_default_logged();
        m.ai_commits_default = count_ai_commits(&default_commits);
    }

    // 6. Agent activity without attribution: recent commits touching .tasks / .claude.
    // Only queried for repos that have the marker — no extra calls for unmarked repos.
    if m.tasks_dir {
        m.tasks_recent_commits = count_path_commits(client, project_id, ".tasks", since).await;
    }
    if has_claude_dir {
        m.claude_recent_commits = count_path_commits(client, project_id, ".claude", since).await;
    }

    // 7. Branch radar: AI-named feature branches = in-flight work, even before any
    // config lands on the default branch. sort=updated_desc so recently active
    // branches land in the first page — alphabetical default buried real hits
    // below the per_page cutoff on branch-heavy repos.
    let branches: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/branches"),
            &[("per_page", "100"), ("sort", "updated_desc")],
        )
        .await
        .or_default_logged();
    m.branch_hits = branches
        .iter()
        .filter_map(|b| b["name"].as_str())
        .filter(|n| is_ai_branch(n))
        .take(3)
        .map(String::from)
        .collect();

    // 8. MR description scan — the most reliable usage signal: GitLab squash drops
    // commit trailers, but MR descriptions survive. Only for repos with any signal.
    if m.has_any_marker() || !m.branch_hits.is_empty() {
        let mrs: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/merge_requests"),
                &[
                    ("updated_after", since),
                    ("state", "all"),
                    ("per_page", "50"),
                ],
            )
            .await
            .or_default_logged();
        m.total_mr_count = mrs.len();
        m.ai_mr_count = mrs
            .iter()
            .filter(|mr| is_ai_mr_description(mr["description"].as_str().unwrap_or("")))
            .count();
        (m.ai_mr_merged, m.ai_mr_unreviewed) = unreviewed_ai_merges(&mrs);
    }

    // 9. ADR cadence — is the decision log alive or a one-time import?
    if m.adr_count > 0 {
        m.adr_recent_commits = count_path_commits(client, project_id, "docs/adr", since).await;
    }

    // 10. Config staleness — last commit ever touching CLAUDE.md (no since filter).
    if m.claude_md {
        let touches: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/commits"),
                &[("path", "CLAUDE.md"), ("per_page", "1")],
            )
            .await
            .or_default_logged();
        m.claude_md_last_touch = touches
            .first()
            .and_then(|c| c["created_at"].as_str())
            .map(String::from);
        // Stale = last touch predates the scan window AND >= 30 commits in the window
        // (window count is only a lower bound on commits since the touch, hence "30+").
        let touched_before_window = m
            .claude_md_last_touch
            .as_deref()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .zip(chrono::DateTime::parse_from_rfc3339(since).ok())
            .map(|(touch, start)| touch < start)
            .unwrap_or(false);
        m.claude_md_stale = touched_before_window && m.total_commits >= 30;
    }

    m
}

/// AI tools recognised by a co-author's email domain — the reliable signal.
const AI_COAUTHOR_DOMAINS: &[(&str, &str)] = &[
    ("anthropic.com", "Claude"),
    ("cursor.com", "Cursor"),
    ("aider.chat", "Aider"),
    ("all-hands.dev", "OpenHands"),
    ("devin.ai", "Devin"),
    ("cline.bot", "Cline"),
    ("kilocode.ai", "Kilo Code"),
    ("opencode.ai", "opencode"),
    ("roocode.com", "Roo Code"),
];

/// Tool names recognised as a whole word of the co-author name or email. Names that
/// are also people's names (Devin, Cline, Junie, Claude) are deliberately absent or
/// qualified: "Claude Dupont" is a colleague, not a model.
const AI_COAUTHOR_WORDS: &[(&str, &str)] = &[
    ("copilot", "Copilot"),
    ("cursoragent", "Cursor"),
    ("codex", "Codex"),
    ("aider", "Aider"),
    ("openhands", "OpenHands"),
    ("gemini", "Gemini"),
    ("windsurf", "Windsurf"),
    ("kilocode", "Kilo Code"),
    ("opencode", "opencode"),
    ("roocode", "Roo Code"),
];

/// Words that mark "Claude" as the model rather than a person called Claude.
const CLAUDE_MODEL_WORDS: &[&str] = &["opus", "sonnet", "haiku", "fable", "code", "ai"];

/// The AI tool behind one `Co-authored-by:` trailer line, or None for a human.
pub(crate) fn ai_coauthor_tool(line: &str) -> Option<&'static str> {
    let trimmed = line.trim_start();
    if !trimmed.to_lowercase().starts_with("co-authored-by:") {
        return None;
    }
    let value = trimmed
        .split_once(':')
        .map_or("", |(_, v)| v)
        .to_lowercase();
    let email = value
        .split_once('<')
        .map_or("", |(_, e)| e.trim_end_matches(['>', ' ']));
    let domain = email.rsplit_once('@').map_or("", |(_, d)| d);
    if let Some((_, tool)) = AI_COAUTHOR_DOMAINS
        .iter()
        .find(|(d, _)| domain == *d || domain.ends_with(&format!(".{d}")))
    {
        return Some(tool);
    }
    let words: Vec<&str> = value
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if let Some((_, tool)) = AI_COAUTHOR_WORDS.iter().find(|(w, _)| words.contains(w)) {
        return Some(tool);
    }
    if words.contains(&"claude") && words.iter().any(|w| CLAUDE_MODEL_WORDS.contains(w)) {
        return Some("Claude");
    }
    None
}

/// True if the commit message carries an AI co-author trailer, or is an aider commit.
///
/// Decided per trailer line: a human co-author plus "AI" anywhere in the message used
/// to count as AI usage.
fn is_ai_commit(msg: &str) -> bool {
    msg.lines().any(|l| ai_coauthor_tool(l).is_some())
        || msg.trim_start().to_lowercase().starts_with("aider: ")
}

/// True if an MR description marks the change as AI-assisted: an AI co-author trailer,
/// a "Generated with <tool>" footer, or the robot emoji tools stamp on their footers.
pub(crate) fn is_ai_mr_description(desc: &str) -> bool {
    if desc.contains('\u{1F916}') || desc.lines().any(|l| ai_coauthor_tool(l).is_some()) {
        return true;
    }
    desc.lines().any(|l| {
        let lower = l.to_lowercase();
        lower.contains("generated with")
            && (lower.contains("claude")
                || AI_COAUTHOR_WORDS.iter().any(|(w, _)| lower.contains(w)))
    })
}

/// AI-marked MRs merged without a second person: no reviewer, or merged by their author.
pub(crate) fn unreviewed_ai_merges(mrs: &[Value]) -> (usize, usize) {
    let merged: Vec<&Value> = mrs
        .iter()
        .filter(|mr| mr["state"].as_str() == Some("merged"))
        .filter(|mr| is_ai_mr_description(mr["description"].as_str().unwrap_or("")))
        .collect();
    let unreviewed = merged
        .iter()
        .filter(|mr| {
            let no_reviewer = mr["reviewers"].as_array().is_none_or(|r| r.is_empty());
            let author = mr["author"]["username"].as_str();
            let merger = mr["merged_by"]["username"]
                .as_str()
                .or_else(|| mr["merge_user"]["username"].as_str());
            no_reviewer || (author.is_some() && author == merger)
        })
        .count();
    (merged.len(), unreviewed)
}

/// Count commits whose message carries an AI co-author trailer.
/// `(cost USD, output tokens, cache-read tokens)` from a commit message's
/// `AI-Cost:` / `AI-Tokens:` trailers, e.g. `AI-Cost: 13.81 USD (API list price)`
/// and `AI-Tokens: in=54 out=32.7k cache-read=9.8M cache-write=1.4M`.
pub(crate) fn parse_ai_spend(msg: &str) -> Option<(f64, u64, u64)> {
    let field = |key: &str| {
        msg.lines()
            .rev()
            .find_map(|l| l.trim().strip_prefix(key).map(str::trim))
    };
    let cost: f64 = field("AI-Cost:")?.split_whitespace().next()?.parse().ok()?;
    let tokens = field("AI-Tokens:").unwrap_or("");
    let count = |name: &str| -> u64 {
        tokens
            .split_whitespace()
            .find_map(|kv| kv.strip_prefix(name))
            .and_then(|v| {
                let (num, mult) = match v.chars().last() {
                    Some('k') => (&v[..v.len() - 1], 1e3),
                    Some('M') => (&v[..v.len() - 1], 1e6),
                    Some('B') => (&v[..v.len() - 1], 1e9),
                    _ => (v, 1.0),
                };
                num.parse::<f64>().ok().map(|n| (n * mult).round() as u64)
            })
            .unwrap_or(0)
    };
    Some((cost, count("out="), count("cache-read=")))
}

fn spend_tokens(n: u64) -> String {
    match n {
        n if n >= 1_000_000_000 => format!("{:.1}B", n as f64 / 1e9),
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.0}k", n as f64 / 1e3),
        n => n.to_string(),
    }
}

/// Repos whose commits carry `AI-Cost:` trailers, most expensive first.
fn spend_sorted(results: &[RepoResult]) -> Vec<&RepoResult> {
    let mut v: Vec<&RepoResult> = results
        .iter()
        .filter(|r| r.markers.ai_spend_commits > 0)
        .collect();
    v.sort_by(|a, b| b.markers.ai_spend_cost.total_cmp(&a.markers.ai_spend_cost));
    v
}

const SPEND_NOTE: &str = "From `AI-Cost` commit trailers (ai-spend / claude-token-trailers convention) on commits in the window; API list price, so on a subscription plan a measure of use rather than of billing. Only repos that stamp commits appear. Read per change, not as a per-person target.";

fn md_ai_spend(results: &[RepoResult], group_path: &str) -> Vec<String> {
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

fn html_ai_spend(results: &[RepoResult], group_path: &str) -> String {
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

fn count_ai_commits(commits: &[Value]) -> usize {
    commits
        .iter()
        .filter(|c| is_ai_commit(c["message"].as_str().unwrap_or("")))
        .count()
}

/// True for automation identities that must not count as "developers" in the
/// people-based adoption rate (industry practice excludes them: they inflate
/// the denominator and can never "adopt"). Conservative: known automation
/// names + the `[bot]` convention, NOT a bare "bot" substring — a human named
/// e.g. "Abbott" must never be excluded.
fn is_bot_author(name: &str) -> bool {
    let l = name.trim().to_lowercase();
    l.contains("[bot]")
        || l.ends_with(" bot")
        || l == "bot"
        || l.contains("renovate")
        || l.contains("dependabot")
        || l.contains("semantic-release")
        || l.contains("github actions")
        || l.contains("gitlab-ci")
}

/// Distinct non-bot commit authors in the window: (ai_authors, all_authors).
/// `ai_authors` ⊆ `all_authors` — authors of at least one AI-trailed commit.
/// Feeds the developer-adoption rate: |union ai| / |union all| across repos.
fn collect_author_sets(commits: &[Value]) -> (Vec<String>, Vec<String>) {
    use std::collections::BTreeSet;
    let mut all: BTreeSet<String> = BTreeSet::new();
    let mut ai: BTreeSet<String> = BTreeSet::new();
    for c in commits {
        let name = c["author_name"].as_str().unwrap_or("").trim();
        if name.is_empty() || is_bot_author(name) {
            continue;
        }
        all.insert(name.to_string());
        if is_ai_commit(c["message"].as_str().unwrap_or("")) {
            ai.insert(name.to_string());
        }
    }
    (ai.into_iter().collect(), all.into_iter().collect())
}

/// AI tool name from a Co-Authored-By trailer, e.g.
/// "Co-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>"
/// → "Claude Opus 4.7". Human co-authors return None.
fn trailer_tool(msg: &str) -> Option<String> {
    for line in msg.lines() {
        let trimmed = line.trim_start();
        if !trimmed.to_lowercase().starts_with("co-authored-by:") {
            continue;
        }
        let name = trimmed
            .split_once(':')
            .map(|x| x.1)
            .unwrap_or("")
            .split('<')
            .next()
            .unwrap_or("")
            .trim();
        // Drop the parenthetical suffix: "Claude Opus 4.7 (1M context)" → "Claude Opus 4.7"
        let name = name.split(" (").next().unwrap_or(name).trim();
        if ai_coauthor_tool(line).is_some() {
            return Some(name.to_string());
        }
    }
    None
}

/// Who/what/sample behind the trailed commits, from data already fetched:
/// top authors (cap 3, count desc), distinct tool names from trailers (cap 3),
/// and the most recent trailed commit as (short_sha, subject) for an evidence link.
/// Commits arrive newest-first from the API, so the first match is the sample.
/// AI commit authors with counts, tools named, and one sample (sha, title).
type AiUsage = (Vec<(String, usize)>, Vec<String>, Option<(String, String)>);

fn ai_usage_details(commits: &[Value]) -> AiUsage {
    let mut authors: BTreeMap<String, usize> = BTreeMap::new();
    let mut tools: Vec<String> = Vec::new();
    let mut sample: Option<(String, String)> = None;
    for c in commits {
        let msg = c["message"].as_str().unwrap_or("");
        if !is_ai_commit(msg) {
            continue;
        }
        if let Some(name) = c["author_name"].as_str() {
            *authors.entry(name.to_string()).or_insert(0) += 1;
        }
        if let Some(tool) = trailer_tool(msg)
            && !tools.contains(&tool)
            && tools.len() < 3
        {
            tools.push(tool);
        }
        if sample.is_none() {
            let sha = c["short_id"]
                .as_str()
                .or_else(|| c["id"].as_str())
                .unwrap_or("");
            let subject = c["title"]
                .as_str()
                .unwrap_or_else(|| msg.lines().next().unwrap_or(""));
            if !sha.is_empty() {
                sample = Some((sha.chars().take(8).collect(), subject.to_string()));
            }
        }
    }
    let mut sorted: Vec<(String, usize)> = authors.into_iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    sorted.truncate(3);
    (sorted, tools, sample)
}

/// Count commits touching `path` since the window start. Returns 0 on any error.
async fn count_path_commits(
    client: &GitLabClient,
    project_id: u64,
    path: &str,
    since: &str,
) -> usize {
    let commits: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/commits"),
            &[("path", path), ("since", since), ("per_page", "20")],
        )
        .await
        .or_default_logged();
    commits.len()
}

/// Team = second path segment: `group/team/repo` → `team`; `group/repo` → `(root)`.
fn team_of(path_with_namespace: &str) -> String {
    let segments: Vec<&str> = path_with_namespace.split('/').collect();
    if segments.len() >= 3 {
        segments[1].to_string()
    } else {
        "(root)".to_string()
    }
}

/// A repo skipped as dormant — kept for archive-candidate visibility.
/// All fields come from the project listing; zero extra API calls.
#[derive(Debug, Clone)]
pub(crate) struct DormantRepo {
    /// path_with_namespace
    pub path: String,
    /// Same `team_of()` mapping as active repos.
    pub team: String,
    /// ISO date of last project activity (truncated to 10 chars for display).
    pub last_activity: String,
    /// Browser URL of the project (from the listing; empty when missing).
    pub web_url: String,
}

/// Dormant repos sorted oldest-first by last activity (unknown dates last).
pub(crate) fn sorted_dormant(dormant: &[DormantRepo]) -> Vec<&DormantRepo> {
    let mut sorted: Vec<&DormantRepo> = dormant.iter().collect();
    sorted.sort_by(|a, b| {
        (a.last_activity.is_empty(), &a.last_activity)
            .cmp(&(b.last_activity.is_empty(), &b.last_activity))
    });
    sorted
}

/// Per-team dormant repo counts.
pub(crate) fn dormant_by_team(dormant: &[DormantRepo]) -> BTreeMap<String, usize> {
    let mut map: BTreeMap<String, usize> = BTreeMap::new();
    for d in dormant {
        *map.entry(d.team.clone()).or_insert(0) += 1;
    }
    map
}

/// Result of a full group adoption scan — shared by the markdown scorecard
/// (`get_ai_adoption`) and the HTML report (`generate_ai_adoption_report`).
pub(crate) struct AdoptionScan {
    pub group: String,
    pub days: u32,
    /// Inactivity threshold (days) used for this scan.
    pub dormant_days: u32,
    /// Scanned repos with markers populated (preserves last_activity_at desc order).
    pub active: Vec<RepoResult>,
    /// Repos skipped as dormant (archive candidates).
    pub dormant: Vec<DormantRepo>,
}

impl AdoptionScan {
    pub(crate) fn dormant_count(&self) -> usize {
        self.dormant.len()
    }
}

/// Scan a GitLab group: list projects, skip dormant repos, detect AI adoption
/// markers per repo (10× concurrent). Pure data — no formatting.
pub(crate) async fn scan_group(
    client: &GitLabClient,
    group_path: &str,
    days: u32,
    dormant_days: u32,
) -> Result<AdoptionScan> {
    let encoded = urlencoding::encode(group_path);

    // Step 1: list group projects (max 3 pages = 300 repos).
    //
    // If that yields nothing, the path may be a SINGLE PROJECT rather than a
    // group — "how is this one repo doing?" is the most common real question, and
    // without this it could not be answered by the tool at all. Resolving the path
    // as a project and scanning the one-element list makes every downstream step
    // (markers, commits, benchmark) work unchanged. The original error is
    // preserved if the path is neither a group nor a project.
    let group_listing = client
        .get_all_pages(
            &format!("/groups/{encoded}/projects"),
            &[
                ("include_subgroups", "true"),
                ("archived", "false"),
                ("order_by", "last_activity_at"),
                ("sort", "desc"),
            ],
            3,
        )
        .await;

    let projects: Vec<Value> = match group_listing {
        Ok(p) if !p.is_empty() => p,
        other => match client
            .get::<Value>(&format!("/projects/{encoded}"), &[])
            .await
        {
            Ok(p) if p["id"].as_u64().is_some() => vec![p],
            _ => other?,
        },
    };

    if projects.is_empty() {
        return Ok(AdoptionScan {
            group: group_path.to_string(),
            days,
            dormant_days,
            active: Vec::new(),
            dormant: Vec::new(),
        });
    }

    let dormant_cutoff = chrono::Utc::now() - chrono::Duration::days(dormant_days as i64);
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    // Extract metadata, skip dormant repos (saves ~5 API calls per repo)
    struct ProjectMeta {
        id: u64,
        path: String,
        default_branch: String,
        last_activity: String,
        web_url: String,
    }

    let mut active: Vec<ProjectMeta> = Vec::new();
    let mut dormant: Vec<DormantRepo> = Vec::new();

    for p in &projects {
        let id = match p["id"].as_u64() {
            Some(id) => id,
            None => continue,
        };
        let path = p["path_with_namespace"].as_str().unwrap_or("?").to_string();
        let last_activity = p["last_activity_at"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
        let is_dormant = last_activity.map(|dt| dt < dormant_cutoff).unwrap_or(false);
        let last_activity_date: String = p["last_activity_at"]
            .as_str()
            .map(|s| s.chars().take(10).collect())
            .unwrap_or_default();
        let web_url = p["web_url"].as_str().unwrap_or("").to_string();
        if is_dormant {
            dormant.push(DormantRepo {
                team: team_of(&path),
                path,
                last_activity: last_activity_date,
                web_url,
            });
            continue;
        }
        active.push(ProjectMeta {
            id,
            path,
            default_branch: p["default_branch"].as_str().unwrap_or("main").to_string(),
            last_activity: last_activity_date,
            web_url,
        });
    }

    // Step 2: per-repo marker detection, batched 10× concurrent
    let mut results: Vec<RepoResult> = Vec::new();
    for chunk in active.chunks(10) {
        let futs: Vec<_> = chunk
            .iter()
            .map(|meta| {
                let client = client.clone();
                let id = meta.id;
                let path = meta.path.clone();
                let default_branch = meta.default_branch.clone();
                let last_activity = meta.last_activity.clone();
                let web_url = meta.web_url.clone();
                let since = since.clone();
                async move {
                    let markers = scan_repo(&client, id, &default_branch, &since).await;
                    RepoResult {
                        team: team_of(&path),
                        path,
                        last_activity,
                        web_url,
                        default_branch,
                        markers,
                    }
                }
            })
            .collect();
        results.extend(join_all(futs).await);
    }

    Ok(AdoptionScan {
        group: group_path.to_string(),
        days,
        dormant_days,
        active: results,
        dormant,
    })
}

/// Per-team roll-up of a scan. One definition for both renderers: the markdown and
/// HTML reports each carried their own copy of this struct and of the loop that
/// fills it, under different field names.
#[derive(Default)]
pub(crate) struct TeamStats {
    pub repos: usize,
    /// Repos at L1+ (config markers present).
    pub adopting: usize,
    /// Config markers OR usage evidence — the usage-inclusive adoption count.
    pub ai_active: usize,
    pub best_level: u8,
    pub up: usize,
    pub steady: usize,
    pub down: usize,
    pub adopting_ai_pcts: Vec<f64>,
    pub dormant: usize,
    /// Distinct non-bot devs with ≥1 AI-trailed commit (union across repos).
    pub ai_devs: std::collections::BTreeSet<String>,
    /// Distinct non-bot devs with any commit (union across repos).
    pub all_devs: std::collections::BTreeSet<String>,
    /// Commit-weighted AI share inputs (Σ per repo).
    pub ai_commit_sum: usize,
    pub total_commit_sum: usize,
}

impl TeamStats {
    fn add(&mut self, r: &RepoResult) {
        self.repos += 1;
        let level = r.level();
        if level >= 1 {
            self.adopting += 1;
            self.adopting_ai_pcts.push(r.markers.ai_pct());
        }
        // Markers OR usage evidence, so usage-without-config (incl. squash-hidden
        // feature-branch trailers) is not dropped.
        if r.markers.is_active() {
            self.ai_active += 1;
        }
        self.best_level = self.best_level.max(level);
        match trajectory(&r.markers) {
            "↑" => self.up += 1,
            "→" => self.steady += 1,
            "↓" => self.down += 1,
            _ => {}
        }
        self.ai_devs.extend(r.markers.ai_author_set.iter().cloned());
        self.all_devs
            .extend(r.markers.all_author_set.iter().cloned());
        self.ai_commit_sum += r.markers.ai_commits;
        self.total_commit_sum += r.markers.total_commits;
    }
}

/// Aggregates both reports are rendered from.
pub(crate) struct Rollup<'a> {
    /// Only signal is AI-named branches — no config markers yet.
    pub in_flight: Vec<&'a RepoResult>,
    /// AI-trailed commits but zero config markers, heaviest first.
    pub invisible: Vec<&'a RepoResult>,
    /// Active repos only; see [`Rollup::fold_dormant`].
    pub teams: BTreeMap<String, TeamStats>,
    /// Org-wide distinct devs: a dev active in several teams counts once.
    pub org_ai_devs: usize,
    pub org_all_devs: usize,
    pub org_dev_pct: f64,
    pub org_ai_commits: usize,
    pub org_total_commits: usize,
    /// Commit-weighted, so tiny repos cannot skew it.
    pub org_share_pct: f64,
}

fn pct(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64 * 100.0
    }
}

pub(crate) fn rollup(active: &[RepoResult]) -> Rollup<'_> {
    let in_flight = active
        .iter()
        .filter(|r| !r.markers.has_any_marker() && !r.markers.branch_hits.is_empty())
        .collect();
    let mut invisible: Vec<&RepoResult> = active
        .iter()
        .filter(|r| !r.markers.has_any_marker() && r.markers.ai_commits > 0)
        .collect();
    invisible.sort_by(|a, b| b.markers.ai_pct().total_cmp(&a.markers.ai_pct()));

    let mut teams: BTreeMap<String, TeamStats> = BTreeMap::new();
    for r in active {
        teams.entry(r.team.clone()).or_default().add(r);
    }

    let mut ai_devs = std::collections::BTreeSet::new();
    let mut all_devs = std::collections::BTreeSet::new();
    let (mut ai_commits, mut total_commits) = (0, 0);
    for s in teams.values() {
        ai_devs.extend(s.ai_devs.iter());
        all_devs.extend(s.all_devs.iter());
        ai_commits += s.ai_commit_sum;
        total_commits += s.total_commit_sum;
    }
    Rollup {
        in_flight,
        invisible,
        org_ai_devs: ai_devs.len(),
        org_all_devs: all_devs.len(),
        org_dev_pct: pct(ai_devs.len(), all_devs.len()),
        org_share_pct: pct(ai_commits, total_commits),
        org_ai_commits: ai_commits,
        org_total_commits: total_commits,
        teams,
    }
}

impl Rollup<'_> {
    /// Give teams with dormant repos their count — including teams with nothing active.
    fn fold_dormant(&mut self, dormant: &[DormantRepo]) {
        for (team, count) in dormant_by_team(dormant) {
            self.teams.entry(team).or_default().dormant = count;
        }
    }
}

/// Scan a GitLab group for AI-assisted development adoption markers and
/// return a per-team scorecard.
pub async fn get_ai_adoption(
    client: &GitLabClient,
    group_path: &str,
    days: u32,
    dormant_days: u32,
    summary_only: bool,
) -> Result<String> {
    let scan = scan_group(client, group_path, days, dormant_days).await?;
    Ok(render_ai_adoption(summary_only, scan))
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

/// Adopting repos (L1+), level desc then AI share desc — the order both reports list them in.
fn adopting_sorted(results: &[RepoResult]) -> Vec<&RepoResult> {
    let mut adopting: Vec<&RepoResult> = results.iter().filter(|r| r.level() >= 1).collect();
    adopting.sort_by(|a, b| {
        b.level()
            .cmp(&a.level())
            .then(b.markers.ai_pct().total_cmp(&a.markers.ai_pct()))
    });
    adopting
}

/// Pilot candidate for a team with no adoption: its most recently active repo
/// (results preserve the API's last_activity_at desc ordering).
fn pilot_candidate<'a>(results: &'a [RepoResult], team: &str) -> Option<&'a RepoResult> {
    results.iter().find(|r| r.team == team)
}

/// Repos carrying a quality flag.
fn flag_count(results: &[RepoResult], flag: &str) -> usize {
    results
        .iter()
        .filter(|r| has_flag(&quality_flags(&r.markers), flag))
        .count()
}

/// Per-team table.
fn md_team_table(teams: &BTreeMap<String, TeamStats>) -> Vec<String> {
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
fn md_adopting(results: &[RepoResult], group_path: &str) -> Vec<String> {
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
fn md_in_flight(in_flight: &[&RepoResult], group_path: &str) -> Vec<String> {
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
fn md_invisible(invisible: &[&RepoResult], group_path: &str) -> Vec<String> {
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
fn md_quality_flags(results: &[RepoResult], days: u32) -> Vec<String> {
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
fn md_recommendations(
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
fn md_dormant(dormant: &[DormantRepo], group_path: &str, dormant_days: u32) -> Vec<String> {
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
fn md_how_to_read() -> Vec<String> {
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

/// Attribution rate: among adopting repos that show active usage, the share
/// whose usage is trailer-visible (`ai_commits > 0`). `None` when no adopting
/// repo has usage evidence at all — there is nothing to attribute.
pub(crate) fn attribution_rate(adopting: &[&RepoMarkers]) -> Option<f64> {
    let with_usage: Vec<&&RepoMarkers> = adopting.iter().filter(|m| has_active_usage(m)).collect();
    if with_usage.is_empty() {
        return None;
    }
    let visible = with_usage.iter().filter(|m| m.ai_commits > 0).count();
    Some(visible as f64 / with_usage.len() as f64 * 100.0)
}

/// Wrap `text` in an anchor when `url` is non-empty. `text` is pre-escaped by
/// callers; the URL is escaped here. HTML report only — markdown stays link-free.
fn link(url: &str, text: &str) -> String {
    if url.is_empty() {
        return text.to_string();
    }
    format!(
        "<a href=\"{}\">{}</a>",
        crate::tools::reports::htmlescape(url),
        text
    )
}

/// In-document anchor link (`#fragment` targets). Same contract as `link`:
/// `text` is pre-escaped by callers. HTML report only.
fn anchor(href: &str, text: &str) -> String {
    link(href, text)
}

/// `{web_url}{suffix}`, or empty when the project has no web_url (→ no link).
fn sub_url(web_url: &str, suffix: &str) -> String {
    if web_url.is_empty() {
        String::new()
    } else {
        format!("{web_url}{suffix}")
    }
}

/// First `max` chars of `s`, with an ellipsis when truncated.
fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

/// HTML "Who" cell: "Name (n), Name2 (n)" plus the tool name(s) in muted gray.
fn who_html(m: &RepoMarkers) -> String {
    if m.ai_authors.is_empty() {
        return "&ndash;".to_string();
    }
    let authors = m
        .ai_authors
        .iter()
        .map(|(name, n)| format!("{} ({n})", crate::tools::reports::htmlescape(name)))
        .collect::<Vec<_>>()
        .join(", ");
    if m.ai_tools.is_empty() {
        authors
    } else {
        format!(
            "{authors} <span class=\"gr\">&middot; {}</span>",
            crate::tools::reports::htmlescape(&m.ai_tools.join(", "))
        )
    }
}

/// Linked HTML version of `RepoResult::marker_list()` — each marker points at
/// the file/directory it was detected from. Same order and labels as the
/// plain-text list used by the markdown scorecard.
fn markers_html(m: &RepoMarkers, web_url: &str, default_branch: &str) -> String {
    let blob = |path: &str| sub_url(web_url, &format!("/-/blob/{default_branch}/{path}"));
    let tree = |path: &str| sub_url(web_url, &format!("/-/tree/{default_branch}/{path}"));
    let mut parts: Vec<String> = Vec::new();
    if m.claude_md {
        parts.push(link(&blob("CLAUDE.md"), "CLAUDE.md"));
    }
    if m.agents_md {
        parts.push(link(&blob("AGENTS.md"), "AGENTS.md"));
    }
    if m.agents_count > 0 {
        parts.push(link(
            &tree(".claude/agents"),
            &format!("agents({})", m.agents_count),
        ));
    }
    if m.skills_count > 0 {
        parts.push(link(
            &tree(".claude/skills"),
            &format!("skills({})", m.skills_count),
        ));
    }
    if m.commands {
        parts.push(link(&tree(".claude/commands"), "commands"));
    }
    if m.shared_settings {
        parts.push(link(&blob(".claude/settings.json"), "settings"));
    }
    if m.hooks {
        parts.push(link(&tree(".claude/hooks"), "hooks"));
    }
    if m.mcp_json {
        parts.push(link(&blob(".mcp.json"), ".mcp.json"));
    }
    if m.cursor {
        // .cursorrules / .cursor / .windsurfrules — source ambiguous, no link
        parts.push("cursor".to_string());
    }
    if m.tasks_dir {
        parts.push(link(&tree(".tasks"), "tasks"));
    }
    if m.adr_count > 0 {
        let label = if m.adr_recent_commits > 0 {
            format!("ADR active({})", m.adr_recent_commits)
        } else {
            "ADR stale".to_string()
        };
        parts.push(link(&tree("docs/adr"), &label));
    }
    if parts.is_empty() {
        "&ndash;".to_string()
    } else {
        parts.join(", ")
    }
}

/// Generate a townhall-ready HTML AI adoption report for a GitLab group:
/// level funnel, per-team scorecard, trajectories, in-flight pipeline,
/// quality flags, and recommendations. Dark theme, print/PDF-friendly.
pub async fn generate_ai_adoption_report(
    client: &GitLabClient,
    group_path: &str,
    days: u32,
    dormant_days: u32,
) -> Result<String> {
    let scan = scan_group(client, group_path, days, dormant_days).await?;
    Ok(render_ai_adoption_html(scan))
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

const ADOPTION_CSS: &str = r"*{margin:0;padding:0;box-sizing:border-box}
body{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif;background:#0d1117;color:#c9d1d9;padding:32px;line-height:1.6}
h1{color:#58a6ff;margin-bottom:8px;font-size:24px}
h2{color:#58a6ff;margin:36px 0 16px;font-size:18px;border-bottom:1px solid #21262d;padding-bottom:8px}
.sub{color:#8b949e;margin-bottom:24px;font-size:14px}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:14px;margin:16px 0}
.card{background:#161b22;border:1px solid #21262d;border-radius:8px;padding:18px}
.card-t{color:#8b949e;font-size:11px;text-transform:uppercase;letter-spacing:1px;margin-bottom:6px}
.card-v{font-size:28px;font-weight:700}
.card-s{color:#8b949e;font-size:12px;margin-top:4px}
.g{color:#3fb950}.r{color:#f85149}.y{color:#d29922}.b{color:#58a6ff}.gr{color:#8b949e}
.bench{background:#161b22;border:1px solid #21262d;border-radius:8px;padding:20px 22px;margin:16px 0;color:#c9d1d9}
.bench-tier{font-size:22px;font-weight:700;margin-bottom:6px}
.bench-line{color:#c9d1d9;font-size:14px}
.bench-adv{color:#8b949e;font-size:11px;text-transform:uppercase;letter-spacing:1px;margin:14px 0 6px}
.bench-adv-list{margin:0 0 4px 20px;font-size:14px;color:#c9d1d9}.bench-adv-list li{margin:4px 0;color:#c9d1d9}
.bench-note{color:#8b949e;font-size:12px;margin-top:10px;max-width:900px}
table{width:100%;border-collapse:collapse;margin:12px 0}
th{background:#161b22;color:#8b949e;text-align:left;padding:10px 14px;font-size:11px;text-transform:uppercase;letter-spacing:.5px;border-bottom:2px solid #21262d}
td{padding:10px 14px;border-bottom:1px solid #21262d;font-size:14px}
.issue{background:#161b22;border:1px solid #21262d;border-radius:6px;padding:14px 18px;margin:8px 0}
.issue b{font-weight:600}.issue .m{color:#8b949e;font-size:13px;margin-top:4px}
.risk{border-left:3px solid #f85149}.warn{border-left:3px solid #d29922}.ok{border-left:3px solid #3fb950}
.bar{height:10px;border-radius:4px;display:inline-block;vertical-align:middle;min-width:4px}
code{background:#21262d;padding:1px 6px;border-radius:4px;font-size:13px}
a{color:inherit;text-decoration:none;border-bottom:1px dotted #58a6ff}
a:hover{color:#58a6ff}
details{margin:24px 0;color:#8b949e;font-size:13px}
details summary{cursor:pointer;color:#58a6ff}
details p{margin-top:8px;max-width:900px}
footer{margin-top:48px;padding-top:16px;border-top:1px solid #21262d;color:#484f58;font-size:12px}
";

const ADOPTION_PRINT_CSS: &str =
    "@media print{a{border-bottom:none !important;color:inherit !important}}\n";

/// Path relative to the scanned group, for display.
fn short_path<'a>(path: &'a str, group_path: &str) -> &'a str {
    path.strip_prefix(group_path)
        .and_then(|p| p.strip_prefix('/'))
        .unwrap_or(path)
}

/// Instance origin (scheme://host) for team group links — derived from any
/// project's web_url; teams stay unlinked when no host is known.
fn instance_origin(scan: &AdoptionScan) -> Option<String> {
    scan.active
        .iter()
        .map(|r| r.web_url.as_str())
        .chain(scan.dormant.iter().map(|d| d.web_url.as_str()))
        .filter(|u| !u.is_empty())
        .find_map(|u| {
            let parsed = url::Url::parse(u).ok()?;
            let host = parsed.host_str()?.to_string();
            Some(format!("{}://{host}", parsed.scheme()))
        })
}

/// Level funnel. In-flight repos are L0 by level — split out of the L0 bucket so
/// the rows are disjoint.
fn html_funnel(level_counts: [usize; 4], in_flight: usize, active_count: usize) -> String {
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
fn html_team_table(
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

/// Adopting repos: level desc, then AI share desc.
fn html_adopting(results: &[RepoResult], group_path: &str) -> String {
    let adopting = adopting_sorted(results);

    let mut html = String::from("<h2 id=\"adopting\">Adopting Repos</h2>\n");
    if adopting.is_empty() {
        html.push_str("<p class=\"sub\">No repos with AI adoption markers found.</p>\n");
    } else {
        html.push_str("<table>\n<tr><th>Repo</th><th>Level</th><th>Traj</th><th>Markers</th><th>Usage</th><th>Flags</th></tr>\n");
        for r in &adopting {
            let m = &r.markers;
            let level = r.level();
            let level_class = match level {
                3 => "g",
                2 => "b",
                _ => "y",
            };
            let traj_cell = match trajectory(m) {
                "↑" => "<span class=\"g\">&uarr;</span>",
                "↓" => "<span class=\"r\">&darr;</span>",
                "→" => "<span class=\"gr\">&rarr;</span>",
                _ => "",
            };
            let usage_base = if m.total_commits == 0 {
                "0%".to_string()
            } else {
                format!("{:.0}% ({}/{})", m.ai_pct(), m.ai_commits, m.total_commits)
            };
            let commits_url = sub_url(&r.web_url, &format!("/-/commits/{}", r.default_branch));
            let mut usage = link(&commits_url, &usage_base);
            if m.ai_mr_count > 0 {
                let mr_url = sub_url(&r.web_url, "/-/merge_requests?scope=all&state=merged");
                usage.push(' ');
                usage.push_str(&link(&mr_url, &format!("+{} MRs", m.ai_mr_count)));
            }
            if m.tasks_recent_commits > 0 {
                // Path-scoped commit history: only commits touching .tasks.
                let tasks_url = sub_url(
                    &r.web_url,
                    &format!("/-/commits/{}/.tasks", r.default_branch),
                );
                usage.push(' ');
                usage.push_str(&link(
                    &tasks_url,
                    &format!("+{} task commits", m.tasks_recent_commits),
                ));
            }
            if !m.ai_authors.is_empty() {
                // Who drives the usage — muted subline, same data as Invisible's Who column.
                let _ = write!(usage, "<div class=\"m\">{}</div>", who_html(m));
            }
            let flags = quality_flags(m);
            let flags_str = if flags.is_empty() {
                "&ndash;".to_string()
            } else {
                esc(&flags.join(", "))
            };
            let short_path = short_path(&r.path, group_path);
            let _ = writeln!(
                html,
                "<tr><td><b>{}</b></td><td class=\"{level_class}\"><b>L{level}</b></td><td>{traj_cell}</td><td>{}</td><td>{usage}</td><td>{flags_str}</td></tr>",
                link(&r.web_url, &esc(short_path)),
                markers_html(m, &r.web_url, &r.default_branch),
            );
        }
        html.push_str("</table>\n");
    }
    html
}

/// AI work on feature branches before any config lands on the default branch.
fn html_in_flight(in_flight: &[&RepoResult], group_path: &str) -> String {
    let mut html = String::new();
    if !in_flight.is_empty() {
        html.push_str("<h2 id=\"in-flight\">In-flight (adoption pipeline)</h2>\n");
        html.push_str("<p class=\"sub\">AI work happening on feature branches — no config on the default branch yet.</p>\n");
        for r in in_flight {
            let short_path = short_path(&r.path, group_path);
            let branch = r
                .markers
                .branch_hits
                .first()
                .map(String::as_str)
                .unwrap_or("?");
            let last = if r.last_activity.is_empty() {
                "&ndash;".to_string()
            } else {
                esc(&r.last_activity)
            };
            let branch_url = sub_url(
                &r.web_url,
                &format!("/-/tree/{}", urlencoding::encode(branch)),
            );
            let _ = writeln!(
                html,
                "<div class=\"issue warn\"><b>{}</b> &mdash; branch <code>{}</code><div class=\"m\">Last activity {last} &middot; adoption pipeline: AI work in flight, expect config to land on default.</div></div>",
                link(&r.web_url, &esc(short_path)),
                link(&branch_url, &esc(branch)),
            );
        }
    }
    html
}

/// Heavy AI users with zero config.
fn html_invisible(invisible: &[&RepoResult], group_path: &str) -> String {
    let mut html = String::new();
    if !invisible.is_empty() {
        html.push_str("<h2 id=\"invisible\">Invisible usage (no config)</h2>\n");
        html.push_str("<p class=\"sub\">Devs adopted Claude on their own &mdash; the repo gives it no context. Cheapest win: add a CLAUDE.md.</p>\n");
        html.push_str(
            "<table>\n<tr><th>Repo</th><th>AI Commits</th><th>Who</th><th>Attribution</th></tr>\n",
        );
        for r in invisible {
            let short_path = short_path(&r.path, group_path);
            let m = &r.markers;
            let attribution = if m.ai_commits_default == 0 {
                "<span class=\"y\">squash-hidden (branches only)</span>"
            } else {
                "<span class=\"g\">visible on default</span>"
            };
            // Sample commit = clickable evidence under the repo name
            let sample = m
                .ai_sample
                .as_ref()
                .map(|(sha, subject)| {
                    let commit_url = sub_url(&r.web_url, &format!("/-/commit/{sha}"));
                    format!(
                        "<div class=\"m\">e.g. {}</div>",
                        link(&commit_url, &esc(&truncate_chars(subject, 64)))
                    )
                })
                .unwrap_or_default();
            let _ = writeln!(
                html,
                "<tr><td><b>{}</b>{sample}</td><td>{:.0}% ({}/{})</td><td>{}</td><td>{attribution}</td></tr>",
                link(&r.web_url, &esc(short_path)),
                m.ai_pct(),
                m.ai_commits,
                m.total_commits,
                who_html(m),
            );
        }
        html.push_str("</table>\n");
    }
    html
}

/// One box per quality flag; in-flight flags have their own section.
fn html_quality_flags(results: &[RepoResult], days: u32) -> String {
    let mut flag_boxes: Vec<String> = Vec::new();
    for r in results.iter() {
        let m = &r.markers;
        let repo = link(&r.web_url, &esc(&r.path));
        for flag in quality_flags(m) {
            match flag.as_str() {
                "stale config (30+ commits behind)" => flag_boxes.push(format!(
                    "<div class=\"issue risk\"><b>{repo} &mdash; stale config</b><div class=\"m\">CLAUDE.md last touched {} but {}+ commits since &mdash; refresh it.</div></div>\n",
                    esc(m.claude_md_last_touch.as_deref().map(|t| t.get(..10).unwrap_or(t)).unwrap_or("?")),
                    m.total_commits,
                )),
                "setup unused" => flag_boxes.push(format!(
                    "<div class=\"issue risk\"><b>{repo} &mdash; setup unused</b><div class=\"m\">.claude/agents present, 0 AI commits in {days}d.</div></div>\n"
                )),
                "no attribution" => flag_boxes.push(format!(
                    "<div class=\"issue warn\"><b>{repo} &mdash; no attribution</b><div class=\"m\">{} .tasks / {} .claude commits in {days}d but 0 AI-trailed commits &mdash; enable Co-Authored-By attribution for measurable adoption.</div></div>\n",
                    m.tasks_recent_commits, m.claude_recent_commits,
                )),
                "squash-hidden usage" => flag_boxes.push(format!(
                    "<div class=\"issue warn\"><b>{repo} &mdash; squash-hidden usage</b><div class=\"m\">{} AI-trailed commits{} on feature branches, 0 on default &mdash; squash strips attribution at merge.</div></div>\n",
                    m.ai_commits,
                    esc(&top_author_suffix(m)),
                )),
                "stub CLAUDE.md" => flag_boxes.push(format!(
                    "<div class=\"issue warn\"><b>{repo} &mdash; stub CLAUDE.md</b><div class=\"m\">{}B &mdash; add real project context.</div></div>\n",
                    m.claude_md_size,
                )),
                "bloated CLAUDE.md" => flag_boxes.push(format!(
                    "<div class=\"issue warn\"><b>{repo} &mdash; bloated CLAUDE.md</b><div class=\"m\">{} &mdash; keep it under {CLAUDE_MD_MAX_LINES} lines: what the repo is and its gotchas; move procedures into skills.</div></div>\n",
                    claude_md_extent(m),
                )),
                "secret in .mcp.json" => flag_boxes.push(format!(
                    "<div class=\"issue risk\"><b>{repo} &mdash; credential committed in .mcp.json</b><div class=\"m\">Reference an environment variable (<code>${{VAR}}</code>) instead &mdash; the file is shared and travels to cloud sessions.</div></div>\n"
                )),
                "unreviewed AI changes" => flag_boxes.push(format!(
                    "<div class=\"issue warn\"><b>{repo} &mdash; unreviewed AI changes</b><div class=\"m\">{} of {} AI-marked MRs merged without a reviewer or by their author &mdash; have someone review the intent of AI changes.</div></div>\n",
                    m.ai_mr_unreviewed, m.ai_mr_merged,
                )),
                "usage w/o config" => flag_boxes.push(format!(
                    "<div class=\"issue warn\"><b>{repo} &mdash; usage without config</b><div class=\"m\">{:.0}% AI commits{} but no CLAUDE.md &mdash; add one.</div></div>\n",
                    m.ai_pct(),
                    esc(&top_author_suffix(m)),
                )),
                // in-flight flags have their own section above
                _ => {}
            }
        }
    }
    let mut html = String::new();
    if !flag_boxes.is_empty() {
        html.push_str("<h2 id=\"flags\">Quality Flags</h2>\n");
        for b in &flag_boxes {
            html.push_str(b);
        }
    }
    html
}

/// Recommendations — same logic as the markdown scorecard.
fn html_recommendations(
    teams: &BTreeMap<String, TeamStats>,
    results: &[RepoResult],
    in_flight: usize,
) -> String {
    let mut recs: Vec<String> = Vec::new();
    // A committed credential outranks every adoption suggestion.
    let secret_count = flag_count(results, "secret in .mcp.json");
    if secret_count > 0 {
        recs.push(format!(
            "<div class=\"issue risk\"><b>{secret_count} repo(s) commit a credential in .mcp.json</b><div class=\"m\">Rotate it and switch to an environment reference.</div></div>\n"
        ));
    }
    for (name, s) in teams {
        if s.adopting == 0 && s.repos > 0 {
            let (pilot, pilot_url) = pilot_candidate(results, name)
                .map_or(("?", ""), |r| (r.path.as_str(), r.web_url.as_str()));
            recs.push(format!(
                "<div class=\"issue warn\"><b>{} team: 0 adoption</b><div class=\"m\">No markers across {} active repos &mdash; pilot candidate: <code>{}</code>.</div></div>\n",
                esc(name),
                s.repos,
                link(pilot_url, &esc(pilot)),
            ));
        }
    }
    let unreviewed = flag_count(results, "unreviewed AI changes");
    if unreviewed > 0 {
        recs.push(format!(
            "<div class=\"issue warn\"><b>{unreviewed} repo(s) merge AI-marked MRs without review</b><div class=\"m\">Require a reviewer other than the author.</div></div>\n"
        ));
    }
    let no_config_count = flag_count(results, "usage w/o config");
    if no_config_count > 0 {
        recs.push(format!(
            "<div class=\"issue warn\"><b>{no_config_count} repo(s) with AI commits but no CLAUDE.md</b><div class=\"m\">Quick win: add one.</div></div>\n"
        ));
    }
    let no_attribution_count = flag_count(results, "no attribution");
    if no_attribution_count > 0 {
        recs.push(format!(
            "<div class=\"issue warn\"><b>{no_attribution_count} repo(s) with agent activity but no commit attribution</b><div class=\"m\">Standardize Co-Authored-By trailers to measure adoption.</div></div>\n"
        ));
    }
    let squash_hidden_count = flag_count(results, "squash-hidden usage");
    if squash_hidden_count > 0 {
        recs.push(format!(
            "<div class=\"issue warn\"><b>{squash_hidden_count} repo(s) lose attribution at merge</b><div class=\"m\">Check squash settings or rely on MR descriptions.</div></div>\n"
        ));
    }
    if in_flight > 0 {
        recs.push(format!(
            "<div class=\"issue warn\"><b>{} repo(s) with AI work on feature branches</b><div class=\"m\">Adoption pipeline &mdash; support these teams so config lands on default.</div></div>\n",
            in_flight,
        ));
    }
    let mut html = String::from("<h2>Recommendations</h2>\n");
    if recs.is_empty() {
        html.push_str("<div class=\"issue ok\"><b>No recommendations</b><div class=\"m\">Adoption practices look healthy for this period.</div></div>\n");
    } else {
        for r in &recs {
            html.push_str(r);
        }
    }
    html
}

/// Dormant repos, collapsed — keeps the leadership view uncluttered.
fn html_dormant(dormant: &[DormantRepo], group_path: &str, dormant_days: u32) -> String {
    let mut html = String::new();
    if !dormant.is_empty() {
        let sorted = sorted_dormant(dormant);
        let _ = write!(
            html,
            "<details id=\"dormant\"><summary>Dormant repos ({}) &mdash; archive candidates</summary>\n<p>Inactive {dormant_days}+ days and not archived &mdash; consider archiving to reduce noise.</p>\n<table>\n<tr><th>Repo</th><th>Team</th><th>Last Activity</th></tr>\n",
            sorted.len(),
        );
        for d in &sorted {
            let short_path = short_path(&d.path, group_path);
            let last = if d.last_activity.is_empty() {
                "&ndash;".to_string()
            } else {
                esc(&d.last_activity)
            };
            let _ = writeln!(
                html,
                "<tr><td><b>{}</b></td><td>{}</td><td>{last}</td></tr>",
                link(&d.web_url, &esc(short_path)),
                esc(&d.team),
            );
        }
        html.push_str("</table>\n</details>\n");
    }
    html
}

fn html_methodology(days: u32, dormant_days: u32) -> String {
    format!(
        "<details id=\"methodology\"><summary>Methodology</summary><p><b>Developer adoption</b> is the people-based industry headline: distinct non-bot commit authors with at least one AI-trailed commit in the window, divided by distinct non-bot commit authors overall (union across repos and teams &mdash; a developer active in several repos counts once). Automation identities (<code>[bot]</code>, renovate, dependabot, CI) are excluded from both sides. <b>AI commit share</b> is commit-weighted: total AI-trailed commits / total commits across all scanned repos &mdash; unlike the per-repo averages it cannot be skewed by tiny repos. Both are <i>telemetry lower bounds</i>: trailers are the only visible signal, and squash-merges or disabled attribution hide real usage. <b>AI-Active</b> counts repos with config markers <i>or</i> any usage evidence &mdash; an AI-trailed commit on any branch (squash-hidden feature-branch usage counts), recent <code>.tasks</code> activity, or an AI-marked MR &mdash; so real adoption is not gated on config presence; <b>Configured</b> is the marker-based count (L1+). Levels: <b>L0</b> no AI tooling markers; <b>L1 Exploring</b> any config marker (CLAUDE.md, AGENTS.md, .cursorrules, .mcp.json); <b>L2 Practicing</b> CLAUDE.md plus shared workflow assets (commands, settings, MCP config, hooks, or an ADR log) &mdash; or agents configured but not yet used; <b>L3 Scaling</b> agents plus measurable usage (&ge;10% AI-trailed commits, recent <code>.tasks</code> activity, or AI-marked MR descriptions). Usage is measured across <i>all</i> branches over the last {days} days because squash-merge strips commit trailers from the default branch; MR descriptions and <code>.tasks</code>/<code>.claude</code> path activity count as first-class evidence. <b>In-flight</b> repos have AI-named feature branches but no config merged yet. Trajectory: &uarr; actively building (live AI branches or recent config/ADR maintenance), &rarr; steady use, &darr; markers present but unused and unmaintained. Attribution rate = share of adopting repos with usage evidence whose usage is visible via Co-Authored-By trailers. &ldquo;Who&rdquo; names the commit authors of trailed commits (top 3) and the AI tool parsed from the trailer itself; sample commits link to the evidence. Repos with no activity in {dormant_days} days are skipped as dormant and listed as archive candidates. A commit counts as AI-assisted only when a <code>Co-authored-by</code> trailer names an AI tool (by its email domain, or by name where the name cannot be a person's). <b>Not visible to a repository scan:</b> prompts and their content, chat or IDE use that never reaches a commit, and per-person usage outside git &mdash; endpoint tools see those; this report sees what landed in the code.</p></details>\n"
    )
}

#[cfg(test)]
mod tests {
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
            html.contains("id=\"ai-spend\"")
                && html.contains("<td>10.00</td>")
                && !html.contains('`')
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
        let msg = "feat: add widget\n\nCo-Authored-By: Claude Opus 4.7 (1M context) <noreply@anthropic.com>";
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
        let mr =
            |state: &str, desc: &str, reviewers: serde_json::Value, author: &str, merger: &str| {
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
}
