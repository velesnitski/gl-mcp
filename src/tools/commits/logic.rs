//! commits: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

pub(super) fn should_skip_file(path: &str) -> bool {
    SKIP_FILES.iter().any(|f| path.ends_with(f)) || SKIP_PATTERNS.iter().any(|p| path.contains(p))
}

pub fn detect_language(path: &str) -> &str {
    match path.rsplit('.').next() {
        Some("php") => "PHP",
        Some("go") => "Go",
        Some("kt" | "kts") => "Kotlin",
        Some("java") => "Java",
        Some("swift") => "Swift",
        Some("ts" | "tsx") => "TypeScript",
        Some("js" | "jsx") => "JavaScript",
        Some("yml" | "yaml") => "YAML/Ansible",
        Some("rs") => "Rust",
        Some("py") => "Python",
        Some("rb") => "Ruby",
        Some("sh" | "bash") => "Shell",
        Some("sql") => "SQL",
        Some("vue") => "Vue",
        Some("css" | "scss" | "less") => "CSS",
        Some("html" | "twig") => "HTML",
        Some("json") => "JSON",
        Some("toml") => "TOML",
        Some("xml") => "XML",
        Some("md") => "Markdown",
        Some("gradle") => "Gradle",
        Some("j2") => "Jinja2/Ansible",
        Some("cfg" | "ini" | "conf") => "Config",
        Some("csv") => "CSV",
        Some("tf" | "tfvars") => "Terraform",
        Some("hcl") => "HCL",
        _ if path.contains("Dockerfile") => "Docker",
        _ if path.contains("Makefile") => "Make",
        _ if path.contains(".github/") || path.contains(".gitlab-ci") => "CI/CD",
        _ if path.contains("inventory/") => "Ansible/Inventory",
        _ if path.contains("ansible/") && !path.contains('.') => "Ansible/Inventory",
        _ if path.contains("ansible/") => "YAML/Ansible",
        _ => "Other",
    }
}

pub(super) fn count_diff_lines(diff: &str) -> (usize, usize) {
    let mut additions = 0;
    let mut deletions = 0;
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            additions += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            deletions += 1;
        }
    }
    (additions, deletions)
}

pub(super) fn truncate_diff(diff: &str, max_lines: usize) -> (String, usize) {
    let lines: Vec<&str> = diff.lines().collect();
    if lines.len() <= max_lines {
        return (diff.to_string(), 0);
    }
    let truncated = lines[..max_lines].join("\n");
    let remaining = lines.len() - max_lines;
    (truncated, remaining)
}

pub(super) fn process_diffs(
    diffs: &[Value],
    skip_generated: bool,
    file_filter: &str,
) -> (Vec<DiffFile>, Vec<(String, usize, usize)>) {
    let mut files = Vec::new();
    let mut skipped = Vec::new();

    for diff in diffs {
        let new_path = diff["new_path"].as_str().unwrap_or("?");
        let old_path = diff["old_path"].as_str().unwrap_or(new_path);
        let diff_text = diff["diff"].as_str().unwrap_or("");
        let is_new = diff["new_file"].as_bool().unwrap_or(false);
        let is_deleted = diff["deleted_file"].as_bool().unwrap_or(false);
        let is_renamed = diff["renamed_file"].as_bool().unwrap_or(false);

        let display_path = if is_renamed && old_path != new_path {
            format!("{old_path} → {new_path}")
        } else {
            new_path.to_string()
        };

        // File filter: only include matching file
        if !file_filter.is_empty()
            && !new_path.contains(file_filter)
            && !old_path.contains(file_filter)
        {
            continue;
        }

        let (additions, deletions) = count_diff_lines(diff_text);

        if skip_generated && should_skip_file(new_path) {
            skipped.push((display_path, additions, deletions));
            continue;
        }

        let status = if is_new {
            " (new)"
        } else if is_deleted {
            " (deleted)"
        } else if is_renamed {
            " (renamed)"
        } else {
            ""
        };

        files.push(DiffFile {
            path: display_path,
            lang: detect_language(new_path).to_string(),
            status,
            additions,
            deletions,
            diff_text: diff_text.to_string(),
        });
    }
    (files, skipped)
}

/// Get file content at a specific ref.
/// Pick a 1-indexed, inclusive line window out of `content`.
///
/// Returns the selected lines with their original numbers plus the file's true line
/// count — the caller must always be able to say what it did **not** show. A window
/// past the end of the file is an error rather than an empty success: silently
/// returning nothing for line 900 of a 200-line file is the same
/// absence-reads-as-a-value failure this server keeps having to fix.
pub(crate) fn select_lines(
    content: &str,
    start: Option<usize>,
    end: Option<usize>,
) -> std::result::Result<NumberedLines<'_>, String> {
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    if start.is_none() && end.is_none() {
        return Ok((
            lines
                .into_iter()
                .enumerate()
                .map(|(i, l)| (i + 1, l))
                .collect(),
            total,
        ));
    }
    let s = start.unwrap_or(1);
    if s == 0 {
        return Err("`start_line` is 1-indexed; 0 is not a line.".to_string());
    }
    if s > total {
        return Err(format!(
            "`start_line` {s} is past the end of the file, which has {total} lines."
        ));
    }
    let e = end.unwrap_or(total).min(total);
    if e < s {
        return Err(format!("`end_line` {e} is before `start_line` {s}."));
    }
    Ok((
        lines[s - 1..e]
            .iter()
            .enumerate()
            .map(|(i, l)| (s + i, *l))
            .collect(),
        total,
    ))
}

/// Validate the requested window. Only a start → a default-size window from it.
pub(crate) fn blame_range(start: Option<u32>, end: Option<u32>) -> Result<Option<(u32, u32)>> {
    match (start, end) {
        (None, None) => Ok(None),
        (Some(0), _) | (_, Some(0)) => Err(Error::user_input("line numbers start at 1.")),
        (Some(s), None) => Ok(Some((s, s + BLAME_DEFAULT_WINDOW - 1))),
        (None, Some(e)) => Ok(Some((1, e))),
        (Some(s), Some(e)) if e < s => Err(Error::user_input(format!(
            "end_line {e} is before start_line {s}."
        ))),
        (Some(s), Some(e)) => Ok(Some((s, e))),
    }
}

/// A push larger than this is treated as a branch sync, not authored work.
const BULK_PUSH: u64 = 20;

/// Head-commit titles GitLab and git write for merge commits.
const MERGE_TITLES: &[&str] = &[
    "Merge branch ",
    "Merge remote-tracking branch ",
    "Merge pull request ",
    "Merge tag ",
    "Merge commit ",
];

/// What one push event contributes to activity counts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PushCount {
    /// Commits credited as the pusher's own work.
    pub commits: u64,
    /// The push was a merge (merge head commit) or a bulk branch sync.
    pub merge: bool,
}

/// Classify a user event: `None` unless it is a push. A merge push credits no
/// commits: its count includes commits other people wrote (a lead merging a
/// feature branch, a developer merging the default branch into theirs).
pub(crate) fn classify_push(event: &Value) -> Option<PushCount> {
    let action = event["action_name"].as_str().unwrap_or("");
    if action != "pushed to" && action != "pushed new" {
        return None;
    }
    let data = &event["push_data"];
    let raw = data["commit_count"].as_u64().unwrap_or(1);
    let title = data["commit_title"].as_str().unwrap_or("");
    let merge = raw > BULK_PUSH || MERGE_TITLES.iter().any(|p| title.starts_with(p));
    Some(PushCount {
        commits: if merge { 0 } else { raw },
        merge,
    })
}

#[cfg(test)]
mod push_tests {
    use super::*;
    use serde_json::json;

    fn push(count: u64, title: &str) -> Value {
        json!({"action_name": "pushed to",
               "push_data": {"commit_count": count, "commit_title": title}})
    }

    #[test]
    fn plain_push_credits_its_commits() {
        assert_eq!(
            classify_push(&push(3, "fix: retry on timeout")),
            Some(PushCount {
                commits: 3,
                merge: false
            })
        );
    }

    #[test]
    fn merge_head_credits_nothing_whatever_the_size() {
        for title in [
            "Merge branch 'feature/x' into 'main'",
            "Merge remote-tracking branch 'origin/main' into feature",
        ] {
            assert_eq!(
                classify_push(&push(4, title)),
                Some(PushCount {
                    commits: 0,
                    merge: true
                }),
                "{title}"
            );
        }
    }

    #[test]
    fn bulk_push_is_a_sync_not_work() {
        assert_eq!(
            classify_push(&push(BULK_PUSH + 1, "chore: sync")),
            Some(PushCount {
                commits: 0,
                merge: true
            })
        );
    }

    #[test]
    fn non_push_events_are_ignored() {
        let mr = json!({"action_name": "opened", "target_type": "MergeRequest"});
        assert_eq!(classify_push(&mr), None);
    }

    #[test]
    fn a_title_merely_mentioning_merge_is_work() {
        assert_eq!(
            classify_push(&push(1, "fix: merge conflicts in config loader")),
            Some(PushCount {
                commits: 1,
                merge: false
            })
        );
    }
}
