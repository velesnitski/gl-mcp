//! HTML report generation for developer daily activity.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use crate::tools::commits;
use crate::tools::commits::detect_language;
use crate::tools::lint::{
    FileMetricsPub, Grade, compute_file_metrics, has_ticket_ref, validate_commit_message,
};
use crate::tools::repository::format_size;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Shared print CSS + export button for all HTML reports.
pub(crate) const PRINT_CSS: &str = r#"
@media print {
  body { background: #fff !important; color: #000 !important; padding: 16px !important; }
  h1, h2 { color: #000 !important; border-color: #ccc !important; }
  .card { border-color: #ddd !important; background: #f8f8f8 !important; }
  .card-t { color: #666 !important; }
  .card-v, .card-s { color: #000 !important; }
  .g, .b { color: #1a7f37 !important; }
  .r { color: #cf222e !important; }
  .y { color: #9a6700 !important; }
  .sub, .m, .issue .m { color: #666 !important; }
  th { background: #f0f0f0 !important; color: #333 !important; border-color: #ccc !important; }
  td { border-color: #ddd !important; color: #000 !important; }
  .issue { background: #f8f8f8 !important; border-color: #ddd !important; }
  .risk { border-left-color: #cf222e !important; }
  .warn { border-left-color: #9a6700 !important; }
  .ok { border-left-color: #1a7f37 !important; }
  .bar { print-color-adjust: exact; -webkit-print-color-adjust: exact; }
  footer { color: #999 !important; border-color: #ddd !important; }
  footer a { color: #666 !important; }
  .no-print { display: none !important; }
  @page { margin: 1cm; }
}
"#;

pub(crate) const EXPORT_BUTTON: &str = r#"<div class="no-print" style="position:fixed;top:16px;right:16px;z-index:100">
<button onclick="window.print()" style="background:#238636;color:#fff;border:none;padding:8px 16px;border-radius:6px;font-size:13px;font-weight:600;cursor:pointer">Export PDF</button>
</div>"#;

/// Generate a full HTML daily report for a developer.
pub async fn generate_dev_report(
    client: &GitLabClient,
    username: &str,
    hours: u32,
    project_filter: &str,
) -> Result<String> {
    // 1. Resolve user
    let users: Vec<Value> = client.get("/users", &[("username", username)]).await?;

    let user = users
        .first()
        .ok_or_else(|| Error::NotFound(format!("User @{username} not found")))?;
    let user_id = user["id"]
        .as_u64()
        .ok_or(Error::UserInput("User has no ID".into()))?;
    let display_name = user["name"].as_str().unwrap_or(username);

    // 2. Fetch events
    let since = chrono::Utc::now() - chrono::Duration::hours(hours as i64);
    let events = commits::fetch_user_events(client, user_id, since.timestamp()).await?;

    // 3. Collect project IDs and resolve names
    let mut project_ids: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    for e in &events {
        if let Some(pid) = e["project_id"].as_u64() {
            project_ids.insert(pid);
        }
    }
    let project_names = commits::resolve_project_names(client, &project_ids).await;

    // 4. Aggregate events by project
    struct ProjectStats {
        pushes: u64,
        commits: u64,
        merges: u64,
        mr_opened: u64,
        mr_merged: u64,
        mr_approved: u64,
    }
    let mut by_project: BTreeMap<u64, ProjectStats> = BTreeMap::new();
    let mut _total_commits: u64 = 0;
    let mut total_additions: u64 = 0;
    let mut total_deletions: u64 = 0;
    let mut _total_mr_opened: u64 = 0;
    let mut total_mr_merged: u64 = 0;

    for event in &events {
        let pid = event["project_id"].as_u64().unwrap_or(0);
        let action = event["action_name"].as_str().unwrap_or("");
        let target_type = event["target_type"].as_str().unwrap_or("");
        let stats = by_project.entry(pid).or_insert(ProjectStats {
            pushes: 0,
            commits: 0,
            merges: 0,
            mr_opened: 0,
            mr_merged: 0,
            mr_approved: 0,
        });

        if action == "pushed to" || action == "pushed new" {
            let raw = event["push_data"]["commit_count"].as_u64().unwrap_or(1);
            let is_merge = raw > 20;
            stats.pushes += 1;
            stats.commits += if is_merge { 1 } else { raw };
            if is_merge {
                stats.merges += 1;
            }
            _total_commits += if is_merge { 1 } else { raw };
        } else if target_type == "MergeRequest" {
            match action {
                "opened" => {
                    stats.mr_opened += 1;
                    _total_mr_opened += 1;
                }
                "accepted" => {
                    stats.mr_merged += 1;
                    total_mr_merged += 1;
                }
                "approved" => {
                    stats.mr_approved += 1;
                }
                _ => {}
            }
        }
    }

    // 5. For each active project, fetch recent commits by this author and their diffs
    const MAX_COMMITS: usize = 50;
    const MAX_PROJECTS: usize = 10;

    let mut all_commits: Vec<(String, DevCommit)> = Vec::new(); // (project_path, commit)
    let mut all_files: u64 = 0;
    let mut projects_processed: usize = 0;

    let since_str = since.to_rfc3339();
    for (&pid, _stats) in &by_project {
        if projects_processed >= MAX_PROJECTS {
            break;
        }
        let proj_path = project_names
            .get(&pid)
            .cloned()
            .unwrap_or_else(|| pid.to_string());

        if !project_filter.is_empty() && !proj_path.contains(project_filter) {
            continue;
        }

        // Fetch commits (paginated to get all commits in the period)
        let encoded = urlencoding::encode(&proj_path);
        let commits_data: Vec<Value> = client
            .get_all_pages(
                &format!("/projects/{encoded}/repository/commits"),
                &[("since", since_str.as_str())],
                20,
            )
            .await
            .or_default_logged();

        let author_lower = display_name.to_lowercase();
        let user_commits: Vec<&Value> = commits_data
            .iter()
            .filter(|c| {
                let name = c["author_name"].as_str().unwrap_or("").to_lowercase();
                let email = c["author_email"].as_str().unwrap_or("").to_lowercase();
                name.contains(&username.to_lowercase())
                    || name.contains(&author_lower)
                    || email.contains(&username.to_lowercase())
            })
            .collect();

        projects_processed += 1;

        for commit in &user_commits {
            if all_commits.len() >= MAX_COMMITS {
                break;
            }
            let sha = commit["id"].as_str().unwrap_or("").to_string();
            let short_sha = commit["short_id"].as_str().unwrap_or("?").to_string();
            let title = commit["title"].as_str().unwrap_or("?").to_string();
            let time = commit["created_at"].as_str().unwrap_or("?").to_string();
            // HH:MM of an RFC 3339 timestamp; anything shorter is shown as-is.
            let time_short = time
                .get(11..16)
                .filter(|_| time.len() > 16)
                .unwrap_or(&time)
                .to_string();

            // Fetch diff
            let diffs: Vec<Value> = client
                .get(
                    &format!("/projects/{encoded}/repository/commits/{sha}/diff"),
                    &[],
                )
                .await
                .or_default_logged();

            let mut files = Vec::new();
            let mut c_add: u64 = 0;
            let mut c_del: u64 = 0;

            for diff in &diffs {
                let path = diff["new_path"].as_str().unwrap_or("?").to_string();
                let diff_text = diff["diff"].as_str().unwrap_or("");
                let is_new = diff["new_file"].as_bool().unwrap_or(false);
                let lang = commits::detect_language(&path).to_string();

                let mut add: u64 = 0;
                let mut del: u64 = 0;
                for line in diff_text.lines() {
                    if line.starts_with('+') && !line.starts_with("+++") {
                        add += 1;
                    }
                    if line.starts_with('-') && !line.starts_with("---") {
                        del += 1;
                    }
                }
                c_add += add;
                c_del += del;
                all_files += 1;

                files.push(DevFile {
                    path,
                    additions: add,
                    deletions: del,
                    is_new,
                    lang,
                });
            }

            total_additions += c_add;
            total_deletions += c_del;

            all_commits.push((
                proj_path.clone(),
                DevCommit {
                    short_sha,
                    title,
                    time: time_short,
                    files,
                },
            ));
        }
    }

    // 6. Fetch open MRs by author
    let mrs: Vec<Value> = client
        .get(
            "/merge_requests",
            &[
                ("author_username", username),
                ("state", "opened"),
                ("per_page", "50"),
                ("scope", "all"),
            ],
        )
        .await
        .or_default_logged();

    Ok(render_dev_report(DevReportData {
        username,
        display_name,
        hours,
        events,
        project_count: project_ids.len(),
        total_additions,
        total_deletions,
        total_mr_merged,
        all_commits,
        all_files,
        mrs,
    }))
}

/// A commit in the developer report.
pub(crate) struct DevCommit {
    pub short_sha: String,
    pub title: String,
    /// HH:MM
    pub time: String,
    pub files: Vec<DevFile>,
}

pub(crate) struct DevFile {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
    pub is_new: bool,
    pub lang: String,
}

/// Everything the developer report shows, gathered by `generate_dev_report`.
pub(crate) struct DevReportData<'a> {
    pub username: &'a str,
    pub display_name: &'a str,
    pub hours: u32,
    pub events: Vec<Value>,
    pub project_count: usize,
    pub total_additions: u64,
    pub total_deletions: u64,
    pub total_mr_merged: u64,
    /// (project path, commit)
    pub all_commits: Vec<(String, DevCommit)>,
    pub all_files: u64,
    /// Open MRs by the developer.
    pub mrs: Vec<Value>,
}

/// Printable HTML daily report for one developer.
///
/// Pure: data in, report out — split from the async tool so the logic is
/// verified on plain values instead of through the network calls that feed it.
pub(crate) fn render_dev_report(d: DevReportData<'_>) -> String {
    let DevReportData {
        username,
        display_name,
        hours,
        events,
        project_count,
        total_additions,
        total_deletions,
        total_mr_merged,
        all_commits,
        all_files,
        mrs,
    } = d;
    // GitLab display names are free text.
    let (display_name, username) = (htmlescape(display_name), htmlescape(username));
    let date_str = chrono::Utc::now().format("%A, %d %B %Y").to_string();
    let period_label = if hours <= 24 {
        "Today".to_string()
    } else {
        format!("Last {}h", hours)
    };

    let mut html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>{display_name} — {date_str}</title>
<style>
{DEV_REPORT_CSS}{PRINT_CSS}
</style>
</head>
<body>
{EXPORT_BUTTON}
<div class="c">

<div class="hdr">
  <h1>{display_name}</h1>
  <div class="sub">@{username} &middot; {period_label} &middot; {date_str}</div>
  <div class="stats">
    <div class="stat"><b>{}</b><small>Commits</small></div>
    <div class="stat"><b>+{} / -{}</b><small>Lines</small></div>
    <div class="stat"><b>{}</b><small>Files</small></div>
    <div class="stat"><b>{}</b><small>Open MRs</small></div>
    <div class="stat"><b>{}</b><small>Merged</small></div>
    <div class="stat"><b>{}</b><small>Projects</small></div>
  </div>
</div>
"#,
        all_commits.len(),
        total_additions,
        total_deletions,
        all_files,
        mrs.len(),
        total_mr_merged,
        project_count
    );

    html.push_str(&dev_commits_card(&all_commits));
    html.push_str(&dev_mrs_card(&mrs, total_mr_merged));
    let observations = dev_observations(&all_commits, &events, &mrs);
    if !observations.is_empty() {
        html.push_str("<div class=\"card\">\n  <h2>Observations</h2>\n");
        for (css, msg) in &observations {
            let _ = writeln!(html, "  <div class=\"obs {}\">{}</div>", css, msg);
        }
        html.push_str("</div>\n");
    }

    // Footer
    let _ = write!(
        html,
        r#"<div class="foot">made with &lt;3 by Alex Velesnitski &middot; gl-mcp + Claude &middot; {date_str}</div>

</div>
</body>
</html>"#
    );

    html
}

const DEV_REPORT_CSS: &str = r"*{margin:0;padding:0;box-sizing:border-box}
body{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;background:#0f0f13;color:#e0e0e0;line-height:1.6}
.c{max-width:860px;margin:0 auto;padding:20px}
.hdr{background:linear-gradient(135deg,#1a1a2e 0%,#16213e 50%,#0f3460 100%);padding:28px;border-radius:14px;margin-bottom:18px;border:1px solid #1e2a3a}
.hdr h1{font-size:22px;color:#fff} .hdr .sub{color:#7a8ba5;font-size:12px;margin-top:2px}
.stats{display:flex;gap:14px;margin-top:16px;flex-wrap:wrap}
.stat{background:rgba(255,255,255,.04);border:1px solid #1e2a3a;border-radius:8px;padding:10px 14px;min-width:80px;text-align:center}
.stat b{font-size:20px;display:block;color:#fff} .stat small{font-size:9px;text-transform:uppercase;color:#5a6a7a;letter-spacing:.5px}
.card{background:#161620;border:1px solid #1e2030;border-radius:10px;padding:20px;margin-bottom:14px}
.card h2{font-size:13px;color:#8892a5;text-transform:uppercase;letter-spacing:.8px;border-bottom:1px solid #1e2030;padding-bottom:8px;margin-bottom:14px}
.commit{margin-bottom:16px;padding-bottom:14px;border-bottom:1px solid #1a1a2a}.commit:last-child{border:none;margin-bottom:0;padding-bottom:0}
.cm-head{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.sha{font-family:monospace;background:#1a1a2e;border:1px solid #252540;padding:2px 7px;border-radius:4px;font-size:11px;color:#64b5f6}
.cm-msg{font-weight:600;color:#e0e0e0;font-size:13px}.cm-time{font-size:11px;color:#555;margin-left:auto}
.badge{display:inline-block;padding:1px 7px;border-radius:3px;font-size:10px;font-weight:600}
.b-lang{background:#1a1a3e;color:#7c8cf5;border:1px solid #2a2a50}
.b-new{background:#0a2a1a;color:#4caf50;border:1px solid #1a4a2a}
.b-open{background:#0a2a1a;color:#4caf50;border:1px solid #1a4a2a}
.b-draft{background:#2a1a00;color:#ff9800;border:1px solid #4a3000}
.b-rc{background:#1a0a2a;color:#ab47bc;border:1px solid #2a1a4a}
.file{display:flex;align-items:center;gap:8px;padding:3px 0;font-size:12px}
.fp{font-family:monospace;color:#9aa0b0;font-size:11px}.add{color:#4caf50}.del{color:#ef5350}
.fs{font-family:monospace;font-size:11px}
.proj-tag{font-family:monospace;font-size:10px;color:#64b5f6;background:#0d1b2a;border:1px solid #1e2a3a;padding:1px 6px;border-radius:4px}
table{width:100%;border-collapse:collapse;font-size:12px}
th{text-align:left;padding:6px 10px;color:#5a6a7a;font-size:10px;text-transform:uppercase;letter-spacing:.5px;border-bottom:1px solid #1e2030}
td{padding:6px 10px;border-bottom:1px solid #151520}
.alert{background:#1a0a0a;border:1px solid #3a1a1a;border-radius:8px;padding:12px 16px;margin-top:12px;font-size:12px;color:#ef9a9a}.alert b{color:#ef5350}
.obs{border-radius:8px;padding:10px 16px;margin-bottom:8px;font-size:12px;border-left:4px solid}
.obs-green{background:#0a1a0a;border-left-color:#4caf50;color:#a5d6a7}
.obs-yellow{background:#1a1a0a;border-left-color:#ff9800;color:#ffe0b2}
.obs-red{background:#1a0a0a;border-left-color:#ef5350;color:#ef9a9a}
.foot{text-align:center;padding:24px;color:#3a3a4a;font-size:10px}
.foot a{color:#4a4a6a;text-decoration:none}
.grp-title{font-size:11px;color:#5a6a7a;text-transform:uppercase;letter-spacing:.5px;padding:8px 0 4px}
";

fn dev_commits_card(all_commits: &[(String, DevCommit)]) -> String {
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
fn dev_mrs_card(mrs: &[Value], total_mr_merged: u64) -> String {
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
fn dev_observations(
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
        if let Some(ts_str) = event["created_at"].as_str() {
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(ts_str) {
                use chrono::Datelike;
                use chrono::Timelike;
                let wd = dt.weekday();
                if wd == chrono::Weekday::Sat || wd == chrono::Weekday::Sun {
                    weekend_count += 1;
                }
                let hour = dt.hour();
                if hour < 7 || hour >= 22 {
                    offhours_count += 1;
                }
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
    if !no_review_mrs.is_empty() && mrs.len() > 0 {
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

/// Generate a complete HTML team performance report for a project.
pub async fn generate_team_report(
    client: &GitLabClient,
    project_id: &str,
    usernames: &[&str],
    days: u32,
) -> Result<String> {
    use futures::future::join_all;

    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let encoded_project = urlencoding::encode(project_id);
    let mr_path = format!("/projects/{encoded_project}/merge_requests");

    // ── Per-developer stats (same structure as compare_developers) ──

    struct DevStats {
        username: String,
        mrs_merged: u64,
        mrs_reviewed: u64,
        reviewed_authors: BTreeMap<String, u64>,
        approvals_given: u64,
        avg_merge_hours: f64,
        mr_comments: u64,
        commits: u64,
        additions: u64,
        deletions: u64,
        files_changed: u64,
        mr_sizes: (u64, u64, u64),
    }

    let dev_futures: Vec<_> = usernames
        .iter()
        .map(|&username| {
            let client = client.clone();
            let since = since.clone();
            let mr_path = mr_path.clone();
            let encoded_project = encoded_project.clone();
            async move {
                let mut fan = crate::error::FanOut::default();
                // Merged MRs by this author
                let merged_mrs = client
                    .get(
                        &mr_path,
                        &[
                            ("author_username", username),
                            ("state", "merged"),
                            ("created_after", &since),
                            ("per_page", "100"),
                        ],
                    )
                    .await;
                let merged_mrs: Vec<Value> = fan.take(merged_mrs).unwrap_or_default();

                // MRs where this user is reviewer (merged)
                let reviewed_mrs = client
                    .get(
                        &mr_path,
                        &[
                            ("reviewer_username", username),
                            ("state", "merged"),
                            ("created_after", &since),
                            ("per_page", "100"),
                        ],
                    )
                    .await;
                let reviewed_mrs: Vec<Value> = fan.take(reviewed_mrs).unwrap_or_default();

                // Calc merge time + LOC/files from merged MRs
                let mut merge_hours: Vec<f64> = Vec::new();
                let mut total_additions: u64 = 0;
                let mut total_deletions: u64 = 0;
                let mut total_files: u64 = 0;
                let mut mr_small: u64 = 0;
                let mut mr_medium: u64 = 0;
                let mut mr_large: u64 = 0;

                for mr in &merged_mrs {
                    let created = mr["created_at"].as_str().unwrap_or("");
                    let merged = mr["merged_at"].as_str().unwrap_or("");
                    let created_dt = chrono::DateTime::parse_from_rfc3339(created).ok();
                    let merged_dt = chrono::DateTime::parse_from_rfc3339(merged).ok();
                    if let (Some(c), Some(m)) = (created_dt, merged_dt) {
                        merge_hours.push((m - c).num_minutes() as f64 / 60.0);
                    }

                    let mr_iid = mr["iid"].as_u64().unwrap_or(0);
                    if mr_iid > 0 {
                        let changes: std::result::Result<Value, _> = client
                            .get(
                                &format!(
                                    "/projects/{encoded_project}/merge_requests/{mr_iid}/changes"
                                ),
                                &[("access_raw_diffs", "true")],
                            )
                            .await;
                        if let Ok(detail) = changes {
                            if let Some(files) = detail["changes"].as_array() {
                                let file_count = files.len() as u64;
                                total_files += file_count;
                                match file_count {
                                    0..=9 => mr_small += 1,
                                    10..=50 => mr_medium += 1,
                                    _ => mr_large += 1,
                                }
                                for f in files {
                                    let diff = f["diff"].as_str().unwrap_or("");
                                    for line in diff.lines() {
                                        if line.starts_with('+') && !line.starts_with("+++") {
                                            total_additions += 1;
                                        } else if line.starts_with('-') && !line.starts_with("---")
                                        {
                                            total_deletions += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                let avg_merge = if merge_hours.is_empty() {
                    0.0
                } else {
                    merge_hours.iter().sum::<f64>() / merge_hours.len() as f64
                };

                // Review matrix: who did this user review
                let mut reviewed_authors: BTreeMap<String, u64> = BTreeMap::new();
                for mr in &reviewed_mrs {
                    let author = mr["author"]["username"].as_str().unwrap_or("?").to_string();
                    *reviewed_authors.entry(author).or_insert(0) += 1;
                }

                // Events for approvals, comments, commits
                let cache_key = format!("user:{username}");
                let users: Vec<Value> = client
                    .get_cached(&cache_key, "/users", &[("username", username)], 60)
                    .await
                    .or_default_logged();

                let user_id = users.first().and_then(|u| u["id"].as_u64()).unwrap_or(0);
                let since_ts =
                    (chrono::Utc::now() - chrono::Duration::days(days as i64)).timestamp();
                let events = if user_id > 0 {
                    commits::fetch_user_events(&client, user_id, since_ts)
                        .await
                        .or_default_logged()
                } else {
                    Vec::new()
                };

                let project_info: Option<Value> = client
                    .get_cached(
                        &format!("project_info:{encoded_project}"),
                        &format!("/projects/{encoded_project}"),
                        &[("simple", "true")],
                        60,
                    )
                    .await
                    .ok();
                let project_numeric_id = project_info.as_ref().and_then(|p| p["id"].as_u64());

                let mut approvals = 0u64;
                let mut comments = 0u64;
                let mut dev_commits = 0u64;

                for event in &events {
                    let event_pid = event["project_id"].as_u64();
                    if project_numeric_id.is_some() && event_pid != project_numeric_id {
                        continue;
                    }
                    let action = event["action_name"].as_str().unwrap_or("");
                    let target_type = event["target_type"].as_str().unwrap_or("");
                    match (action, target_type) {
                        ("approved", "MergeRequest") => approvals += 1,
                        ("commented on", "MergeRequest") => comments += 1,
                        ("pushed to", _) | ("pushed new", _) => {
                            let raw = event["push_data"]["commit_count"].as_u64().unwrap_or(1);
                            dev_commits += if raw > 20 { 1 } else { raw };
                        }
                        _ => {}
                    }
                }

                (
                    fan,
                    DevStats {
                        username: username.to_string(),
                        mrs_merged: merged_mrs.len() as u64,
                        mrs_reviewed: reviewed_mrs.len() as u64,
                        reviewed_authors,
                        approvals_given: approvals,
                        avg_merge_hours: avg_merge,
                        mr_comments: comments,
                        commits: dev_commits,
                        additions: total_additions,
                        deletions: total_deletions,
                        files_changed: total_files,
                        mr_sizes: (mr_small, mr_medium, mr_large),
                    },
                )
            }
        })
        .collect();

    let mut fan = crate::error::FanOut::default();
    let dev_results: Vec<DevStats> = join_all(dev_futures)
        .await
        .into_iter()
        .map(|(f, stats)| {
            fan.absorb(f);
            stats
        })
        .collect();
    let warning = fan.finish("merge-request lookups")?;

    // ── MR turnaround data ──

    let turnaround_mrs: Vec<Value> = client
        .get(
            &mr_path,
            &[
                ("state", "merged"),
                ("created_after", &since),
                ("per_page", "50"),
                ("order_by", "updated_at"),
                ("sort", "desc"),
            ],
        )
        .await
        .or_default_logged();

    struct TurnaroundMr {
        iid: u64,
        title: String,
        author: String,
        hours: f64,
    }
    let mut turnaround_stats: Vec<TurnaroundMr> = Vec::new();
    for mr in &turnaround_mrs {
        let created = mr["created_at"].as_str().unwrap_or("");
        let merged = mr["merged_at"].as_str().unwrap_or("");
        if let (Some(c), Some(m)) = (
            chrono::DateTime::parse_from_rfc3339(created).ok(),
            chrono::DateTime::parse_from_rfc3339(merged).ok(),
        ) {
            turnaround_stats.push(TurnaroundMr {
                iid: mr["iid"].as_u64().unwrap_or(0),
                title: mr["title"].as_str().unwrap_or("?").to_string(),
                author: mr["author"]["username"].as_str().unwrap_or("?").to_string(),
                hours: (m - c).num_minutes() as f64 / 60.0,
            });
        }
    }

    // ── Resolve project display name ──

    let project_name = client
        .get_cached::<Value>(
            &format!("project_info:{encoded_project}"),
            &format!("/projects/{encoded_project}"),
            &[("simple", "true")],
            60,
        )
        .await
        .ok()
        .and_then(|p| p["path_with_namespace"].as_str().map(|s| s.to_string()))
        .unwrap_or_else(|| project_id.to_string());
    // Falls back to the caller's raw input, so escape before it reaches the page.
    let project_name = htmlescape(&project_name);

    // ── Compute summary metrics ──

    let total_mrs_merged: u64 = dev_results.iter().map(|d| d.mrs_merged).sum();
    let total_loc: u64 = dev_results.iter().map(|d| d.additions + d.deletions).sum();
    let reviewers_active = dev_results.iter().filter(|d| d.mrs_reviewed > 0).count();
    let inactive_count = dev_results
        .iter()
        .filter(|d| d.commits == 0 && d.mrs_merged == 0 && d.mrs_reviewed == 0)
        .count();
    let date_str = chrono::Utc::now().format("%A, %d %B %Y").to_string();

    // Review bus factor: developers who reviewed anything.
    let bus_factor = reviewers_active;

    // ── Build HTML ──

    let mut html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Team Report — {project_name} — {date_str}</title>
<style>
*{{margin:0;padding:0;box-sizing:border-box}}
body{{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif;background:#0d1117;color:#c9d1d9;padding:32px;line-height:1.6}}
h1{{color:#58a6ff;margin-bottom:8px;font-size:24px}}
h2{{color:#58a6ff;margin:36px 0 16px;font-size:18px;border-bottom:1px solid #21262d;padding-bottom:8px}}
.sub{{color:#8b949e;margin-bottom:24px;font-size:14px}}
.grid{{display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:14px;margin:16px 0}}
.card{{background:#161b22;border:1px solid #21262d;border-radius:8px;padding:18px}}
.card-t{{color:#8b949e;font-size:11px;text-transform:uppercase;letter-spacing:1px;margin-bottom:6px}}
.card-v{{font-size:28px;font-weight:700}}
.card-s{{color:#8b949e;font-size:12px;margin-top:4px}}
.g{{color:#3fb950}}.r{{color:#f85149}}.y{{color:#d29922}}.b{{color:#58a6ff}}
table{{width:100%;border-collapse:collapse;margin:12px 0}}
th{{background:#161b22;color:#8b949e;text-align:left;padding:10px 14px;font-size:11px;text-transform:uppercase;letter-spacing:.5px;border-bottom:2px solid #21262d}}
td{{padding:10px 14px;border-bottom:1px solid #21262d;font-size:14px}}
.issue{{background:#161b22;border:1px solid #21262d;border-radius:6px;padding:14px 18px;margin:8px 0}}
.issue b{{font-weight:600}}.issue .m{{color:#8b949e;font-size:13px;margin-top:4px}}
.risk{{border-left:3px solid #f85149}}.warn{{border-left:3px solid #d29922}}
footer{{margin-top:48px;padding-top:16px;border-top:1px solid #21262d;color:#484f58;font-size:12px}}
{PRINT_CSS}
</style>
</head>
<body>
{EXPORT_BUTTON}

<h1>Team Performance Report</h1>
<div class="sub">{project_name} &middot; Last {days} days &middot; {date_str}</div>

<!-- Summary Cards -->
<div class="grid">
  <div class="card"><div class="card-t">Developers Active</div><div class="card-v b">{}</div><div class="card-s">{} total, {} inactive</div></div>
  <div class="card"><div class="card-t">MRs Merged</div><div class="card-v g">{total_mrs_merged}</div></div>
  <div class="card"><div class="card-t">Total LOC</div><div class="card-v">{total_loc}</div><div class="card-s">additions + deletions</div></div>
  <div class="card"><div class="card-t">Review Bus Factor</div><div class="card-v{}">{bus_factor}</div><div class="card-s">devs with reviews &gt; 0</div></div>
</div>
"#,
        dev_results.len() - inactive_count,
        dev_results.len(),
        inactive_count,
        if bus_factor <= 1 { " r" } else { "" },
    );

    // ── Developer Comparison Table ──

    html.push_str("<h2>Developer Comparison</h2>\n<table>\n<tr><th>Developer</th><th>Commits</th><th>LOC +</th><th>LOC &minus;</th><th>Files</th><th>MRs Merged</th><th>Reviews</th><th>Approvals</th><th>Avg Merge</th><th>Comments</th></tr>\n");

    for d in &dev_results {
        let merge_time = if d.mrs_merged == 0 {
            "&ndash;".to_string()
        } else {
            format!("{:.1}h", d.avg_merge_hours)
        };
        let _ = writeln!(
            html,
            "<tr><td><b>@{}</b></td><td>{}</td><td class=\"g\">+{}</td><td class=\"r\">-{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            htmlescape(&d.username),
            d.commits,
            d.additions,
            d.deletions,
            d.files_changed,
            d.mrs_merged,
            d.mrs_reviewed,
            d.approvals_given,
            merge_time,
            d.mr_comments,
        );
    }
    html.push_str("</table>\n");

    // ── Review Matrix ──

    let has_reviews = dev_results.iter().any(|d| !d.reviewed_authors.is_empty());
    if has_reviews {
        html.push_str("<h2>Review Matrix</h2>\n<p class=\"sub\">Who reviewed whose MRs (count)</p>\n<table>\n<tr><th>Reviewer \\ Author</th>");
        for d in &dev_results {
            let _ = write!(html, "<th>@{}</th>", htmlescape(&d.username));
        }
        html.push_str("</tr>\n");

        for reviewer in &dev_results {
            let _ = write!(
                html,
                "<tr><td><b>@{}</b></td>",
                htmlescape(&reviewer.username)
            );
            for author in &dev_results {
                let count = reviewer
                    .reviewed_authors
                    .get(&author.username)
                    .unwrap_or(&0);
                let cell = if *count == 0 {
                    "&ndash;".to_string()
                } else {
                    format!("<b>{count}</b>")
                };
                let _ = write!(html, "<td>{cell}</td>");
            }
            html.push_str("</tr>\n");
        }
        html.push_str("</table>\n");
    }

    // ── MR Size Distribution ──

    let total_small: u64 = dev_results.iter().map(|d| d.mr_sizes.0).sum();
    let total_medium: u64 = dev_results.iter().map(|d| d.mr_sizes.1).sum();
    let total_large: u64 = dev_results.iter().map(|d| d.mr_sizes.2).sum();
    let total_sized = total_small + total_medium + total_large;

    html.push_str("<h2>MR Size Distribution</h2>\n");
    if total_sized > 0 {
        html.push_str("<div class=\"grid\">\n");
        let _ = writeln!(
            html,
            "  <div class=\"card\"><div class=\"card-t\">Small (&lt;10 files)</div><div class=\"card-v g\">{total_small}</div><div class=\"card-s\">{:.0}%</div></div>",
            total_small as f64 / total_sized as f64 * 100.0
        );
        let _ = writeln!(
            html,
            "  <div class=\"card\"><div class=\"card-t\">Medium (10–50 files)</div><div class=\"card-v y\">{total_medium}</div><div class=\"card-s\">{:.0}%</div></div>",
            total_medium as f64 / total_sized as f64 * 100.0
        );
        let _ = writeln!(
            html,
            "  <div class=\"card\"><div class=\"card-t\">Large (&gt;50 files)</div><div class=\"card-v r\">{total_large}</div><div class=\"card-s\">{:.0}%</div></div>",
            total_large as f64 / total_sized as f64 * 100.0
        );
        html.push_str("</div>\n");

        // Per-developer breakdown
        html.push_str(
            "<table>\n<tr><th>Developer</th><th>Small</th><th>Medium</th><th>Large</th></tr>\n",
        );
        for d in &dev_results {
            let _ = writeln!(
                html,
                "<tr><td>@{}</td><td class=\"g\">{}</td><td class=\"y\">{}</td><td class=\"r\">{}</td></tr>",
                htmlescape(&d.username),
                d.mr_sizes.0,
                d.mr_sizes.1,
                d.mr_sizes.2,
            );
        }
        html.push_str("</table>\n");
    } else {
        html.push_str("<p class=\"sub\">No merged MRs with size data in this period.</p>\n");
    }

    // ── MR Turnaround ──

    html.push_str("<h2>MR Turnaround</h2>\n");
    if !turnaround_stats.is_empty() {
        let total_hours: f64 = turnaround_stats.iter().map(|t| t.hours).sum();
        let avg_hours = total_hours / turnaround_stats.len() as f64;
        let median_hours = crate::tools::stats::median(
            &mut turnaround_stats.iter().map(|t| t.hours).collect::<Vec<_>>(),
        );

        html.push_str("<div class=\"grid\">\n");
        let _ = writeln!(
            html,
            "  <div class=\"card\"><div class=\"card-t\">Average</div><div class=\"card-v\">{:.1}h</div></div>",
            avg_hours
        );
        let _ = writeln!(
            html,
            "  <div class=\"card\"><div class=\"card-t\">Median</div><div class=\"card-v\">{:.1}h</div></div>",
            median_hours
        );
        let _ = writeln!(
            html,
            "  <div class=\"card\"><div class=\"card-t\">MRs Analyzed</div><div class=\"card-v\">{}</div></div>",
            turnaround_stats.len()
        );
        html.push_str("</div>\n");

        // Slowest MRs
        let mut sorted_ta = turnaround_stats;
        sorted_ta.sort_by(|a, b| b.hours.total_cmp(&a.hours));
        html.push_str("<h2>Slowest MRs</h2>\n<table>\n<tr><th>MR</th><th>Title</th><th>Author</th><th>Time to Merge</th></tr>\n");
        for t in sorted_ta.iter().take(5) {
            let duration = if t.hours > 24.0 {
                format!("{:.1}d", t.hours / 24.0)
            } else {
                format!("{:.1}h", t.hours)
            };
            let _ = writeln!(
                html,
                "<tr><td>!{}</td><td>{}</td><td>@{}</td><td class=\"{}\">{}</td></tr>",
                t.iid,
                htmlescape(&t.title),
                htmlescape(&t.author),
                if t.hours > 48.0 {
                    "r"
                } else if t.hours > 24.0 {
                    "y"
                } else {
                    ""
                },
                duration,
            );
        }
        html.push_str("</table>\n");
    } else {
        html.push_str("<p class=\"sub\">No merged MRs with turnaround data in this period.</p>\n");
    }

    // ── Code Quality Placeholder ──

    html.push_str("<h2>Code Quality</h2>\n");
    html.push_str("<div class=\"issue warn\"><b>Not yet analyzed.</b><div class=\"m\">Use <code>validate_mr_changes</code> on individual MRs to check for code quality issues (large files, missing tests, debug statements).</div></div>\n");

    // ── Process Issues (auto-detected) ──

    html.push_str("<h2>Process Issues</h2>\n");

    let mut issues_found = 0;

    // Bus factor = 1
    if bus_factor <= 1 {
        html.push_str("<div class=\"issue risk\"><b>Review bus factor = 1</b><div class=\"m\">Only 1 (or 0) developer is actively reviewing MRs. Knowledge is concentrated in a single person.</div></div>\n");
        issues_found += 1;
    }

    // Zero review participation
    for d in &dev_results {
        if d.mrs_reviewed == 0 && d.commits > 10 {
            let _ = writeln!(
                html,
                "<div class=\"issue risk\"><b>@{} — no review participation</b><div class=\"m\">{} commits but 0 reviews given. Consider requiring cross-reviews.</div></div>",
                htmlescape(&d.username),
                d.commits,
            );
            issues_found += 1;
        }
    }

    // Large MRs
    for d in &dev_results {
        if d.mrs_merged > 0 {
            let avg_files_per_mr = d.files_changed as f64 / d.mrs_merged as f64;
            if avg_files_per_mr > 50.0 {
                let _ = writeln!(
                    html,
                    "<div class=\"issue warn\"><b>@{} — MRs too large</b><div class=\"m\">Average {:.0} files/MR. Break down into smaller, reviewable chunks.</div></div>",
                    htmlescape(&d.username),
                    avg_files_per_mr,
                );
                issues_found += 1;
            }
        }
    }

    // Zero MR comments across all
    let total_comments: u64 = dev_results.iter().map(|d| d.mr_comments).sum();
    if total_comments == 0 && total_mrs_merged > 0 {
        html.push_str("<div class=\"issue warn\"><b>Zero MR comments</b><div class=\"m\">No one left comments on merge requests in this period. Reviews may be rubber-stamped.</div></div>\n");
        issues_found += 1;
    }

    // Inactive members
    if inactive_count > 0 {
        let inactive_names: Vec<&str> = dev_results
            .iter()
            .filter(|d| d.commits == 0 && d.mrs_merged == 0 && d.mrs_reviewed == 0)
            .map(|d| d.username.as_str())
            .collect();
        let _ = writeln!(
            html,
            "<div class=\"issue warn\"><b>{} inactive member(s)</b><div class=\"m\">No commits, MRs, or reviews: {}. May be on leave or assigned to other projects.</div></div>",
            inactive_count,
            inactive_names
                .iter()
                .map(|n| format!("@{}", htmlescape(n)))
                .collect::<Vec<_>>()
                .join(", "),
        );
        issues_found += 1;
    }

    if issues_found == 0 {
        html.push_str("<div class=\"issue\" style=\"border-left:3px solid #3fb950\"><b>No issues detected</b><div class=\"m\">Team processes look healthy for this period.</div></div>\n");
    }

    // ── Footer ──

    let _ = write!(
        html,
        r#"
<footer>made with &lt;3 by Alex Velesnitski &middot; gl-mcp + Claude &middot; {date_str}</footer>

</body>
</html>"#
    );

    if let Some(w) = warning {
        let banner = format!(
            "<div class=\"issue warn\"><b>Partial data</b><div class=\"m\">{}</div></div>\n",
            htmlescape(w.trim())
        );
        html = html.replacen("<body>\n", &format!("<body>\n{banner}"), 1);
    }
    Ok(html)
}

/// Everything `generate_project_report` gathers from the API, handed to the renderer.
///
/// The explicit contract between fetching and rendering: sixteen loose locals as a
/// function signature would be its own smell, and a struct keeps the renderer's
/// inputs nameable in a test.
pub(crate) struct ProjectReportData<'a> {
    pub project_name: &'a str,
    pub project_desc: &'a str,
    pub ref_param: &'a str,
    pub repo_size: u64,
    pub langs: Value,
    pub binary_files: Vec<String>,
    pub total_files: usize,
    pub contributors: Vec<Value>,
    pub recent_commits: Vec<Value>,
    pub conventional_pass: u32,
    pub ticket_pass: u32,
    pub length_pass: u32,
    pub failing_messages: Vec<(String, String, Vec<String>)>,
    pub commit_total: u32,
    pub total_source: usize,
    pub all_metrics: Vec<FileMetricsPub>,
}

pub async fn generate_project_report(
    client: &GitLabClient,
    project_id: &str,
    ref_name: &str,
    max_files: usize,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    // 1. Fetch project info
    let project: Value = client
        .get(&format!("/projects/{encoded}"), &[("statistics", "true")])
        .await?;

    let project_name = project["name"].as_str().unwrap_or(project_id);
    let project_desc = project["description"].as_str().unwrap_or("");
    let default_branch = project["default_branch"].as_str().unwrap_or("main");
    let ref_param = if ref_name.is_empty() {
        default_branch
    } else {
        ref_name
    };
    let repo_size = project["statistics"]["repository_size"]
        .as_u64()
        .unwrap_or(0);

    // 2. Fetch languages
    let langs: Value = client
        .get(&format!("/projects/{encoded}/languages"), &[])
        .await
        .unwrap_or(Value::Object(serde_json::Map::new()));

    // 3. Fetch recursive tree
    let entries: Vec<Value> = client
        .get_all_pages(
            &format!("/projects/{encoded}/repository/tree"),
            &[("recursive", "true"), ("ref", ref_param)],
            10,
        )
        .await?;

    // Categorize files
    let source_extensions: &[&str] = &[
        ".swift", ".kt", ".kts", ".java", ".go", ".rs", ".py", ".rb", ".php", ".ts", ".tsx", ".js",
        ".jsx", ".vue", ".c", ".cpp", ".h", ".m", ".mm", ".cs", ".sql", ".sh", ".bash", ".r",
        ".scala",
    ];
    let config_extensions: &[&str] = &[
        ".json",
        ".yaml",
        ".yml",
        ".toml",
        ".xml",
        ".plist",
        ".properties",
        ".env",
        ".ini",
        ".cfg",
        ".conf",
        ".gradle",
        ".tf",
        ".tfvars",
        ".hcl",
    ];
    let doc_extensions: &[&str] = &[
        ".md", ".txt", ".rst", ".adoc", ".html", ".css", ".scss", ".less",
    ];
    let binary_extensions: &[&str] = &[
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".ico",
        ".svg",
        ".bmp",
        ".tiff",
        ".woff",
        ".woff2",
        ".ttf",
        ".eot",
        ".otf",
        ".zip",
        ".tar",
        ".gz",
        ".rar",
        ".7z",
        ".pdf",
        ".doc",
        ".docx",
        ".xls",
        ".xlsx",
        ".mp3",
        ".mp4",
        ".wav",
        ".avi",
        ".mov",
        ".o",
        ".obj",
        ".exe",
        ".dll",
        ".class",
        ".jar",
        ".a",
        ".dylib",
        ".so",
        ".framework",
        ".dat",
        ".bin",
        ".db",
        ".sqlite",
    ];
    let binary_dirs: &[&str] = &[".xcframework/", ".framework/"];

    let mut source_files: Vec<String> = Vec::new();
    let mut _config_count = 0usize;
    let mut _doc_count = 0usize;
    let mut binary_files: Vec<String> = Vec::new();
    let mut _other_count = 0usize;

    for entry in &entries {
        if entry["type"].as_str() != Some("blob") {
            continue;
        }
        let path = entry["path"].as_str().unwrap_or("?");
        let is_binary_dir = binary_dirs.iter().any(|d| path.contains(d));
        let is_binary_ext = binary_extensions.iter().any(|ext| path.ends_with(ext));

        if is_binary_dir || is_binary_ext {
            binary_files.push(path.to_string());
        } else if source_extensions.iter().any(|ext| path.ends_with(ext)) {
            source_files.push(path.to_string());
        } else if config_extensions.iter().any(|ext| path.ends_with(ext)) {
            _config_count += 1;
        } else if doc_extensions.iter().any(|ext| path.ends_with(ext)) {
            _doc_count += 1;
        } else {
            _other_count += 1;
        }
    }

    let total_files = entries
        .iter()
        .filter(|e| e["type"].as_str() == Some("blob"))
        .count();

    // 4. Fetch contributors
    let contributors: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/repository/contributors"),
            &[("order_by", "commits"), ("sort", "desc")],
        )
        .await
        .or_default_logged();

    // 5. Fetch recent commits (last 14 days)
    let since_14d = (chrono::Utc::now() - chrono::Duration::days(14))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();
    let recent_commits: Vec<Value> = client
        .get_all_pages(
            &format!("/projects/{encoded}/repository/commits"),
            &[("since", since_14d.as_str()), ("ref_name", ref_param)],
            3,
        )
        .await
        .or_default_logged();

    // 5b. Validate commit messages (inline logic from validate_project_commits)
    let non_merge: Vec<&Value> = recent_commits
        .iter()
        .filter(|c| {
            let msg = c["message"].as_str().unwrap_or("");
            !msg.starts_with("Merge branch")
                && !msg.starts_with("Merge remote")
                && !msg.starts_with("Merge ")
        })
        .collect();

    let mut conventional_pass = 0u32;
    let mut ticket_pass = 0u32;
    let mut length_pass = 0u32;
    let mut failing_messages: Vec<(String, String, Vec<String>)> = Vec::new();

    for commit in &non_merge {
        let msg = commit["message"].as_str().unwrap_or("");
        let subject = msg.lines().next().unwrap_or("").trim();
        let short_sha = commit["short_id"].as_str().unwrap_or("???????");

        let report = validate_commit_message(msg);

        if report.has_conventional_prefix {
            conventional_pass += 1;
        }
        if report.has_ticket_ref {
            ticket_pass += 1;
        }
        if !report.is_too_long {
            length_pass += 1;
        }

        if !report.failures.is_empty() {
            failing_messages.push((short_sha.to_string(), subject.to_string(), report.failures));
        }
    }

    let commit_total = non_merge.len() as u32;

    // 6. Analyze source files (up to max_files)
    let skip_extensions: &[&str] = &[".lock", ".sum", ".map", ".min.js", ".min.css", ".pb.go"];
    let skip_dirs: &[&str] = &[
        "vendor/",
        "node_modules/",
        "dist/",
        "build/",
        ".xcframework/",
        ".framework/",
        "__generated__",
        "Pods/",
    ];

    let analyzable: Vec<&str> = source_files
        .iter()
        .filter(|p| {
            !skip_extensions.iter().any(|ext| p.ends_with(ext))
                && !skip_dirs.iter().any(|dir| p.contains(dir))
        })
        .map(|s| s.as_str())
        .take(max_files)
        .collect();

    let total_source = source_files.len();
    let mut all_metrics: Vec<FileMetricsPub> = Vec::new();

    for chunk in analyzable.chunks(10) {
        let futs: Vec<_> = chunk
            .iter()
            .map(|&path| {
                let client = client.clone();
                let encoded = urlencoding::encode(project_id).to_string();
                let encoded_path = urlencoding::encode(path).to_string();
                let ref_p = ref_param.to_string();
                let file_path = path.to_string();
                async move {
                    let result: std::result::Result<Value, _> = client
                        .get(
                            &format!("/projects/{encoded}/repository/files/{encoded_path}"),
                            &[("ref", ref_p.as_str())],
                        )
                        .await;
                    (file_path, result)
                }
            })
            .collect();

        let results = futures::future::join_all(futs).await;

        for (file_path, result) in results {
            let file_info = match result {
                Ok(v) => v,
                Err(_) => continue,
            };
            let Ok(content) = crate::tools::encoding::file_text(&file_info) else {
                continue;
            };
            let lang = detect_language(&file_path);
            let metrics = compute_file_metrics(&file_path, &content, lang);
            all_metrics.push(metrics);
        }
    }

    Ok(render_project_report(ProjectReportData {
        project_name,
        project_desc,
        ref_param,
        repo_size,
        langs,
        binary_files,
        total_files,
        contributors,
        recent_commits,
        conventional_pass,
        ticket_pass,
        length_pass,
        failing_messages,
        commit_total,
        total_source,
        all_metrics,
    }))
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

/// Printable HTML quality report for one project, from its gathered data.
///
/// Pure: data in, report out — split from the async tool so the logic is
/// verified on plain values instead of through the network call that feeds it.
pub(crate) fn render_project_report(d: ProjectReportData<'_>) -> String {
    let ProjectReportData {
        project_name,
        project_desc,
        ref_param,
        repo_size,
        langs,
        binary_files,
        total_files,
        contributors,
        recent_commits,
        conventional_pass,
        ticket_pass,
        length_pass,
        failing_messages,
        commit_total,
        total_source,
        mut all_metrics,
    } = d;
    // Sort worst first
    all_metrics.sort_by(|a, b| a.score.cmp(&b.score));
    let avg_score: f64 = if all_metrics.is_empty() {
        0.0
    } else {
        all_metrics.iter().map(|m| m.score as f64).sum::<f64>() / all_metrics.len() as f64
    };
    let issues = issue_counts(&all_metrics);
    let commits = CommitStats {
        total: commit_total,
        conventional: conventional_pass,
        ticket: ticket_pass,
        length: length_pass,
    };
    let date_str = chrono::Utc::now().format("%A, %d %B %Y").to_string();
    // GitLab project names are restricted, but branch names may contain `<` and `>`.
    let (project_name, ref_param) = (htmlescape(project_name), htmlescape(ref_param));

    let mut html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Project Report — {project_name} — {date_str}</title>
<style>
{PROJECT_REPORT_CSS}{PRINT_CSS}
</style>
</head>
<body>
{EXPORT_BUTTON}

<h1>{project_name}</h1>
<div class="sub">{} &middot; Branch: {ref_param} &middot; {date_str}</div>
"#,
        htmlescape(project_desc),
    );
    html.push_str(&rp_cards(
        avg_score,
        total_files,
        total_source,
        repo_size,
        contributors.len(),
        recent_commits.len(),
    ));
    html.push_str(&rp_grade_distribution(&all_metrics));
    html.push_str(&rp_languages(&langs));
    html.push_str(&rp_file_table(&all_metrics, total_source));
    html.push_str(&rp_top_issues(&issues));
    html.push_str(&rp_binary_files(&binary_files));
    html.push_str(&rp_commit_quality(&commits, &failing_messages));
    html.push_str(&rp_contributors(&contributors));
    html.push_str(&rp_recommendations(
        &all_metrics,
        &binary_files,
        &commits,
        &issues,
    ));
    let _ = write!(
        html,
        r#"
<footer>made with &lt;3 by Alex Velesnitski &middot; gl-mcp + Claude &middot; {date_str}</footer>

</body>
</html>"#
    );
    html
}

const PROJECT_REPORT_CSS: &str = r"*{margin:0;padding:0;box-sizing:border-box}
body{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif;background:#0d1117;color:#c9d1d9;padding:32px;line-height:1.6}
h1{color:#58a6ff;margin-bottom:8px;font-size:24px}
h2{color:#58a6ff;margin:36px 0 16px;font-size:18px;border-bottom:1px solid #21262d;padding-bottom:8px}
.sub{color:#8b949e;margin-bottom:24px;font-size:14px}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:14px;margin:16px 0}
.card{background:#161b22;border:1px solid #21262d;border-radius:8px;padding:18px}
.card-t{color:#8b949e;font-size:11px;text-transform:uppercase;letter-spacing:1px;margin-bottom:6px}
.card-v{font-size:28px;font-weight:700}
.card-s{color:#8b949e;font-size:12px;margin-top:4px}
.g{color:#3fb950}.r{color:#f85149}.y{color:#d29922}.b{color:#58a6ff}
table{width:100%;border-collapse:collapse;margin:12px 0}
th{background:#161b22;color:#8b949e;text-align:left;padding:10px 14px;font-size:11px;text-transform:uppercase;letter-spacing:.5px;border-bottom:2px solid #21262d}
td{padding:10px 14px;border-bottom:1px solid #21262d;font-size:14px}
.bar{height:8px;border-radius:4px;display:inline-block;vertical-align:middle;min-width:4px}
.issue{background:#161b22;border:1px solid #21262d;border-radius:6px;padding:14px 18px;margin:8px 0}
.issue b{font-weight:600}.issue .m{color:#8b949e;font-size:13px;margin-top:4px}
.risk{border-left:3px solid #f85149}.warn{border-left:3px solid #d29922}.ok{border-left:3px solid #3fb950}
footer{margin-top:48px;padding-top:16px;border-top:1px solid #21262d;color:#484f58;font-size:12px}
";

/// Commit-message checks over the report window.
struct CommitStats {
    total: u32,
    conventional: u32,
    ticket: u32,
    length: u32,
}

impl CommitStats {
    fn pct(&self, pass: u32) -> f64 {
        if self.total > 0 {
            pass as f64 / self.total as f64 * 100.0
        } else {
            0.0
        }
    }
}

/// Rule hits across all files, most frequent first (ties by rule id).
fn issue_counts(metrics: &[FileMetricsPub]) -> Vec<((String, String), usize)> {
    let mut counts: std::collections::BTreeMap<(String, String), usize> =
        std::collections::BTreeMap::new();
    for m in metrics {
        for (rule_id, name) in &m.violation_details {
            *counts.entry((rule_id.clone(), name.clone())).or_insert(0) += 1;
        }
    }
    let mut sorted: Vec<_> = counts.into_iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1));
    sorted
}

fn rp_cards(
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

fn rp_grade_distribution(all_metrics: &[FileMetricsPub]) -> String {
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
            let width = if max_grade > 0 {
                count * bar_max / max_grade
            } else {
                0
            };
            let pct = count as f64 / total_analyzed as f64 * 100.0;
            let _ = writeln!(
                html,
                "<div style=\"margin:6px 0;display:flex;align-items:center;gap:10px\"><span style=\"width:24px;font-weight:700;color:{color}\">{label}</span><span class=\"bar\" style=\"width:{width}px;background:{color}\"></span><span style=\"color:#8b949e;font-size:13px\">{count} ({pct:.0}%)</span></div>"
            );
        }
    }
    html
}

fn rp_languages(langs: &Value) -> String {
    let mut html = String::new();
    if let Some(obj) = langs.as_object() {
        if !obj.is_empty() {
            html.push_str("<h2>Language Breakdown</h2>\n");
            let mut lang_entries: Vec<(&String, f64)> = obj
                .iter()
                .filter_map(|(k, v)| v.as_f64().map(|pct| (k, pct)))
                .collect();
            lang_entries.sort_by(|a, b| b.1.total_cmp(&a.1));

            let lang_colors = [
                "#58a6ff", "#3fb950", "#d29922", "#f85149", "#bc8cff", "#f78166", "#7ee787",
                "#79c0ff",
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
    }
    html
}

fn rp_file_table(all_metrics: &[FileMetricsPub], total_source: usize) -> String {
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

fn rp_top_issues(issues: &[((String, String), usize)]) -> String {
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

fn rp_binary_files(binary_files: &[String]) -> String {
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

fn rp_commit_quality(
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

fn rp_contributors(contributors: &[Value]) -> String {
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

fn rp_recommendations(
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

#[cfg(test)]
mod tests {
    #[test]
    fn tail_ellipsis_cuts_on_characters_not_bytes() {
        use super::tail_ellipsis;
        assert_eq!(tail_ellipsis("src/a.rs", 60), "src/a.rs");
        let long = format!("{}/файл.rs", "d".repeat(70));
        let cut = tail_ellipsis(&long, 60);
        assert_eq!(cut.chars().count(), 60);
        assert!(cut.starts_with("...") && cut.ends_with("/файл.rs"));
        // Exactly at the limit is not cut.
        assert_eq!(tail_ellipsis(&"ж".repeat(60), 60), "ж".repeat(60));
    }

    use super::*;
    use serde_json::json;

    fn metric(path: &str, score: i32, grade: Grade, v: &[(&str, &str)]) -> FileMetricsPub {
        FileMetricsPub {
            path: path.into(),
            total_lines: 120,
            functions: 4,
            max_nesting: 2,
            violations: v.len(),
            score,
            grade,
            violation_details: v
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
        }
    }

    fn data() -> ProjectReportData<'static> {
        ProjectReportData {
            project_name: "widgets",
            project_desc: "Example service",
            ref_param: "main",
            repo_size: 3 * 1_048_576,
            langs: json!({"Rust": 71.5, "Shell": 28.5}),
            binary_files: vec!["assets/logo.png".into()],
            total_files: 42,
            contributors: vec![
                json!({"name": "Ada", "commits": 30, "additions": 900, "deletions": 100}),
            ],
            recent_commits: vec![
                json!({"short_id": "a1b2c3d4", "title": "fix: handle empty payload"}),
            ],
            conventional_pass: 8,
            ticket_pass: 5,
            length_pass: 10,
            failing_messages: vec![(
                "deadbeef".into(),
                "updated stuff".into(),
                vec!["no ticket reference".into()],
            )],
            commit_total: 10,
            total_source: 3,
            all_metrics: vec![
                metric("src/good.rs", 95, Grade::A, &[]),
                metric(
                    "src/bad.rs",
                    30,
                    Grade::F,
                    &[
                        ("G002", "Hardcoded secret"),
                        ("G003", "TODO without ticket"),
                    ],
                ),
                metric(
                    "src/mid.rs",
                    70,
                    Grade::C,
                    &[("G003", "TODO without ticket")],
                ),
            ],
        }
    }

    #[test]
    fn hostile_branch_and_language_names_are_escaped() {
        // Git permits `<` and `>` in ref names; GitLab echoes them back verbatim.
        let mut d = data();
        d.ref_param = "x<script>alert(1)</script>";
        d.langs = json!({"<img src=x onerror=alert(1)>": 100.0});
        d.failing_messages = vec![("<b>".into(), "s".into(), vec![])];
        let html = render_project_report(d);
        assert!(
            !html.contains("<script>alert"),
            "branch name must be escaped"
        );
        assert!(
            !html.contains("<img src=x"),
            "language name must be escaped"
        );
        assert!(!html.contains("<code><b></code>"), "sha must be escaped");
        assert!(html.contains("x&lt;script&gt;"));
    }

    fn dev_commit(title: &str, files: &[&str]) -> DevCommit {
        DevCommit {
            short_sha: "a1b2c3d4".into(),
            title: title.into(),
            time: "10:15".into(),
            files: files
                .iter()
                .map(|p| DevFile {
                    path: (*p).into(),
                    additions: 10,
                    deletions: 2,
                    is_new: p.contains("new"),
                    lang: "Rust".into(),
                })
                .collect(),
        }
    }

    fn dev_data() -> DevReportData<'static> {
        DevReportData {
            username: "ada",
            display_name: "Ada Example",
            hours: 24,
            // 2026-09-19 is a Saturday; 23:30 is off-hours.
            events: vec![
                json!({"created_at": "2026-09-19T12:00:00Z"}),
                json!({"created_at": "2026-09-16T23:30:00Z"}),
                json!({"created_at": "2026-09-16T10:00:00Z"}),
            ],
            project_count: 2,
            total_additions: 60,
            total_deletions: 12,
            total_mr_merged: 1,
            all_commits: vec![
                (
                    "acme/core/api".into(),
                    dev_commit(
                        "fix: PROJ-7 hitfix parser",
                        &["src/lib.rs", "tests/parser_test.rs"],
                    ),
                ),
                (
                    "acme/core/api".into(),
                    dev_commit("relase prep", &["src/new_mod.rs"]),
                ),
                (
                    "acme/web/site".into(),
                    dev_commit("hitfix again <b>", &["index.ts"]),
                ),
            ],
            all_files: 4,
            mrs: vec![
                json!({"iid": 3, "title": "Parser", "target_branch": "main", "reviewers": [],
                       "author": {"username": "ada"}, "merged_by": {"username": "ada"}}),
                json!({"iid": 4, "title": "Release", "target_branch": "release-RC1", "reviewers": [{"id": 1}]}),
                json!({"iid": 5, "title": "WIP", "draft": true, "target_branch": "main"}),
            ],
        }
    }

    #[test]
    fn golden_dev_report() {
        crate::golden::assert_golden("reports/dev.html", &render_dev_report(dev_data()));
    }

    #[test]
    fn dev_observations_count_each_signal_once() {
        let d = dev_data();
        let obs = dev_observations(&d.all_commits, &d.events, &d.mrs);
        let text: Vec<&str> = obs.iter().map(|(_, m)| m.as_str()).collect();
        let joined = text.join("\n");
        assert!(joined.contains("1 MR(s) merged by their own author"));
        // "hitfix" appears in two non-adjacent commits: listed once.
        assert_eq!(joined.matches("\"hitfix\"").count(), 1, "{joined}");
        assert!(joined.contains("\"relase\" &rarr; \"release\""));
        assert!(joined.contains("1 of 3 commits include test files (33%)"));
        assert!(joined.contains("1 event(s) on Saturday/Sunday"));
        assert!(joined.contains("1 event(s) before 7am or after 10pm"));
        assert!(joined.contains("1 of 3 commits reference tickets (33%)"));
        assert!(joined.contains("2 of 3 open MRs have no reviewers (66%)"));
    }

    #[test]
    fn dev_report_escapes_names_titles_and_branches() {
        let mut d = dev_data();
        d.display_name = "<script>x</script>";
        d.mrs = vec![json!({"iid": 1, "title": "t", "target_branch": "a<img src=x>"})];
        let html = render_dev_report(d);
        assert!(!html.contains("<script>x"), "display name must be escaped");
        assert!(
            !html.contains("<img src=x>"),
            "target branch must be escaped"
        );
        assert!(!html.contains("again <b>"), "commit title must be escaped");
    }

    #[test]
    fn golden_project_report() {
        crate::golden::assert_golden("reports/project.html", &render_project_report(data()));
    }

    #[test]
    fn the_project_report_is_a_complete_document_with_the_gathered_facts() {
        let html = render_project_report(data());
        assert!(html.contains("<html") && html.trim_end().ends_with("</html>"));
        assert!(html.contains("widgets") && html.contains("Example service"));
        assert!(html.contains("3.0 MB"), "repository size is humanised");
        assert!(html.contains("Rust"), "languages appear");
        assert!(
            html.contains("updated stuff"),
            "a failing commit message is shown"
        );
    }

    #[test]
    fn files_are_listed_worst_first_and_violations_are_ranked_by_frequency() {
        let html = render_project_report(data());
        let bad = html.find("src/bad.rs").expect("bad listed");
        let mid = html.find("src/mid.rs").expect("mid listed");
        let good = html.find("src/good.rs");
        assert!(bad < mid, "worst file first");
        if let Some(g) = good {
            assert!(mid < g, "best file last");
        }
        // G003 occurs twice, G002 once — the more frequent issue ranks first.
        let g3 = html.find("G003").expect("G003 listed");
        let g2 = html.find("G002").expect("G002 listed");
        assert!(g3 < g2, "issues ranked by frequency");
    }

    #[test]
    fn an_empty_analysis_does_not_divide_by_zero() {
        let mut d = data();
        d.all_metrics.clear();
        d.total_source = 0;
        d.commit_total = 0;
        let html = render_project_report(d);
        assert!(!html.contains("NaN"), "no NaN from an empty average");
        assert!(html.contains("</html>"));
    }

    #[test]
    fn hostile_text_in_gathered_data_is_escaped() {
        let mut d = data();
        d.project_desc = "<img src=x onerror=alert(1)>";
        d.failing_messages[0].1 = "<script>alert(1)</script>".into();
        let html = render_project_report(d);
        assert!(
            !html.contains("<img src=x onerror"),
            "description must be escaped"
        );
        assert!(
            !html.contains("<script>alert(1)</script>"),
            "commit subject must be escaped"
        );
    }
}
