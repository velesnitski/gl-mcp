//! adoption: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// True when a branch name looks AI-related.
pub(crate) fn is_ai_branch(name: &str) -> bool {
    // Strip known false-positive phrases first so the remainder is judged on its own.
    let cleaned = AI_BRANCH_EXCLUDE_RE.replace_all(name, "");
    AI_BRANCH_RE.is_match(&cleaned)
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

/// Colour class (matches the report CSS: g/b/y/r) for a maturity tier.
pub(super) fn tier_css_class(tier: &str) -> &'static str {
    match tier {
        "Leading" | "Advanced" => "g",
        "Mainstream" => "b",
        "Emerging" => "y",
        _ => "r",
    }
}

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
pub(super) fn some_repos(paths: &[String], group_path: &str) -> String {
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
pub(super) fn claude_md_extent(m: &RepoMarkers) -> String {
    if m.claude_md_lines > 0 {
        format!("{} lines", m.claude_md_lines)
    } else {
        format!("{}KB", m.claude_md_size / 1024)
    }
}

/// True if `flags` contains `flag` (exact match).
pub(super) fn has_flag(flags: &[String], flag: &str) -> bool {
    flags.iter().any(|f| f == flag)
}

/// " (Top Author)" for flag detail lines, or "" when authors are unknown.
pub(super) fn top_author_suffix(m: &RepoMarkers) -> String {
    m.ai_authors
        .first()
        .map(|(name, _)| format!(" ({name})"))
        .unwrap_or_default()
}

/// Detect all AI adoption markers for a single repo. Never fails — a broken
/// repo just yields default (empty) markers so the group scan continues.
/// Record a non-Claude AI-assistant tool, deduped and capped at 4.
pub(super) fn push_other(m: &mut RepoMarkers, tool: &str) {
    if m.other_ai.len() < 4 && !m.other_ai.iter().any(|t| t == tool) {
        m.other_ai.push(tool.to_string());
    }
}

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
pub(super) fn is_ai_commit(msg: &str) -> bool {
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

pub(super) fn spend_tokens(n: u64) -> String {
    match n {
        n if n >= 1_000_000_000 => format!("{:.1}B", n as f64 / 1e9),
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.0}k", n as f64 / 1e3),
        n => n.to_string(),
    }
}

/// Repos whose commits carry `AI-Cost:` trailers, most expensive first.
pub(super) fn spend_sorted(results: &[RepoResult]) -> Vec<&RepoResult> {
    let mut v: Vec<&RepoResult> = results
        .iter()
        .filter(|r| r.markers.ai_spend_commits > 0)
        .collect();
    v.sort_by(|a, b| b.markers.ai_spend_cost.total_cmp(&a.markers.ai_spend_cost));
    v
}

pub(super) fn count_ai_commits(commits: &[Value]) -> usize {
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
pub(super) fn is_bot_author(name: &str) -> bool {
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
pub(super) fn collect_author_sets(commits: &[Value]) -> (Vec<String>, Vec<String>) {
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
pub(super) fn trailer_tool(msg: &str) -> Option<String> {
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

pub(super) fn ai_usage_details(commits: &[Value]) -> AiUsage {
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

/// Team = second path segment: `group/team/repo` → `team`; `group/repo` → `(root)`.
pub(super) fn team_of(path_with_namespace: &str) -> String {
    let segments: Vec<&str> = path_with_namespace.split('/').collect();
    if segments.len() >= 3 {
        segments[1].to_string()
    } else {
        "(root)".to_string()
    }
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

pub(super) fn pct(part: usize, whole: usize) -> f64 {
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

/// Adopting repos (L1+), level desc then AI share desc — the order both reports list them in.
pub(super) fn adopting_sorted(results: &[RepoResult]) -> Vec<&RepoResult> {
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
pub(super) fn pilot_candidate<'a>(results: &'a [RepoResult], team: &str) -> Option<&'a RepoResult> {
    results.iter().find(|r| r.team == team)
}

/// Repos carrying a quality flag.
pub(super) fn flag_count(results: &[RepoResult], flag: &str) -> usize {
    results
        .iter()
        .filter(|r| has_flag(&quality_flags(&r.markers), flag))
        .count()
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
pub(super) fn link(url: &str, text: &str) -> String {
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
pub(super) fn anchor(href: &str, text: &str) -> String {
    link(href, text)
}

/// `{web_url}{suffix}`, or empty when the project has no web_url (→ no link).
pub(super) fn sub_url(web_url: &str, suffix: &str) -> String {
    if web_url.is_empty() {
        String::new()
    } else if web_url.starts_with("https://github.com/") {
        // GitHub pages have no `/-/` segment, and merge requests are pull requests.
        let suffix = suffix.strip_prefix("/-").unwrap_or(suffix).replace(
            "/merge_requests?scope=all&state=merged",
            "/pulls?q=is%3Apr+is%3Amerged",
        );
        format!("{web_url}{suffix}")
    } else {
        format!("{web_url}{suffix}")
    }
}

/// First `max` chars of `s`, with an ellipsis when truncated.
pub(super) fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

/// HTML "Who" cell: "Name (n), Name2 (n)" plus the tool name(s) in muted gray.
pub(super) fn who_html(m: &RepoMarkers) -> String {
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
pub(super) fn markers_html(m: &RepoMarkers, web_url: &str, default_branch: &str) -> String {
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

/// Path relative to the scanned group, for display.
pub(super) fn short_path<'a>(path: &'a str, group_path: &str) -> &'a str {
    path.strip_prefix(group_path)
        .and_then(|p| p.strip_prefix('/'))
        .unwrap_or(path)
}

/// Instance origin (scheme://host) for team group links — derived from any
/// project's web_url; teams stay unlinked when no host is known.
pub(super) fn instance_origin(scan: &AdoptionScan) -> Option<String> {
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
