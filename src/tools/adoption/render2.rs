//! adoption: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Adopting repos: level desc, then AI share desc.
pub(super) fn html_adopting(results: &[RepoResult], group_path: &str) -> String {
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
pub(super) fn html_in_flight(in_flight: &[&RepoResult], group_path: &str) -> String {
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
pub(super) fn html_invisible(invisible: &[&RepoResult], group_path: &str) -> String {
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
pub(super) fn html_quality_flags(results: &[RepoResult], days: u32) -> String {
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
pub(super) fn html_recommendations(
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
pub(super) fn html_dormant(dormant: &[DormantRepo], group_path: &str, dormant_days: u32) -> String {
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

pub(super) fn html_methodology(days: u32, dormant_days: u32) -> String {
    format!(
        "<details id=\"methodology\"><summary>Methodology</summary><p><b>Developer adoption</b> is the people-based industry headline: distinct non-bot commit authors with at least one AI-trailed commit in the window, divided by distinct non-bot commit authors overall (union across repos and teams &mdash; a developer active in several repos counts once). Automation identities (<code>[bot]</code>, renovate, dependabot, CI) are excluded from both sides. <b>AI commit share</b> is commit-weighted: total AI-trailed commits / total commits across all scanned repos &mdash; unlike the per-repo averages it cannot be skewed by tiny repos. Both are <i>telemetry lower bounds</i>: trailers are the only visible signal, and squash-merges or disabled attribution hide real usage. <b>AI-Active</b> counts repos with config markers <i>or</i> any usage evidence &mdash; an AI-trailed commit on any branch (squash-hidden feature-branch usage counts), recent <code>.tasks</code> activity, or an AI-marked MR &mdash; so real adoption is not gated on config presence; <b>Configured</b> is the marker-based count (L1+). Levels: <b>L0</b> no AI tooling markers; <b>L1 Exploring</b> any config marker (CLAUDE.md, AGENTS.md, .cursorrules, .mcp.json); <b>L2 Practicing</b> CLAUDE.md plus shared workflow assets (commands, settings, MCP config, hooks, or an ADR log) &mdash; or agents configured but not yet used; <b>L3 Scaling</b> agents plus measurable usage (&ge;10% AI-trailed commits, recent <code>.tasks</code> activity, or AI-marked MR descriptions). Usage is measured across <i>all</i> branches over the last {days} days because squash-merge strips commit trailers from the default branch; MR descriptions and <code>.tasks</code>/<code>.claude</code> path activity count as first-class evidence. <b>In-flight</b> repos have AI-named feature branches but no config merged yet. Trajectory: &uarr; actively building (live AI branches or recent config/ADR maintenance), &rarr; steady use, &darr; markers present but unused and unmaintained. Attribution rate = share of adopting repos with usage evidence whose usage is visible via Co-Authored-By trailers. &ldquo;Who&rdquo; names the commit authors of trailed commits (top 3) and the AI tool parsed from the trailer itself; sample commits link to the evidence. Repos with no activity in {dormant_days} days are skipped as dormant and listed as archive candidates. A commit counts as AI-assisted only when a <code>Co-authored-by</code> trailer names an AI tool (by its email domain, or by name where the name cannot be a person's). <b>Not visible to a repository scan:</b> prompts and their content, chat or IDE use that never reaches a commit, and per-person usage outside git &mdash; endpoint tools see those; this report sees what landed in the code.</p></details>\n"
    )
}
