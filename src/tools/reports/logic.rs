//! reports: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

pub(super) fn dev_commits_card(all_commits: &[(String, DevCommit)]) -> String {
    let mut html = String::new();
    if !all_commits.is_empty() {
        html.push_str("<div class=\"card\">\n  <h2>Commits</h2>\n");
        for (proj_path, c) in all_commits {
            let short_proj = proj_path
                .rsplit('/')
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("/");
            let _ = write!(
                html,
                r#"  <div class="commit">
    <div class="cm-head">
      <span class="sha">{}</span>
      <span class="cm-msg">{}</span>
      <span class="proj-tag">{}</span>
      <span class="cm-time">{}</span>
    </div>
    <div style="margin:6px 0">
"#,
                c.short_sha,
                htmlescape(&c.title),
                htmlescape(&short_proj),
                c.time,
            );
            for f in &c.files {
                let new_badge = if f.is_new {
                    r#" <span class="badge b-new">NEW</span>"#
                } else {
                    ""
                };
                let _ = writeln!(
                    html,
                    r#"      <div class="file"><span class="fp">{}</span><span class="fs"><span class="add">+{}</span> <span class="del">-{}</span></span><span class="badge b-lang">{}</span>{}</div>"#,
                    htmlescape(&f.path),
                    f.additions,
                    f.deletions,
                    f.lang,
                    new_badge
                );
            }
            html.push_str("    </div>\n  </div>\n");
        }
        html.push_str("</div>\n");
    }
    html
}

/// Open MRs grouped by target branch, drafts separately.
pub(super) fn dev_mrs_card(mrs: &[Value], total_mr_merged: u64) -> String {
    let mut mrs_by_target: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    let mut draft_mrs: Vec<&Value> = Vec::new();
    for mr in mrs {
        if mr["draft"].as_bool().unwrap_or(false) {
            draft_mrs.push(mr);
        } else {
            let target = mr["target_branch"].as_str().unwrap_or("?").to_string();
            mrs_by_target.entry(target).or_default().push(mr);
        }
    }
    let mut html = String::new();
    if !mrs.is_empty() {
        let _ = write!(
            html,
            "<div class=\"card\">\n  <h2>Open Merge Requests &middot; {}</h2>\n",
            mrs.len()
        );

        for (target, target_mrs) in &mrs_by_target {
            let badge_class = if target.contains("RC") || target.contains("rc") {
                "b-rc"
            } else {
                "b-open"
            };
            // Branch names may contain `<` and `>`.
            let target_esc = htmlescape(target);
            let _ = write!(
                html,
                "  <div class=\"grp-title\">{} ({})</div>\n  <table>\n",
                target_esc,
                target_mrs.len()
            );
            for mr in target_mrs {
                let iid = mr["iid"].as_u64().unwrap_or(0);
                let title = mr["title"].as_str().unwrap_or("?");
                let _ = writeln!(
                    html,
                    "    <tr><td style=\"width:60px\">!{}</td><td>{}</td><td style=\"width:60px\"><span class=\"badge {}\">{}</span></td></tr>",
                    iid,
                    htmlescape(title),
                    badge_class,
                    target_esc
                );
            }
            html.push_str("  </table>\n");
        }

        if !draft_mrs.is_empty() {
            let _ = write!(
                html,
                "  <div class=\"grp-title\">Drafts ({})</div>\n  <table>\n",
                draft_mrs.len()
            );
            for mr in &draft_mrs {
                let iid = mr["iid"].as_u64().unwrap_or(0);
                let title = mr["title"].as_str().unwrap_or("?");
                let _ = writeln!(
                    html,
                    "    <tr><td style=\"width:60px\">!{}</td><td>{}</td><td style=\"width:60px\"><span class=\"badge b-draft\">Draft</span></td></tr>",
                    iid,
                    htmlescape(title)
                );
            }
            html.push_str("  </table>\n");
        }

        if mrs.len() > 5 {
            let _ = writeln!(
                html,
                "  <div class=\"alert\"><b>{} open MRs, {} merged.</b> Review bottleneck &mdash; consider assigning reviewers.</div>",
                mrs.len(),
                total_mr_merged
            );
        }

        html.push_str("</div>\n");
    }
    html
}

/// Automatic observations as (css class, pre-escaped HTML message).
pub(super) fn dev_observations(
    all_commits: &[(String, DevCommit)],
    events: &[Value],
    mrs: &[Value],
) -> Vec<(&'static str, String)> {
    let mut observations: Vec<(&'static str, String)> = Vec::new(); // (css_class, message)

    // 1. Self-merging detection
    let self_merged: Vec<&Value> = mrs
        .iter()
        .filter(|mr| {
            let author = mr["author"]["username"].as_str().unwrap_or("");
            let merger = mr["merged_by"]["username"]
                .as_str()
                .or_else(|| mr["merge_user"]["username"].as_str())
                .unwrap_or("");
            !merger.is_empty() && author == merger
        })
        .collect();
    if !self_merged.is_empty() {
        observations.push(("obs-yellow", format!(
            "&#9888; <b>Self-merging:</b> {} MR(s) merged by their own author. Consider requiring external review.",
            self_merged.len()
        )));
    }

    // 2. Branch naming issues
    let branch_typos: &[(&str, &str)] = &[
        ("hitfix", "hotfix"),
        ("hotifx", "hotfix"),
        ("hofix", "hotfix"),
        ("relaese", "release"),
        ("relase", "release"),
        ("rlease", "release"),
        ("feaure", "feature"),
        ("featrue", "feature"),
        ("faeture", "feature"),
        ("bugifx", "bugfix"),
        ("bufgix", "bugfix"),
    ];
    let mut found_typos: Vec<(String, String)> = Vec::new();
    for (_, c) in all_commits {
        for (typo, correct) in branch_typos {
            if c.title.to_lowercase().contains(typo) {
                found_typos.push((typo.to_string(), correct.to_string()));
            }
        }
    }
    if !found_typos.is_empty() {
        // `dedup` alone only drops adjacent repeats; the list is in commit order.
        let mut seen = std::collections::BTreeSet::new();
        found_typos.retain(|t| seen.insert(t.clone()));
        let details: Vec<String> = found_typos
            .iter()
            .map(|(t, c)| format!("\"{}\" &rarr; \"{}\"", t, c))
            .collect();
        observations.push((
            "obs-red",
            format!(
                "&#10060; <b>Branch naming typos:</b> {}",
                details.join(", ")
            ),
        ));
    }

    // 3. Test coverage indicator
    let commits_with_tests = all_commits
        .iter()
        .filter(|(_, c)| {
            c.files.iter().any(|f| {
                f.path.contains("tests/")
                    || f.path.contains("test/")
                    || f.path.contains("_test.")
                    || f.path.ends_with("_test.go")
                    || f.path.ends_with("Test.php")
                    || f.path.ends_with("Test.java")
            })
        })
        .count();
    let total_commit_count = all_commits.len();
    if total_commit_count > 0 {
        let pct = (commits_with_tests as f64 / total_commit_count as f64 * 100.0) as u32;
        let (css, icon) = if pct >= 30 {
            ("obs-green", "&#9989;")
        } else if pct >= 10 {
            ("obs-yellow", "&#9888;")
        } else {
            ("obs-red", "&#10060;")
        };
        observations.push((
            css,
            format!(
                "{} <b>Test coverage:</b> {} of {} commits include test files ({}%)",
                icon, commits_with_tests, total_commit_count, pct
            ),
        ));
    }

    // 4. Weekend/off-hours work (using events which have full timestamps)
    let mut weekend_count = 0u32;
    let mut offhours_count = 0u32;
    for event in events {
        if let Some(ts_str) = event["created_at"].as_str()
            && let Ok(dt) = chrono::DateTime::parse_from_rfc3339(ts_str)
        {
            use chrono::Datelike;
            use chrono::Timelike;
            let wd = dt.weekday();
            if wd == chrono::Weekday::Sat || wd == chrono::Weekday::Sun {
                weekend_count += 1;
            }
            let hour = dt.hour();
            if !(7..22).contains(&hour) {
                offhours_count += 1;
            }
        }
    }
    if weekend_count > 0 {
        observations.push((
            "obs-yellow",
            format!(
                "&#9888; <b>Weekend work:</b> {} event(s) on Saturday/Sunday",
                weekend_count
            ),
        ));
    }
    if offhours_count > 0 {
        observations.push((
            "obs-yellow",
            format!(
                "&#9888; <b>Off-hours work:</b> {} event(s) before 7am or after 10pm",
                offhours_count
            ),
        ));
    }

    // 5. Ticket reference rate
    let commits_with_tickets = all_commits
        .iter()
        .filter(|(_, c)| has_ticket_ref(&c.title))
        .count();
    if total_commit_count > 0 {
        let pct = (commits_with_tickets as f64 / total_commit_count as f64 * 100.0) as u32;
        let (css, icon) = if pct >= 70 {
            ("obs-green", "&#9989;")
        } else if pct >= 40 {
            ("obs-yellow", "&#9888;")
        } else {
            ("obs-red", "&#10060;")
        };
        observations.push((
            css,
            format!(
                "{} <b>Ticket references:</b> {} of {} commits reference tickets ({}%)",
                icon, commits_with_tickets, total_commit_count, pct
            ),
        ));
    }

    // 6. High output flag
    if total_commit_count > 50 {
        observations.push((
            "obs-green",
            format!(
                "&#128293; <b>High output:</b> {} commits in the period",
                total_commit_count
            ),
        ));
    }

    // 7. No review flag — MRs with 0 external reviews
    let no_review_mrs: Vec<&Value> = mrs
        .iter()
        .filter(|mr| {
            let reviewers = mr["reviewers"].as_array().map(|a| a.len()).unwrap_or(0);
            reviewers == 0
        })
        .collect();
    if !no_review_mrs.is_empty() && !mrs.is_empty() {
        let pct = (no_review_mrs.len() as f64 / mrs.len() as f64 * 100.0) as u32;
        if pct > 30 {
            observations.push(("obs-red", format!(
                "&#10060; <b>No reviewers assigned:</b> {} of {} open MRs have no reviewers ({}%)",
                no_review_mrs.len(), mrs.len(), pct
            )));
        }
    }
    observations
}

/// Last `max` characters of `s`, prefixed with "..." when cut. Counts characters, not
/// bytes: slicing at a byte offset panics when it lands inside a multi-byte character,
/// which a non-ASCII file name makes likely.
pub(crate) fn tail_ellipsis(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_owned();
    }
    let tail: String = s.chars().skip(n - (max - 3)).collect();
    format!("...{tail}")
}

/// Rule hits across all files, most frequent first (ties by rule id).
pub(super) fn issue_counts(metrics: &[FileMetricsPub]) -> Vec<((String, String), usize)> {
    let mut counts: std::collections::BTreeMap<(String, String), usize> =
        std::collections::BTreeMap::new();
    for m in metrics {
        for (rule_id, name) in &m.violation_details {
            *counts.entry((rule_id.clone(), name.clone())).or_insert(0) += 1;
        }
    }
    let mut sorted: Vec<_> = counts.into_iter().collect();
    sorted.sort_by_key(|x| std::cmp::Reverse(x.1));
    sorted
}

pub(super) fn rp_cards(
    avg_score: f64,
    total_files: usize,
    total_source: usize,
    repo_size: u64,
    contributors: usize,
    recent_commits: usize,
) -> String {
    let mut html = String::from("<div class=\"grid\">\n");
    let _ = writeln!(
        html,
        "  <div class=\"card\"><div class=\"card-t\">Avg Quality</div><div class=\"card-v{}\">{:.0}/100</div></div>",
        if avg_score >= 75.0 {
            " g"
        } else if avg_score >= 60.0 {
            " y"
        } else {
            " r"
        },
        avg_score,
    );
    let _ = writeln!(
        html,
        "  <div class=\"card\"><div class=\"card-t\">Total Files</div><div class=\"card-v\">{total_files}</div><div class=\"card-s\">{total_source} source</div></div>",
    );
    let _ = writeln!(
        html,
        "  <div class=\"card\"><div class=\"card-t\">Repo Size</div><div class=\"card-v\">{}</div></div>",
        format_size(repo_size),
    );
    let _ = writeln!(
        html,
        "  <div class=\"card\"><div class=\"card-t\">Contributors</div><div class=\"card-v\">{}</div></div>",
        contributors,
    );
    let _ = writeln!(
        html,
        "  <div class=\"card\"><div class=\"card-t\">Commits (14d)</div><div class=\"card-v\">{}</div></div>",
        recent_commits,
    );
    html.push_str("</div>\n");
    html
}

pub(super) fn rp_grade_distribution(all_metrics: &[FileMetricsPub]) -> String {
    let mut html = String::new();
    let total_analyzed = all_metrics.len();
    let [grade_a, grade_b, grade_c, grade_d, grade_f] =
        Grade::ALL.map(|g| all_metrics.iter().filter(|m| m.grade == g).count());
    if total_analyzed > 0 {
        html.push_str("<h2>Grade Distribution</h2>\n");
        let max_grade = *[grade_a, grade_b, grade_c, grade_d, grade_f]
            .iter()
            .max()
            .unwrap_or(&1);
        let bar_max = 300; // max bar width in px

        for (label, count, color) in [
            ("A", grade_a, "#3fb950"),
            ("B", grade_b, "#58a6ff"),
            ("C", grade_c, "#d29922"),
            ("D", grade_d, "#f85149"),
            ("F", grade_f, "#f85149"),
        ] {
            let width = (count * bar_max).checked_div(max_grade).unwrap_or(0);
            let pct = count as f64 / total_analyzed as f64 * 100.0;
            let _ = writeln!(
                html,
                "<div style=\"margin:6px 0;display:flex;align-items:center;gap:10px\"><span style=\"width:24px;font-weight:700;color:{color}\">{label}</span><span class=\"bar\" style=\"width:{width}px;background:{color}\"></span><span style=\"color:#8b949e;font-size:13px\">{count} ({pct:.0}%)</span></div>"
            );
        }
    }
    html
}

pub(super) fn rp_languages(langs: &Value) -> String {
    let mut html = String::new();
    if let Some(obj) = langs.as_object()
        && !obj.is_empty()
    {
        html.push_str("<h2>Language Breakdown</h2>\n");
        let mut lang_entries: Vec<(&String, f64)> = obj
            .iter()
            .filter_map(|(k, v)| v.as_f64().map(|pct| (k, pct)))
            .collect();
        lang_entries.sort_by(|a, b| b.1.total_cmp(&a.1));

        let lang_colors = [
            "#58a6ff", "#3fb950", "#d29922", "#f85149", "#bc8cff", "#f78166", "#7ee787", "#79c0ff",
        ];
        for (i, (lang, pct)) in lang_entries.iter().enumerate() {
            let color = lang_colors.get(i).unwrap_or(&"#8b949e");
            let width = (*pct * 3.0) as u32; // 100% = 300px
            let _ = writeln!(
                html,
                "<div style=\"margin:6px 0;display:flex;align-items:center;gap:10px\"><span style=\"width:100px;text-align:right;font-size:13px\">{}</span><span class=\"bar\" style=\"width:{width}px;background:{color}\"></span><span style=\"color:#8b949e;font-size:13px\">{pct:.1}%</span></div>",
                htmlescape(lang),
            );
        }
    }
    html
}

pub(super) fn rp_file_table(all_metrics: &[FileMetricsPub], total_source: usize) -> String {
    let mut html = String::new();
    let total_analyzed = all_metrics.len();
    if !all_metrics.is_empty() {
        html.push_str("<h2>File Quality</h2>\n");
        let _ = writeln!(
            html,
            "<div class=\"sub\">{total_analyzed} of {total_source} source files analyzed</div>"
        );
        html.push_str("<table>\n<tr><th>File</th><th>Lines</th><th>Functions</th><th>Max Nesting</th><th>Violations</th><th>Score</th><th>Grade</th></tr>\n");

        for m in all_metrics {
            let short_path = tail_ellipsis(&m.path, 60);
            let grade_style = match m.grade {
                Grade::A => "color:#3fb950;font-weight:700",
                Grade::B => "color:#58a6ff;font-weight:700",
                Grade::C => "color:#d29922;font-weight:700",
                Grade::D | Grade::F => "color:#f85149;font-weight:700",
            };
            let _ = writeln!(
                html,
                "<tr><td title=\"{}\">{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td style=\"{}\">{}</td></tr>",
                htmlescape(&m.path),
                htmlescape(&short_path),
                m.total_lines,
                m.functions,
                m.max_nesting,
                m.violations,
                m.score,
                grade_style,
                m.grade,
            );
        }
        html.push_str("</table>\n");
    }
    html
}

pub(super) fn rp_top_issues(issues: &[((String, String), usize)]) -> String {
    let mut html = String::new();
    if !issues.is_empty() {
        html.push_str("<h2>Top Issues</h2>\n");
        for ((rule_id, name), count) in issues.iter().take(15) {
            let border_class = if *count > 10 {
                "risk"
            } else if *count > 3 {
                "warn"
            } else {
                "ok"
            };
            let _ = writeln!(
                html,
                "<div class=\"issue {border_class}\"><b>[{rule_id}] {}</b><div class=\"m\">{count} occurrences across analyzed files</div></div>",
                htmlescape(name),
            );
        }
    }
    html
}

pub(super) fn rp_binary_files(binary_files: &[String]) -> String {
    let mut html = String::new();
    if !binary_files.is_empty() {
        let _ = writeln!(html, "<h2>Binary Files ({})</h2>", binary_files.len());
        html.push_str("<div class=\"issue warn\"><b>Binary files detected in repository</b><div class=\"m\">Consider using Git LFS for binary assets to keep repository size small.</div></div>\n");
        html.push_str("<table>\n<tr><th>File Path</th></tr>\n");
        for f in binary_files.iter().take(30) {
            let _ = writeln!(html, "<tr><td>{}</td></tr>", htmlescape(f));
        }
        if binary_files.len() > 30 {
            let _ = writeln!(
                html,
                "<tr><td>...and {} more</td></tr>",
                binary_files.len() - 30
            );
        }
        html.push_str("</table>\n");
    }
    html
}

pub(super) fn rp_commit_quality(
    c: &CommitStats,
    failing_messages: &[(String, String, Vec<String>)],
) -> String {
    let CommitStats {
        total: commit_total,
        conventional: conventional_pass,
        ticket: ticket_pass,
        length: length_pass,
    } = *c;
    let (conv_pct, ticket_pct, length_pct) = (
        c.pct(conventional_pass),
        c.pct(ticket_pass),
        c.pct(length_pass),
    );
    let mut html = String::from("<h2>Commit Quality</h2>\n");
    if commit_total > 0 {
        let _ = writeln!(
            html,
            "<div class=\"sub\">{commit_total} non-merge commits in the last 14 days</div>"
        );
        html.push_str("<table>\n<tr><th>Check</th><th>Pass</th><th>Fail</th><th>%</th></tr>\n");
        let _ = writeln!(
            html,
            "<tr><td>Conventional format</td><td class=\"g\">{conventional_pass}</td><td class=\"r\">{}</td><td{}>{conv_pct:.0}%</td></tr>",
            commit_total - conventional_pass,
            if conv_pct >= 80.0 { "" } else { " class=\"r\"" },
        );
        let _ = writeln!(
            html,
            "<tr><td>Ticket reference</td><td class=\"g\">{ticket_pass}</td><td class=\"r\">{}</td><td{}>{ticket_pct:.0}%</td></tr>",
            commit_total - ticket_pass,
            if ticket_pct >= 80.0 {
                ""
            } else {
                " class=\"r\""
            },
        );
        let _ = writeln!(
            html,
            "<tr><td>Subject length &lt;72</td><td class=\"g\">{length_pass}</td><td class=\"r\">{}</td><td{}>{length_pct:.0}%</td></tr>",
            commit_total - length_pass,
            if length_pct >= 80.0 {
                ""
            } else {
                " class=\"r\""
            },
        );
        html.push_str("</table>\n");

        if !failing_messages.is_empty() {
            let _ = writeln!(
                html,
                "<h2>Failing Commit Messages ({})</h2>",
                failing_messages.len()
            );
            html.push_str("<table>\n<tr><th>SHA</th><th>Subject</th><th>Issues</th></tr>\n");
            for (sha, subject, issues) in failing_messages.iter().take(20) {
                let short_subject: String = subject.chars().take(50).collect();
                let _ = writeln!(
                    html,
                    "<tr><td><code>{}</code></td><td>{}</td><td class=\"r\">{}</td></tr>",
                    htmlescape(sha),
                    htmlescape(&short_subject),
                    issues.join(", "),
                );
            }
            if failing_messages.len() > 20 {
                let _ = writeln!(
                    html,
                    "<tr><td colspan=\"3\">...and {} more</td></tr>",
                    failing_messages.len() - 20
                );
            }
            html.push_str("</table>\n");
        }
    } else {
        html.push_str("<div class=\"sub\">No non-merge commits in the last 14 days.</div>\n");
    }
    html
}

pub(super) fn rp_contributors(contributors: &[Value]) -> String {
    let mut html = String::new();
    if !contributors.is_empty() {
        html.push_str("<h2>Contributors</h2>\n");
        html.push_str(
            "<table>\n<tr><th>Name</th><th>Commits</th><th>Additions</th><th>Deletions</th></tr>\n",
        );
        for c in contributors.iter().take(20) {
            let name = c["name"].as_str().unwrap_or("?");
            let commits_count = c["commits"].as_u64().unwrap_or(0);
            let additions = c["additions"].as_u64().unwrap_or(0);
            let deletions = c["deletions"].as_u64().unwrap_or(0);
            let _ = writeln!(
                html,
                "<tr><td>{}</td><td>{commits_count}</td><td class=\"g\">+{additions}</td><td class=\"r\">-{deletions}</td></tr>",
                htmlescape(name),
            );
        }
        if contributors.len() > 20 {
            let _ = writeln!(
                html,
                "<tr><td colspan=\"4\">...and {} more</td></tr>",
                contributors.len() - 20
            );
        }
        html.push_str("</table>\n");
    }
    html
}

pub(super) fn rp_recommendations(
    all_metrics: &[FileMetricsPub],
    binary_files: &[String],
    c: &CommitStats,
    issues: &[((String, String), usize)],
) -> String {
    let CommitStats {
        total: commit_total,
        conventional: conventional_pass,
        ticket: ticket_pass,
        ..
    } = *c;
    let (conv_pct, ticket_pct) = (c.pct(conventional_pass), c.pct(ticket_pass));
    let mut html = String::from("<h2>Recommendations</h2>\n");
    let mut rec_count = 0;

    let bad_files: Vec<_> = all_metrics.iter().filter(|m| m.score < 60).collect();
    if !bad_files.is_empty() {
        for m in bad_files.iter().take(10) {
            let short = m.path.rsplit('/').next().unwrap_or(&m.path);
            let reason = if m.total_lines > 300 {
                format!(
                    "Grade {}, {} lines &mdash; needs splitting",
                    m.grade, m.total_lines
                )
            } else {
                format!(
                    "Grade {}, {} violations &mdash; needs cleanup",
                    m.grade, m.violations
                )
            };
            let _ = writeln!(
                html,
                "<div class=\"issue risk\"><b>{}</b><div class=\"m\">{reason}</div></div>",
                htmlescape(short),
            );
            rec_count += 1;
        }
    }

    if !binary_files.is_empty() {
        let _ = writeln!(
            html,
            "<div class=\"issue warn\"><b>{} binary files in repository</b><div class=\"m\">Move to Git LFS or generate via CI to reduce repo size.</div></div>",
            binary_files.len(),
        );
        rec_count += 1;
    }

    if commit_total > 0 && ticket_pct < 50.0 {
        let _ = writeln!(
            html,
            "<div class=\"issue warn\"><b>Low ticket reference rate ({ticket_pct:.0}%)</b><div class=\"m\">Only {ticket_pass}/{commit_total} commits reference a ticket. Enforce ticket IDs in commit messages.</div></div>"
        );
        rec_count += 1;
    }

    if commit_total > 0 && conv_pct < 50.0 {
        let _ = writeln!(
            html,
            "<div class=\"issue warn\"><b>Low conventional commit rate ({conv_pct:.0}%)</b><div class=\"m\">Only {conventional_pass}/{commit_total} commits use conventional format. Consider adopting commitlint.</div></div>"
        );
        rec_count += 1;
    }

    // Check for force unwraps in issues
    let force_unwrap_count: usize = issues
        .iter()
        .filter(|((_, name), _)| {
            name.to_lowercase().contains("force unwrap")
                || name.to_lowercase().contains("force cast")
        })
        .map(|(_, c)| *c)
        .sum();
    if force_unwrap_count > 0 {
        let _ = writeln!(
            html,
            "<div class=\"issue risk\"><b>{force_unwrap_count} force unwraps/casts detected</b><div class=\"m\">Replace with safe alternatives (guard let, if let, as?) to prevent runtime crashes.</div></div>"
        );
        rec_count += 1;
    }

    if rec_count == 0 {
        html.push_str("<div class=\"issue ok\"><b>No critical issues detected</b><div class=\"m\">Project quality looks healthy.</div></div>\n");
    }
    html
}

pub(crate) fn htmlescape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        // Not needed by any current template (none quotes attributes with '), but
        // the escaper should not depend on how a future template is written.
        .replace('\'', "&#39;")
}
