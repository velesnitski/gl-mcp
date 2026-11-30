//! lint: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

pub(crate) fn should_skip_lint_file(path: &str) -> bool {
    SKIP_FILE_EXTENSIONS.iter().any(|ext| path.ends_with(ext))
        || SKIP_FILE_PATTERNS.iter().any(|pat| path.contains(pat))
}

/// `None` for an empty pattern. An invalid one disables only that rule — and says so:
/// seven rules once shipped with lookarounds the `regex` crate rejects, and were
/// silently dead until `every_rule_file_parses_and_every_pattern_compiles` caught them.
pub(super) fn compile_rule_regex(
    rule_id: &str,
    field: &str,
    pattern: &str,
) -> Option<regex::Regex> {
    if pattern.is_empty() {
        return None;
    }
    regex::Regex::new(pattern)
        .inspect_err(|e| {
            tracing::error!("lint rule {rule_id}: invalid {field}, rule disabled: {e}")
        })
        .ok()
}

pub(super) fn parse_embedded_rules(content: &str) -> Vec<Rule> {
    toml::from_str::<RuleFile>(content)
        .map(|rf| rf.rule)
        .inspect_err(|e| {
            tracing::error!("embedded lint rule file does not parse, its rules are disabled: {e}")
        })
        .unwrap_or_default()
}

pub(super) fn get_compiled_rules(lang: &str) -> &'static [CompiledRule] {
    COMPILED_RULES
        .get(lang)
        .map(|v| v.as_slice())
        .unwrap_or_else(|| {
            COMPILED_RULES
                .get("global")
                .map(|v| v.as_slice())
                .unwrap_or(&[])
        })
}

/// Load raw rules for display purposes (list_rules).
pub(super) fn load_rules_for_language(lang: &str) -> Vec<Rule> {
    get_compiled_rules(lang)
        .iter()
        .map(|cr| cr.rule.clone())
        .collect()
}

pub(super) fn matches_compiled_rule(cr: &CompiledRule, line: &str, file_path: &str) -> bool {
    // Must have a pattern
    let pattern_re = match &cr.pattern_re {
        Some(re) => re,
        None => return false,
    };

    // Skip if file matches negative_file_pattern
    if let Some(ref re) = cr.neg_file_re
        && re.is_match(file_path)
    {
        return false;
    }

    // Check main pattern
    if !pattern_re.is_match(line) {
        return false;
    }

    // Check negative pattern (should NOT match)
    if let Some(ref re) = cr.neg_pattern_re
        && re.is_match(line)
    {
        return false;
    }

    true
}

/// List all available rules, optionally filtered by language.
pub fn list_rules(language: &str) -> String {
    let rules = if language.is_empty() {
        // All rules
        let mut all = Vec::new();
        for lang in &[
            "global",
            "PHP",
            "Kotlin",
            "Swift",
            "Go",
            "TypeScript",
            "YAML/Ansible",
            "Ansible/Inventory",
        ] {
            all.extend(load_rules_for_language(lang));
        }
        // Dedup by ID
        let mut seen = std::collections::HashSet::new();
        all.retain(|r| seen.insert(r.id.clone()));
        all
    } else {
        load_rules_for_language(language)
    };

    if rules.is_empty() {
        return format!("No rules found for '{language}'.");
    }

    let mut lines = vec![format!("**Rules: {}**\n", rules.len())];

    let mut by_severity: BTreeMap<RuleSeverity, Vec<&Rule>> = BTreeMap::new();
    for r in &rules {
        by_severity.entry(r.severity).or_default().push(r);
    }

    for (sev, sevs) in &by_severity {
        {
            lines.push(format!(
                "### {} {} ({})",
                sev.icon(),
                sev.heading(),
                sevs.len()
            ));
            for r in sevs {
                lines.push(format!("- **[{}]** {} — {}", r.id, r.name, r.message));
            }
            lines.push(String::new());
        }
    }

    lines.join("\n")
}

/// Score and grade for a file — the **only** place this is decided.
///
/// This existed twice, in `analyze_file` and in `compute_file_metrics` (which backs
/// `analyze_project`), and the copies had drifted: one lost an `else` and charged a
/// file over 500 lines both the >500 and the >300 penalty, so the same file scored
/// 10 points lower — sometimes a full grade lower — depending on which tool was asked.
/// The tiers are exclusive: a file is either long or very long, never both.
pub(crate) fn quality_score(m: &ScoreInputs) -> (i32, Grade) {
    let mut score = 100i32;
    if m.total_lines > 500 {
        score -= 20;
    } else if m.total_lines > 300 {
        score -= 10;
    }
    if m.func_count > 20 {
        score -= 15;
    }
    if m.max_nesting >= 6 {
        score -= 20;
    } else if m.max_nesting >= 4 {
        score -= 10;
    }
    if m.imports > 15 {
        score -= 10;
    }
    if m.comment_lines == 0 && m.code_lines > 50 {
        score -= 5;
    }
    score -= (m.long_funcs as i32) * 5;
    score -= (m.violations as i32).min(20);
    let score = score.max(0);
    (score, Grade::from_score(score))
}

/// Length in lines of each function, given 0-based start lines in file order.
///
/// A function runs from its start to the next function's start, and the last one to
/// the end of the file. Shared by both analyses: they previously disagreed by one on
/// the last function (one counted from a 1-based start), so a 51-line function at the
/// end of a file was "long" in one tool and not the other.
pub(crate) fn function_lengths(starts: &[usize], total_lines: usize) -> Vec<usize> {
    starts
        .iter()
        .enumerate()
        .map(|(i, &s)| starts.get(i + 1).copied().unwrap_or(total_lines) - s)
        .collect()
}

pub(super) fn function_regex(lang: &str) -> &'static regex::Regex {
    FUNCTION_RES
        .iter()
        .find(|(langs, _)| langs.contains(&lang))
        .map(|(_, re)| re)
        .unwrap_or(&FALLBACK_FUNCTION_RE)
}

/// Line prefix that marks an import in `lang`.
pub(super) fn import_prefix(lang: &str) -> &'static str {
    match lang {
        "PHP" | "Rust" => "use ",
        "Go" => "import",
        _ => "import ",
    }
}

pub(crate) fn has_ticket_ref(text: &str) -> bool {
    TICKET_RE.is_match(text)
}

pub(super) fn is_comment(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("//") || t.starts_with('#') || t.starts_with("/*") || t.starts_with('*')
}

pub(super) fn nesting_level(line: &str) -> usize {
    let width: usize = line
        .chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { INDENT_WIDTH } else { 1 })
        .sum();
    width / INDENT_WIDTH
}

pub(crate) fn file_facts(file_path: &str, content: &str, lang: &str) -> FileFacts {
    let lines: Vec<&str> = content.lines().collect();
    let total_lines = lines.len();
    let blank_lines = lines.iter().filter(|l| l.trim().is_empty()).count();
    let comment_lines = lines.iter().filter(|l| is_comment(l)).count();

    let func_re = function_regex(lang);
    let functions: Vec<(usize, String)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| func_re.is_match(l))
        .map(|(i, l)| (i + 1, l.trim().chars().take(80).collect()))
        .collect();

    let (mut max_nesting, mut max_nesting_line, mut deep_lines) = (0, 0, 0);
    for (i, line) in lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let nesting = nesting_level(line);
        if nesting >= 4 {
            deep_lines += 1;
        }
        if nesting > max_nesting {
            max_nesting = nesting;
            max_nesting_line = i + 1;
        }
    }

    let starts: Vec<usize> = functions.iter().map(|(line, _)| line - 1).collect();
    let long_functions = function_lengths(&starts, total_lines)
        .into_iter()
        .zip(&functions)
        .filter(|(len, _)| *len > 50)
        .map(|(len, (_, name))| (name.clone(), len))
        .collect();

    let prefix = import_prefix(lang);
    let imports = lines
        .iter()
        .filter(|l| l.trim().starts_with(prefix))
        .count();

    let rules = get_compiled_rules(lang);
    let violations = lines
        .iter()
        .flat_map(|line| {
            rules
                .iter()
                .filter(move |cr| {
                    (cr.rule.applies_to.is_empty() || cr.rule.applies_to == "line")
                        && matches_compiled_rule(cr, line, file_path)
                })
                .map(|cr| LineViolation {
                    rule_id: cr.rule.id.clone(),
                    name: cr.rule.name.clone(),
                })
        })
        .collect();

    FileFacts {
        total_lines,
        blank_lines,
        comment_lines,
        code_lines: total_lines - blank_lines - comment_lines,
        functions,
        max_nesting,
        max_nesting_line,
        deep_lines,
        long_functions,
        imports,
        violations,
    }
}

/// Quality metrics and lint findings for one file's contents.
///
/// Pure: text in, report out. Split from `analyze_file` so every threshold, the
/// score and the grade can be verified on plain strings rather than through a
/// network fetch the analysis has nothing to do with.
pub(crate) fn analyze_content(file_path: &str, ref_param: &str, content: &str) -> String {
    let lang = detect_language(file_path);
    if content.lines().next().is_none() {
        return format!("**{file_path}** — empty file");
    }
    let facts = file_facts(file_path, content, lang);
    let FileFacts {
        total_lines,
        blank_lines,
        comment_lines,
        code_lines,
        ref functions,
        max_nesting,
        max_nesting_line,
        deep_lines,
        ref long_functions,
        imports,
        ref violations,
    } = facts;

    // ─── Output ───
    let mut out = vec![
        format!("## {file_path}\n"),
        format!("**Language:** {} | **Branch:** {}\n", lang, ref_param),
        "### Metrics\n".to_string(),
        "| Metric | Value | Assessment |".to_string(),
        "|--------|-------|------------|".to_string(),
    ];

    // Total lines
    let lines_assessment = if total_lines > 500 {
        "Too long"
    } else if total_lines > 300 {
        "Consider splitting"
    } else {
        "OK"
    };
    out.push(format!(
        "| Total lines | {} | {} |",
        total_lines, lines_assessment
    ));
    out.push(format!("| Code lines | {} | |", code_lines));
    out.push(format!(
        "| Comments | {} ({:.0}%) | {} |",
        comment_lines,
        comment_lines as f64 / total_lines as f64 * 100.0,
        if comment_lines == 0 {
            "No comments"
        } else {
            "OK"
        }
    ));
    out.push(format!("| Blank lines | {} | |", blank_lines));

    // Functions
    let func_assessment = if functions.len() > 20 {
        "Too many — god class?"
    } else {
        "OK"
    };
    out.push(format!(
        "| Functions | {} | {} |",
        functions.len(),
        func_assessment
    ));

    // Imports
    let import_assessment = if imports > 15 {
        "Many imports — high coupling"
    } else if imports > 10 {
        "Moderate"
    } else {
        "OK"
    };
    out.push(format!("| Imports | {} | {} |", imports, import_assessment));

    // Nesting
    let nesting_assessment = if max_nesting >= 6 {
        "Deeply nested — refactor"
    } else if max_nesting >= 4 {
        "Consider flattening"
    } else {
        "OK"
    };
    out.push(format!(
        "| Max nesting depth | {} (line {}) | {} |",
        max_nesting, max_nesting_line, nesting_assessment
    ));
    if deep_lines > 0 {
        out.push(format!(
            "| Lines at 4+ depth | {} | Complexity indicator |",
            deep_lines
        ));
    }

    // Long functions
    if !long_functions.is_empty() {
        out.push(String::new());
        out.push("### Long Functions (>50 lines)\n".to_string());
        for (name, length) in long_functions {
            let short = name.chars().take(60).collect::<String>();
            out.push(format!("- `{short}` — ~{length} lines"));
        }
    }

    // Violations
    if !violations.is_empty() {
        out.push(String::new());
        let mut unique: BTreeMap<&str, (&str, usize)> = BTreeMap::new();
        for v in violations {
            unique.entry(&v.rule_id).or_insert((&v.name, 0)).1 += 1;
        }
        out.push(format!("### Lint Violations ({})\n", violations.len()));
        for (id, (name, count)) in &unique {
            out.push(format!("- **[{id}]** {name}: {count} occurrences"));
        }
    } else {
        out.push(String::new());
        out.push("### Lint: No violations".to_string());
    }

    let (score, grade) = facts.score();

    out.push(String::new());
    out.push(format!("### Quality Score: {score}/100 (Grade {grade})"));

    out.join("\n")
}

/// Validate a commit message against shared project conventions:
/// conventional-commit prefix, ticket reference, subject length <=72.
pub fn validate_commit_message(msg: &str) -> CommitMessageReport {
    let subject = msg.lines().next().unwrap_or("").trim();
    let subject_lower = subject.to_lowercase();

    let has_conventional_prefix = CONVENTIONAL_PREFIXES
        .iter()
        .any(|p| subject_lower.starts_with(&p.to_lowercase()));

    let has_ticket_ref = has_ticket_ref(msg);

    let subject_length = subject.len();
    let is_too_long = subject_length > 72;

    let mut failures: Vec<String> = Vec::new();
    if !has_conventional_prefix {
        failures.push("no conventional prefix".to_string());
    }
    if !has_ticket_ref {
        failures.push("no ticket reference".to_string());
    }
    if is_too_long {
        failures.push("subject >72 chars".to_string());
    }

    CommitMessageReport {
        has_conventional_prefix,
        has_ticket_ref,
        subject_length,
        is_too_long,
        failures,
    }
}

/// Compute quality metrics for a file given its content and detected language.
/// Reuses the same scoring logic as analyze_project.
pub fn compute_file_metrics(file_path: &str, content: &str, lang: &str) -> FileMetricsPub {
    let facts = file_facts(file_path, content, lang);
    let (score, grade) = facts.score();
    FileMetricsPub {
        path: file_path.to_string(),
        total_lines: facts.total_lines,
        functions: facts.functions.len(),
        max_nesting: facts.max_nesting,
        violations: facts.violations.len(),
        score,
        grade,
        violation_details: facts
            .violations
            .into_iter()
            .map(|v| (v.rule_id, v.name))
            .collect(),
    }
}
