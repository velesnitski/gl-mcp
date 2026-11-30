//! reports: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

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
    all_metrics.sort_by_key(|a| a.score);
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
