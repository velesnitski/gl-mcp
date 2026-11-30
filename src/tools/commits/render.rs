//! commits: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Format files as summary only (no diff content) — minimal tokens.
pub(super) fn format_summary(
    files: &[DiffFile],
    skipped: &[(String, usize, usize)],
) -> Vec<String> {
    let mut by_lang: BTreeMap<&str, (usize, usize, usize)> = BTreeMap::new();
    for f in files {
        let e = by_lang.entry(&f.lang).or_default();
        e.0 += 1;
        e.1 += f.additions;
        e.2 += f.deletions;
    }

    let mut parts = Vec::new();
    // Language breakdown
    for (lang, (count, add, del)) in &by_lang {
        parts.push(format!("- **{lang}**: {count} files (+{add} -{del})"));
    }

    // File list (compact, no diffs)
    parts.push(String::new());
    for f in files {
        parts.push(format!(
            "  {}{} +{} -{} [{}]",
            f.path, f.status, f.additions, f.deletions, f.lang
        ));
    }

    if !skipped.is_empty() {
        let total_add: usize = skipped.iter().map(|(_, a, _)| a).sum();
        let total_del: usize = skipped.iter().map(|(_, _, d)| d).sum();
        parts.push(format!(
            "\n*Skipped {} generated/lock files (+{total_add} -{total_del})*",
            skipped.len()
        ));
    }
    parts
}

/// Format files with full diffs grouped by language.
pub(super) fn format_full_diffs(
    files: &[DiffFile],
    skipped: &[(String, usize, usize)],
    max_lines_per_file: usize,
    compact: bool,
) -> Vec<String> {
    let mut by_language: BTreeMap<&str, Vec<&DiffFile>> = BTreeMap::new();
    for f in files {
        by_language.entry(&f.lang).or_default().push(f);
    }

    let mut parts = Vec::new();

    for (lang, lang_files) in &by_language {
        let total_add: usize = lang_files.iter().map(|f| f.additions).sum();
        let total_del: usize = lang_files.iter().map(|f| f.deletions).sum();

        if compact {
            parts.push(format!(
                "{lang}|{}f|+{total_add}|-{total_del}",
                lang_files.len()
            ));
        } else {
            parts.push(format!(
                "### {} ({} files, +{} -{})",
                lang,
                lang_files.len(),
                total_add,
                total_del,
            ));
        }
        parts.push(String::new());

        for f in lang_files {
            let (display_diff, truncated) = truncate_diff(&f.diff_text, max_lines_per_file);

            if compact {
                parts.push(format!(
                    "{}{}|+{}|-{}",
                    f.path, f.status, f.additions, f.deletions
                ));
                if !display_diff.is_empty() {
                    parts.push(display_diff);
                }
            } else {
                parts.push(format!(
                    "**{}{}** (+{} -{})",
                    f.path, f.status, f.additions, f.deletions
                ));
                if !display_diff.is_empty() {
                    parts.push(format!("```diff\n{display_diff}\n```"));
                }
            }

            if truncated > 0 {
                parts.push(format!("*...{truncated} more lines truncated*"));
            }
            parts.push(String::new());
        }
    }

    if !skipped.is_empty() {
        let total_add: usize = skipped.iter().map(|(_, a, _)| a).sum();
        let total_del: usize = skipped.iter().map(|(_, _, d)| d).sum();
        if compact {
            parts.push(format!(
                "Skipped|{}f|+{total_add}|-{total_del}",
                skipped.len()
            ));
        } else {
            parts.push(format!(
                "### Skipped ({} files, +{} -{})",
                skipped.len(),
                total_add,
                total_del,
            ));
        }
        for (path, add, del) in skipped {
            parts.push(format!("- {path} (+{add} -{del})"));
        }
    }
    parts
}

/// Rendering half of [`list_commits`]: data in, text out — testable without GitLab.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_list_commits(
    author: &str,
    summary_only: bool,
    all_commits: Vec<Value>,
) -> String {
    // Client-side author filter: case-insensitive contains on name AND email
    let commits: Vec<&Value> = if author.is_empty() {
        all_commits.iter().collect()
    } else {
        let query = author.to_lowercase();
        all_commits
            .iter()
            .filter(|c| {
                let name = c["author_name"].as_str().unwrap_or("").to_lowercase();
                let email = c["author_email"].as_str().unwrap_or("").to_lowercase();
                name.contains(&query) || email.contains(&query)
            })
            .collect()
    };

    if commits.is_empty() {
        return "No commits found.".to_string();
    }

    if summary_only {
        // Compact: one line per commit
        let mut lines = vec![format!("{} commits (sha|date|author|title)", commits.len())];
        for c in &commits {
            let sha = c["short_id"].as_str().unwrap_or("?");
            let title = c["title"].as_str().unwrap_or("?");
            let author = c["author_name"].as_str().unwrap_or("?");
            // Date is what a scan is usually ordered and filtered by — without it every
            // interesting commit needs a second call just to place it in time.
            let date = c["committed_date"]
                .as_str()
                .and_then(|d| d.get(..10))
                .unwrap_or("?");
            lines.push(format!("{sha}|{date}|{author}|{title}"));
        }
        return lines.join("\n");
    }

    let mut by_author: BTreeMap<String, Vec<&&Value>> = BTreeMap::new();
    for c in &commits {
        let author = c["author_name"].as_str().unwrap_or("Unknown").to_string();
        by_author.entry(author).or_default().push(c);
    }

    let mut lines = vec![format!("**Found: {} commits**\n", commits.len())];
    lines.push("### By author".to_string());
    for (author, author_commits) in &by_author {
        lines.push(format!(
            "- **{}**: {} commits",
            author,
            author_commits.len()
        ));
    }
    lines.push(String::new());
    lines.push("### Commits".to_string());
    for c in &commits {
        let sha = c["short_id"].as_str().unwrap_or("?");
        let title = c["title"].as_str().unwrap_or("?");
        let author = c["author_name"].as_str().unwrap_or("?");
        let date = c["created_at"].as_str().unwrap_or("?");
        let date_short = date.get(..16).unwrap_or(date);
        lines.push(format!("- `{sha}` {title} — @{author} ({date_short})"));
    }
    lines.join("\n")
}

/// Blame chunks as returned by GitLab, rendered with line numbers and an author roll-up.
pub(crate) fn render_blame(
    file_path: &str,
    ref_name: &str,
    first_line: usize,
    chunks: &[Value],
) -> String {
    if chunks.is_empty() {
        return format!(
            "No blame for `{file_path}` at `{ref_name}` — empty file or a range past its end."
        );
    }
    let mut per_author: BTreeMap<String, usize> = BTreeMap::new();
    let mut body: Vec<String> = Vec::new();
    let mut line_no = first_line;
    let mut shown = 0usize;
    let mut total = 0usize;
    for chunk in chunks {
        let commit = &chunk["commit"];
        let lines: Vec<&str> = chunk["lines"]
            .as_array()
            .map(|a| a.iter().map(|l| l.as_str().unwrap_or("")).collect())
            .unwrap_or_default();
        let author = commit["author_name"].as_str().unwrap_or("?");
        *per_author.entry(author.to_string()).or_default() += lines.len();
        total += lines.len();
        if shown < BLAME_MAX_LINES {
            let sha = commit["id"].as_str().unwrap_or("?");
            let date = commit["authored_date"]
                .as_str()
                .and_then(|d| d.get(..10))
                .unwrap_or("?");
            let subject = commit["message"]
                .as_str()
                .unwrap_or("")
                .lines()
                .next()
                .unwrap_or("");
            body.push(format!(
                "`{}` {date} {author} — {subject}",
                sha.get(..8).unwrap_or(sha)
            ));
            for l in &lines {
                if shown < BLAME_MAX_LINES {
                    body.push(format!("{line_no:>5} │ {l}"));
                    shown += 1;
                }
                line_no += 1;
            }
        } else {
            line_no += lines.len();
        }
    }
    let last_line = line_no - 1;
    let mut authors: Vec<(String, usize)> = per_author.into_iter().collect();
    authors.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let roll_up = authors
        .iter()
        .map(|(a, n)| format!("{a} {n} ({:.0}%)", *n as f64 / total.max(1) as f64 * 100.0))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = vec![
        format!("**Blame `{file_path}`** at `{ref_name}` — lines {first_line}–{last_line}"),
        format!("Authors: {roll_up}"),
        String::new(),
    ];
    out.extend(body);
    if shown < total {
        out.push(format!(
            "\n_Showing {shown} of {total} lines — pass start_line/end_line for the rest._"
        ));
    }
    out.join("\n")
}

pub(crate) fn render_merge_base(refs: &[String], commit: &Value) -> String {
    let sha = commit["id"].as_str().unwrap_or("?");
    format!(
        "**Merge base of {}:** `{}` ({}) by {} — {}\n\n_Changes since then: `compare_branches` from this commit to each ref._",
        refs.iter()
            .map(|r| format!("`{r}`"))
            .collect::<Vec<_>>()
            .join(", "),
        sha.get(..8).unwrap_or(sha),
        commit["committed_date"]
            .as_str()
            .and_then(|d| d.get(..10))
            .unwrap_or("?"),
        commit["author_name"].as_str().unwrap_or("?"),
        commit["title"].as_str().unwrap_or(""),
    )
}
