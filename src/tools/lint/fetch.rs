//! lint: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Validate a single commit against rules. Returns only violations.
pub async fn validate_commit(client: &GitLabClient, project_id: &str, sha: &str) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    // Fetch commit metadata
    let commit: Value = client
        .get(
            &format!("/projects/{encoded}/repository/commits/{sha}"),
            &[],
        )
        .await?;

    let message = commit["message"].as_str().unwrap_or("");
    let author = commit["author_name"].as_str().unwrap_or("?");
    let short_sha = commit["short_id"]
        .as_str()
        .unwrap_or(&sha[..8.min(sha.len())]);

    // Fetch diffs
    let diffs: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/repository/commits/{sha}/diff"),
            &[],
        )
        .await?;

    let mut violations: Vec<Violation> = Vec::new();

    // Check commit message rules
    let global_rules = get_compiled_rules("global");
    for cr in global_rules {
        if cr.rule.applies_to == "commit_message" && matches_compiled_rule(cr, message.trim(), "") {
            violations.push(Violation {
                rule_id: cr.rule.id.clone(),
                severity: cr.rule.severity,
                name: cr.rule.name.clone(),
                file: "(commit message)".into(),
                line: 0,
                code: message.trim().to_string(),
                message: cr.rule.message.clone(),
            });
        }
    }

    // Check each diff file
    // Track per-rule-per-file violation counts for capping
    let mut rule_file_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut suppressed: BTreeMap<(String, String), usize> = BTreeMap::new();

    for diff in &diffs {
        let file_path = diff["new_path"].as_str().unwrap_or("?");
        let diff_text = diff["diff"].as_str().unwrap_or("");

        // Skip data files, generated code, binary-like files
        if should_skip_lint_file(file_path) {
            continue;
        }

        let lang = detect_language(file_path);
        let compiled_rules = get_compiled_rules(lang);

        // Count additions for file_stats rules
        let mut additions: u64 = 0;

        for (i, line) in diff_text.lines().enumerate() {
            // Only check added lines
            if !line.starts_with('+') || line.starts_with("+++") {
                if line.starts_with('+') {
                    additions += 1;
                }
                continue;
            }
            additions += 1;
            let clean_line = &line[1..]; // strip leading +

            for cr in compiled_rules {
                if (cr.rule.applies_to.is_empty() || cr.rule.applies_to == "line")
                    && matches_compiled_rule(cr, clean_line, file_path)
                {
                    let key = (cr.rule.id.clone(), file_path.to_string());
                    let count = rule_file_counts.entry(key.clone()).or_insert(0);
                    *count += 1;

                    if *count <= MAX_VIOLATIONS_PER_RULE_PER_FILE {
                        violations.push(Violation {
                            rule_id: cr.rule.id.clone(),
                            severity: cr.rule.severity,
                            name: cr.rule.name.clone(),
                            file: file_path.to_string(),
                            line: i + 1,
                            code: clean_line.chars().take(120).collect(),
                            message: cr.rule.message.clone(),
                        });
                    } else {
                        *suppressed.entry(key).or_insert(0) += 1;
                    }
                }
            }

            // EOF check
            if compiled_rules
                .iter()
                .any(|cr| cr.rule.applies_to == "file_end")
                && line.contains("No newline at end of file")
            {
                violations.push(Violation {
                    rule_id: "PHP012".into(),
                    severity: RuleSeverity::Info,
                    name: "No newline at EOF".into(),
                    file: file_path.to_string(),
                    line: i + 1,
                    code: String::new(),
                    message: "Missing newline at end of file".into(),
                });
            }
        }

        // File stats rules (e.g., large file)
        for cr in compiled_rules {
            if cr.rule.applies_to == "file_stats"
                && cr.rule.max_additions > 0
                && additions > cr.rule.max_additions
            {
                violations.push(Violation {
                    rule_id: cr.rule.id.clone(),
                    severity: cr.rule.severity,
                    name: cr.rule.name.clone(),
                    file: file_path.to_string(),
                    line: 0,
                    code: format!("+{additions} lines"),
                    message: cr.rule.message.clone(),
                });
            }
        }
    }

    // Format output
    if violations.is_empty() {
        return Ok(format!(
            "**{project_id} `{short_sha}`** by {author} — **No violations** ({} files checked)",
            diffs.len()
        ));
    }

    // Group by severity
    let mut by_severity: BTreeMap<RuleSeverity, Vec<&Violation>> = BTreeMap::new();
    for v in &violations {
        by_severity.entry(v.severity).or_default().push(v);
    }

    let total_suppressed: usize = suppressed.values().sum();
    let total_shown = violations.len();

    let mut lines = vec![
        format!(
            "**{project_id} `{short_sha}`** by {author} — **{} violations** ({} files)",
            total_shown + total_suppressed,
            diffs.len()
        ),
        String::new(),
    ];

    for (sev, sevs) in &by_severity {
        {
            lines.push(format!(
                "### {} {} ({})",
                sev.icon(),
                sev.heading(),
                sevs.len()
            ));
            for v in sevs {
                let loc = if v.line > 0 {
                    format!("{}:{}", v.file, v.line)
                } else {
                    v.file.clone()
                };
                let code_preview = if v.code.is_empty() {
                    String::new()
                } else {
                    format!("\n  `{}`", v.code)
                };
                lines.push(format!(
                    "- **[{}]** {} — {}{}\n  {loc}",
                    v.rule_id, v.name, v.message, code_preview
                ));
            }
            lines.push(String::new());
        }
    }

    // Show suppressed violations summary
    if total_suppressed > 0 {
        lines.push(format!("*{total_suppressed} more violations suppressed (max {MAX_VIOLATIONS_PER_RULE_PER_FILE} per rule per file):*"));
        for ((rule_id, file), count) in &suppressed {
            let short_file = file.rsplit('/').next().unwrap_or(file);
            lines.push(format!("- [{rule_id}] {short_file}: +{count} more"));
        }
    }

    Ok(lines.join("\n"))
}

/// Validate all commits in an MR.
pub async fn validate_mr(client: &GitLabClient, project_id: &str, mr_iid: u64) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    // Get MR commits
    let commits: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/merge_requests/{mr_iid}/commits"),
            &[("per_page", "50")],
        )
        .await?;

    if commits.is_empty() {
        return Ok(format!("No commits in MR !{mr_iid}."));
    }

    let mut all_output = vec![format!(
        "## Validation: {project_id} !{mr_iid} ({} commits)\n",
        commits.len()
    )];

    let mut total_violations = 0u64;
    let mut total_critical = 0u64;

    for commit in &commits {
        let sha = commit["id"].as_str().unwrap_or("?");
        let result = validate_commit(client, project_id, sha).await?;

        // Count violations from result
        if result.contains("No violations") {
            // Skip clean commits in MR report
            continue;
        }

        total_violations += 1;
        if result.contains("CRITICAL") {
            total_critical += 1;
        }

        all_output.push(result);
        all_output.push("---".into());
    }

    if total_violations == 0 {
        return Ok(format!(
            "## {project_id} !{mr_iid} — **All clean** ({} commits, 0 violations)",
            commits.len()
        ));
    }

    // Summary at top
    let summary = format!(
        "**Summary:** {} commits with violations ({} critical)\n",
        total_violations, total_critical
    );
    all_output.insert(1, summary);

    Ok(all_output.join("\n"))
}

/// Validate MR using the unified changes diff (not individual commits).
/// This catches issues in squashed MRs where commit diffs are minimal.
pub async fn validate_mr_changes(
    client: &GitLabClient,
    project_id: &str,
    mr_iid: u64,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    // Fetch MR metadata
    let mr: Value = client
        .get(&format!("/projects/{encoded}/merge_requests/{mr_iid}"), &[])
        .await?;
    let title = mr["title"].as_str().unwrap_or("?");
    let author = mr["author"]["username"].as_str().unwrap_or("?");

    // Fetch unified changes (full diff, not per-commit)
    let mr_detail: Value = client
        .get(
            &format!("/projects/{encoded}/merge_requests/{mr_iid}/changes"),
            &[("access_raw_diffs", "true")],
        )
        .await?;

    let changes = mr_detail["changes"].as_array();
    let diffs = match changes {
        Some(c) if !c.is_empty() => c,
        _ => {
            return Ok(format!(
                "**{project_id} !{mr_iid}** by @{author} — **No changes found**"
            ));
        }
    };

    let mut violations: Vec<Violation> = Vec::new();
    let mut rule_file_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut suppressed: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut files_checked = 0usize;

    for diff in diffs {
        let file_path = diff["new_path"].as_str().unwrap_or("?");
        let diff_text = diff["diff"].as_str().unwrap_or("");

        if should_skip_lint_file(file_path) || diff_text.is_empty() {
            continue;
        }
        files_checked += 1;

        let lang = detect_language(file_path);
        let compiled_rules = get_compiled_rules(lang);

        let mut additions: u64 = 0;

        for (i, line) in diff_text.lines().enumerate() {
            if !line.starts_with('+') || line.starts_with("+++") {
                if line.starts_with('+') {
                    additions += 1;
                }
                continue;
            }
            additions += 1;
            let clean_line = &line[1..];

            for cr in compiled_rules {
                if (cr.rule.applies_to.is_empty() || cr.rule.applies_to == "line")
                    && matches_compiled_rule(cr, clean_line, file_path)
                {
                    let key = (cr.rule.id.clone(), file_path.to_string());
                    let count = rule_file_counts.entry(key.clone()).or_insert(0);
                    *count += 1;

                    if *count <= MAX_VIOLATIONS_PER_RULE_PER_FILE {
                        violations.push(Violation {
                            rule_id: cr.rule.id.clone(),
                            severity: cr.rule.severity,
                            name: cr.rule.name.clone(),
                            file: file_path.to_string(),
                            line: i + 1,
                            code: clean_line.chars().take(120).collect(),
                            message: cr.rule.message.clone(),
                        });
                    } else {
                        *suppressed.entry(key).or_insert(0) += 1;
                    }
                }
            }
        }

        // File stats rules
        for cr in compiled_rules {
            if cr.rule.applies_to == "file_stats"
                && cr.rule.max_additions > 0
                && additions > cr.rule.max_additions
            {
                violations.push(Violation {
                    rule_id: cr.rule.id.clone(),
                    severity: cr.rule.severity,
                    name: cr.rule.name.clone(),
                    file: file_path.to_string(),
                    line: 0,
                    code: format!("+{additions} lines"),
                    message: cr.rule.message.clone(),
                });
            }
        }
    }

    if violations.is_empty() {
        return Ok(format!(
            "**{project_id} !{mr_iid}** \"{}\" by @{author} — **No violations** ({files_checked} files checked)",
            title
        ));
    }

    let mut by_severity: BTreeMap<RuleSeverity, Vec<&Violation>> = BTreeMap::new();
    for v in &violations {
        by_severity.entry(v.severity).or_default().push(v);
    }

    let total_suppressed: usize = suppressed.values().sum();
    let total_shown = violations.len();

    let mut lines = vec![
        format!(
            "**{project_id} !{mr_iid}** \"{}\" by @{author} — **{} violations** ({files_checked} files)",
            title,
            total_shown + total_suppressed
        ),
        String::new(),
    ];

    for (sev, sevs) in &by_severity {
        {
            lines.push(format!(
                "### {} {} ({})",
                sev.icon(),
                sev.heading(),
                sevs.len()
            ));
            for v in sevs {
                let loc = if v.line > 0 {
                    format!("{}:{}", v.file, v.line)
                } else {
                    v.file.clone()
                };
                let code_preview = if v.code.is_empty() {
                    String::new()
                } else {
                    format!("\n  `{}`", v.code)
                };
                lines.push(format!(
                    "- **[{}]** {} — {}{}\n  {loc}",
                    v.rule_id, v.name, v.message, code_preview
                ));
            }
            lines.push(String::new());
        }
    }

    if total_suppressed > 0 {
        lines.push(format!("*{total_suppressed} more violations suppressed (max {MAX_VIOLATIONS_PER_RULE_PER_FILE} per rule per file):*"));
        for ((rule_id, file), count) in &suppressed {
            let short_file = file.rsplit('/').next().unwrap_or(file);
            lines.push(format!("- [{rule_id}] {short_file}: +{count} more"));
        }
    }

    Ok(lines.join("\n"))
}

pub async fn analyze_file(
    client: &GitLabClient,
    project_id: &str,
    file_path: &str,
    ref_name: &str,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let encoded_path = urlencoding::encode(file_path);
    let ref_param = if ref_name.is_empty() {
        "HEAD"
    } else {
        ref_name
    };

    let file_info: Value = client
        .get(
            &format!("/projects/{encoded}/repository/files/{encoded_path}"),
            &[("ref", ref_param)],
        )
        .await?;

    let content = crate::tools::encoding::file_text(&file_info)?;

    Ok(analyze_content(file_path, ref_param, &content))
}

/// Analyze all source files in a project: fetch tree, fetch file contents concurrently,
/// compute quality metrics, return aggregate report.
pub async fn analyze_project(
    client: &GitLabClient,
    project_id: &str,
    ref_name: &str,
    max_files: usize,
    summary_only: bool,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let ref_param = if ref_name.is_empty() {
        "HEAD"
    } else {
        ref_name
    };

    // 1. Fetch recursive tree
    let entries: Vec<Value> = client
        .get_all_pages(
            &format!("/projects/{encoded}/repository/tree"),
            &[("recursive", "true"), ("ref", ref_param)],
            5,
        )
        .await?;

    // 2. Filter to source files only
    let skip_extensions: &[&str] = &[
        ".xcframework",
        ".framework",
        ".a",
        ".dylib",
        ".so",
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
        ".lock",
        ".sum",
        ".map",
        ".min.js",
        ".min.css",
        ".pb.go",
        ".xcassets",
        ".plist",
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
        ".dat",
        ".bin",
        ".db",
        ".sqlite",
    ];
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

    let source_files: Vec<&str> = entries
        .iter()
        .filter_map(|e| {
            if e["type"].as_str() != Some("blob") {
                return None;
            }
            let path = e["path"].as_str()?;
            // Allow Info.plist but skip other .plist
            if path.ends_with(".plist") && !path.ends_with("Info.plist") {
                return None;
            }
            if skip_extensions.iter().any(|ext| path.ends_with(ext)) {
                return None;
            }
            if skip_dirs.iter().any(|dir| path.contains(dir)) {
                return None;
            }
            Some(path)
        })
        .collect();

    let total_source = source_files.len();
    let files_to_analyze: Vec<&str> = source_files.into_iter().take(max_files).collect();

    if files_to_analyze.is_empty() {
        return Ok(format!(
            "No source files found in {project_id} at {ref_param}."
        ));
    }

    // 3. Fetch file contents concurrently in batches of 10, compute metrics via shared helper.
    let mut all_metrics: Vec<FileMetricsPub> = Vec::new();

    for chunk in files_to_analyze.chunks(10) {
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

            // A file that does not decode is skipped, like one that failed to
            // fetch — scoring a corrupted payload would report a fiction.
            let Ok(content) = crate::tools::encoding::file_text(&file_info) else {
                continue;
            };
            let lang = detect_language(&file_path);

            all_metrics.push(compute_file_metrics(&file_path, &content, lang));
        }
    }

    if all_metrics.is_empty() {
        return Ok(format!("Could not analyze any files in {project_id}."));
    }

    // 4. Aggregate and format
    // Sort by score ascending (worst first for the table, but we show sorted)
    all_metrics.sort_by_key(|a| a.score);

    // Grade counts
    let mut grade_counts: BTreeMap<Grade, usize> = BTreeMap::new();
    for m in &all_metrics {
        *grade_counts.entry(m.grade).or_insert(0) += 1;
    }

    let total_analyzed = all_metrics.len();
    let avg_score: f64 =
        all_metrics.iter().map(|m| m.score as f64).sum::<f64>() / total_analyzed as f64;
    let avg_grade = Grade::from_score(avg_score as i32);

    if summary_only {
        let grade_a = grade_counts.get(&Grade::A).copied().unwrap_or(0);
        let grade_b = grade_counts.get(&Grade::B).copied().unwrap_or(0);
        let grade_c = grade_counts.get(&Grade::C).copied().unwrap_or(0);
        let grade_d = grade_counts.get(&Grade::D).copied().unwrap_or(0);
        let grade_f = grade_counts.get(&Grade::F).copied().unwrap_or(0);

        // Collect top issues
        let mut issue_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
        for m in &all_metrics {
            for (rule_id, name) in &m.violation_details {
                *issue_counts
                    .entry((rule_id.clone(), name.clone()))
                    .or_insert(0) += 1;
            }
        }
        let mut sorted_issues: Vec<_> = issue_counts.into_iter().collect();
        sorted_issues.sort_by_key(|x| std::cmp::Reverse(x.1));
        let top_issues: Vec<String> = sorted_issues
            .iter()
            .take(3)
            .map(|((_, name), count)| format!("{name} ({count})"))
            .collect();
        let issues_str = if top_issues.is_empty() {
            "none".to_string()
        } else {
            top_issues.join(", ")
        };

        return Ok(format!(
            "{project_id}: {total_analyzed} files, avg {:.0}/100 ({avg_grade}). A:{grade_a} B:{grade_b} C:{grade_c} D:{grade_d} F:{grade_f}. Top issues: {issues_str}",
            avg_score
        ));
    }

    let mut out = vec![
        format!("## Project Quality: {project_id}\n"),
        format!(
            "**Files analyzed:** {} of {} source files | **Branch:** {}\n",
            total_analyzed, total_source, ref_param
        ),
        "### Summary".to_string(),
        "| Grade | Files | % |".to_string(),
        "|-------|-------|---|".to_string(),
    ];

    for g in Grade::ALL {
        let range = g.band();
        let count = grade_counts.get(&g).copied().unwrap_or(0);
        let pct = if total_analyzed > 0 {
            count as f64 / total_analyzed as f64 * 100.0
        } else {
            0.0
        };
        out.push(format!("| {} ({}) | {} | {:.0}% |", g, range, count, pct));
    }

    out.push(format!(
        "\n**Average score:** {:.0}/100 ({})\n",
        avg_score, avg_grade
    ));

    // Files table (sorted by score ascending – worst at bottom)
    out.push("### Files by Score".to_string());
    out.push("| File | Lines | Functions | Max Nesting | Violations | Score | Grade |".to_string());
    out.push("|------|-------|-----------|-------------|------------|-------|-------|".to_string());

    // Show sorted best-to-worst
    let mut sorted_best_first = all_metrics.iter().collect::<Vec<_>>();
    sorted_best_first.sort_by_key(|x| std::cmp::Reverse(x.score));

    for m in &sorted_best_first {
        let short_path = m.path.rsplit('/').next().unwrap_or(&m.path);
        out.push(format!(
            "| {} | {} | {} | {} | {} | {} | {} |",
            short_path, m.total_lines, m.functions, m.max_nesting, m.violations, m.score, m.grade
        ));
    }

    // Top issues across all files
    let mut issue_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut issue_file_counts: BTreeMap<String, usize> = BTreeMap::new();
    for m in &all_metrics {
        let mut seen_rules: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (rule_id, name) in &m.violation_details {
            *issue_counts
                .entry((rule_id.clone(), name.clone()))
                .or_insert(0) += 1;
            if seen_rules.insert(rule_id.clone()) {
                *issue_file_counts.entry(rule_id.clone()).or_insert(0) += 1;
            }
        }
    }

    if !issue_counts.is_empty() {
        let mut sorted_issues: Vec<_> = issue_counts.iter().collect();
        sorted_issues.sort_by(|a, b| b.1.cmp(a.1));

        out.push("\n### Top Issues (across all files)".to_string());
        for ((rule_id, name), count) in sorted_issues.iter().take(10) {
            let files = issue_file_counts
                .get(rule_id.as_str())
                .copied()
                .unwrap_or(0);
            out.push(format!(
                "- **{name}** [{rule_id}]: {files} files, {count} occurrences"
            ));
        }
    }

    // Recommendations
    let bad_files: Vec<_> = all_metrics.iter().filter(|m| m.score < 60).collect();
    if !bad_files.is_empty() {
        out.push("\n### Recommendations".to_string());
        for m in &bad_files {
            let short_path = m.path.rsplit('/').next().unwrap_or(&m.path);
            let reason = if m.total_lines > 300 {
                format!(
                    "Grade {}, {} lines – needs splitting",
                    m.grade, m.total_lines
                )
            } else {
                format!("Grade {}, {} violations", m.grade, m.violations)
            };
            out.push(format!("- **{short_path}** — {reason}"));
        }
    }

    Ok(out.join("\n"))
}

/// Validate recent project commits against message conventions and code rules.
pub async fn validate_project_commits(
    client: &GitLabClient,
    project_id: &str,
    days: u32,
    branch: &str,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    let mut params: Vec<(&str, &str)> = vec![("since", &since), ("per_page", "100")];
    if !branch.is_empty() {
        params.push(("ref_name", branch));
    }

    let commits: Vec<Value> = client
        .get_all_pages(
            &format!("/projects/{encoded}/repository/commits"),
            &params,
            3,
        )
        .await?;

    if commits.is_empty() {
        return Ok(format!(
            "No commits in the last {days} days for {project_id}."
        ));
    }

    // Filter out merge commits
    let non_merge: Vec<&Value> = commits
        .iter()
        .filter(|c| {
            let msg = c["message"].as_str().unwrap_or("");
            !msg.starts_with("Merge branch") && !msg.starts_with("Merge remote")
        })
        .collect();

    let total = non_merge.len();
    if total == 0 {
        return Ok(format!(
            "Only merge commits in the last {days} days for {project_id}."
        ));
    }

    let mut conventional_pass = 0u32;
    let mut ticket_pass = 0u32;
    let mut length_pass = 0u32;
    let mut failing_messages: Vec<(String, String, Vec<String>)> = Vec::new(); // (sha, subject, issues)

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

    // Also run code validation on commits with diffs (sample up to 10)
    let sample_size = total.min(10);
    let mut commits_with_violations = 0u32;
    let mut critical_violations = 0u32;

    for commit in non_merge.iter().take(sample_size) {
        let sha = commit["id"].as_str().unwrap_or("?");
        let result = validate_commit(client, project_id, sha).await;
        if let Ok(ref text) = result
            && !text.contains("No violations")
        {
            commits_with_violations += 1;
            if text.contains("CRITICAL") {
                critical_violations += 1;
            }
        }
    }

    let branch_label = if branch.is_empty() { "default" } else { branch };
    let total_u32 = total as u32;

    let conv_pct = if total > 0 {
        conventional_pass as f64 / total as f64 * 100.0
    } else {
        0.0
    };
    let ticket_pct = if total > 0 {
        ticket_pass as f64 / total as f64 * 100.0
    } else {
        0.0
    };
    let length_pct = if total > 0 {
        length_pass as f64 / total as f64 * 100.0
    } else {
        0.0
    };

    let mut out = vec![
        format!("## Commit Quality: {project_id} (last {days} days, {total} commits)\n"),
        format!("**Branch:** {branch_label}\n"),
        "### Message Conventions".to_string(),
        "| Check | Pass | Fail | % |".to_string(),
        "|-------|------|------|---|".to_string(),
        format!(
            "| Conventional format | {} | {} | {:.0}% |",
            conventional_pass,
            total_u32 - conventional_pass,
            conv_pct
        ),
        format!(
            "| Ticket reference | {} | {} | {:.0}% |",
            ticket_pass,
            total_u32 - ticket_pass,
            ticket_pct
        ),
        format!(
            "| Subject length <72 | {} | {} | {:.0}% |",
            length_pass,
            total_u32 - length_pass,
            length_pct
        ),
    ];

    if !failing_messages.is_empty() {
        out.push("\n### Failing Messages".to_string());
        for (sha, subject, issues) in failing_messages.iter().take(20) {
            let short_subject: String = subject.chars().take(60).collect();
            out.push(format!(
                "- `{sha}` \"{}\" — {}",
                short_subject,
                issues.join(", ")
            ));
        }
        if failing_messages.len() > 20 {
            out.push(format!("  ...and {} more", failing_messages.len() - 20));
        }
    }

    if sample_size > 0 {
        out.push(format!(
            "\n### Code Violations (from diffs, {} commits sampled)",
            sample_size
        ));
        if commits_with_violations == 0 {
            out.push("No code violations found.".to_string());
        } else {
            out.push(format!(
                "- {} commits with violations, {} critical",
                commits_with_violations, critical_violations
            ));
        }
    }

    Ok(out.join("\n"))
}
