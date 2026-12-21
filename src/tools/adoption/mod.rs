//! AI-assisted development adoption scanner.
//!
//! Scans a GitLab group's repos — or one GitHub repository (ADR 094) — for AI tooling markers (CLAUDE.md, .claude/agents,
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

/// Reference-band caption shared by both renderers (kept identical so the
/// framing can't diverge between formats).
const BENCH_BANDS: &str = "Reference bands (directional, not a cited statistic): Nascent <15% \u{b7} Emerging 15\u{2013}29% \u{b7} Mainstream 30\u{2013}49% \u{b7} Advanced 50\u{2013}74% \u{b7} Leading \u{2265}75% developer adoption. The grade is a floor \u{2014} squash-hidden and local-only usage sit above it.";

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

/// "Keep it under 200 lines" — Anthropic's guidance on CLAUDE.md, which loads on
/// every request.
pub(crate) const CLAUDE_MD_MAX_LINES: usize = 200;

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

const SPEND_NOTE: &str = "From `AI-Cost` commit trailers (ai-spend / claude-token-trailers convention) on commits in the window; API list price, so on a subscription plan a measure of use rather than of billing. Only repos that stamp commits appear. Read per change, not as a per-person target.";

/// Who/what/sample behind the trailed commits, from data already fetched:
/// top authors (cap 3, count desc), distinct tool names from trailers (cap 3),
/// and the most recent trailed commit as (short_sha, subject) for an evidence link.
/// Commits arrive newest-first from the API, so the first match is the sample.
/// AI commit authors with counts, tools named, and one sample (sha, title).
type AiUsage = (Vec<(String, usize)>, Vec<String>, Option<(String, String)>);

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

impl Rollup<'_> {
    /// Give teams with dormant repos their count — including teams with nothing active.
    fn fold_dormant(&mut self, dormant: &[DormantRepo]) {
        for (team, count) in dormant_by_team(dormant) {
            self.teams.entry(team).or_default().dormant = count;
        }
    }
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

#[cfg(test)]
mod tests;

mod fetch;
mod github;
mod logic;
mod render;
mod render2;
pub use self::fetch::*;
pub use self::github::github_repo;
use self::github::{GitHub, scan_github};
pub(crate) use self::logic::*;
pub(crate) use self::render::*;
use self::render2::*;
