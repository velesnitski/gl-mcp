//! Rule-based commit validation — zero LLM tokens.
//!
//! Loads TOML rules from rules/ directory, matches regex patterns against
//! commit diffs, returns only violations.

use crate::client::GitLabClient;
use crate::error::Result;
use crate::tools::commits::detect_language;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::LazyLock;

// ─── Rule types ───

#[derive(Debug, Deserialize, Clone)]
pub struct RuleFile {
    pub rule: Vec<Rule>,
}

/// Max violations per rule per file before collapsing.
const MAX_VIOLATIONS_PER_RULE_PER_FILE: usize = 3;

/// Files to always skip during linting (data files, generated, binary-like).
const SKIP_FILE_EXTENSIONS: &[&str] = &[
    ".list", ".csv", ".tsv", ".dat", ".log", ".lock", ".sum", ".map", ".min.js", ".min.css",
    ".png", ".jpg", ".gif", ".ico", ".svg", ".woff", ".woff2", ".ttf", ".zip", ".tar", ".gz",
];

const SKIP_FILE_PATTERNS: &[&str] = &[
    "vendor/",
    "node_modules/",
    "dist/",
    "build/",
    "__generated__",
    ".pb.go",
    "package-lock.json",
    "yarn.lock",
    "composer.lock",
    "go.sum",
    "Cargo.lock",
];

/// Rule severity. Declaration order is report order: `Ord` puts critical first.
///
/// A typo such as `severity = "warn"` in a rule file is now a parse error caught by
/// the rule-file gate test, instead of a rule whose hits never appear in any report
/// (the reports only printed the three spellings they knew).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleSeverity {
    Critical,
    Warning,
    Info,
}

impl RuleSeverity {
    fn icon(self) -> &'static str {
        match self {
            Self::Critical => "🔴",
            Self::Warning => "🟡",
            Self::Info => "🔵",
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Self::Critical => "CRITICAL",
            Self::Warning => "WARNING",
            Self::Info => "INFO",
        }
    }
}

/// Letter grade for a quality score.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Grade {
    A,
    B,
    C,
    D,
    F,
}

impl Grade {
    pub const ALL: [Grade; 5] = [Grade::A, Grade::B, Grade::C, Grade::D, Grade::F];

    /// The only place the grade bands are defined; the per-file grade and the
    /// project-average grade used to carry separate copies of this match.
    pub fn from_score(score: i32) -> Self {
        match score {
            90.. => Self::A,
            75..=89 => Self::B,
            60..=74 => Self::C,
            40..=59 => Self::D,
            _ => Self::F,
        }
    }

    /// Score range of the band, as printed in reports.
    pub fn band(self) -> &'static str {
        match self {
            Self::A => "90-100",
            Self::B => "75-89",
            Self::C => "60-74",
            Self::D => "40-59",
            Self::F => "<40",
        }
    }
}

impl std::fmt::Display for Grade {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::F => "F",
        })
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct Rule {
    pub id: String,
    pub severity: RuleSeverity,
    pub name: String,
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub negative_pattern: String,
    #[serde(default)]
    pub negative_file_pattern: String,
    #[serde(default)]
    pub applies_to: String,
    #[serde(default)]
    pub max_additions: u64,
    pub message: String,
}

#[derive(Debug)]
pub struct Violation {
    pub rule_id: String,
    pub severity: RuleSeverity,
    pub name: String,
    pub file: String,
    pub line: usize,
    pub code: String,
    pub message: String,
}

// ─── Compiled rule with pre-built regexes ───

struct CompiledRule {
    rule: Rule,
    pattern_re: Option<regex::Regex>,
    neg_pattern_re: Option<regex::Regex>,
    neg_file_re: Option<regex::Regex>,
}

impl CompiledRule {
    fn compile(rule: Rule) -> Self {
        let pattern_re = compile_rule_regex(&rule.id, "pattern", &rule.pattern);
        let neg_pattern_re =
            compile_rule_regex(&rule.id, "negative_pattern", &rule.negative_pattern);
        let neg_file_re = compile_rule_regex(
            &rule.id,
            "negative_file_pattern",
            &rule.negative_file_pattern,
        );
        Self {
            rule,
            pattern_re,
            neg_pattern_re,
            neg_file_re,
        }
    }
}

// ─── Rule loading (cached, parsed once) ───

/// Pre-compiled rules per language, parsed and compiled once at first use.
static COMPILED_RULES: LazyLock<BTreeMap<&'static str, Vec<CompiledRule>>> = LazyLock::new(|| {
    let global = parse_embedded_rules(include_str!("../../../rules/global.toml"));

    let lang_sources: &[(&str, &str)] = &[
        ("PHP", include_str!("../../../rules/php.toml")),
        ("Kotlin", include_str!("../../../rules/kotlin.toml")),
        ("Swift", include_str!("../../../rules/swift.toml")),
        ("Go", include_str!("../../../rules/go.toml")),
        ("TypeScript", include_str!("../../../rules/typescript.toml")),
        ("YAML/Ansible", include_str!("../../../rules/ansible.toml")),
    ];

    let mut map: BTreeMap<&str, Vec<CompiledRule>> = BTreeMap::new();

    // Global-only entry
    map.insert(
        "global",
        global.iter().cloned().map(CompiledRule::compile).collect(),
    );

    for &(lang, content) in lang_sources {
        let mut rules = global.clone();
        rules.extend(parse_embedded_rules(content));
        map.insert(lang, rules.into_iter().map(CompiledRule::compile).collect());
    }

    // Aliases
    let alias_map: &[(&str, &str)] = &[
        ("Java", "Kotlin"),
        ("JavaScript", "TypeScript"),
        ("Vue", "TypeScript"),
        ("Jinja2/Ansible", "YAML/Ansible"),
        ("Ansible/Inventory", "YAML/Ansible"),
        ("Shell", "YAML/Ansible"),
    ];
    for &(alias, target) in alias_map {
        if let Some(rules) = map.get(target) {
            let cloned: Vec<CompiledRule> = rules
                .iter()
                .map(|cr| CompiledRule::compile(cr.rule.clone()))
                .collect();
            map.insert(alias, cloned);
        }
    }

    map
});

// ─── Pattern matching ───

// ─── Validation tools ───

/// Analyze a file's code quality metrics: length, functions, nesting depth, complexity indicators.
/// Fetches the full file content (not diff) for structural analysis.
/// Inputs to the quality score — the aggregates both file analyses compute.
pub(crate) struct ScoreInputs {
    pub total_lines: usize,
    pub func_count: usize,
    pub max_nesting: usize,
    pub imports: usize,
    pub comment_lines: usize,
    pub code_lines: usize,
    pub long_funcs: usize,
    pub violations: usize,
}

/// Characters of leading whitespace per nesting level. A tab counts as one full level.
const INDENT_WIDTH: usize = 4;

/// Declaration patterns per language; a line matching one starts a function.
const FUNCTION_PATTERNS: &[(&[&str], &str)] = &[
    // `init(`, `init?(`, `init<T>(` — an initializer is never followed by whitespace.
    (&["Swift"], r"\bfunc\s+|\binit[?!]?\s*[(<]"),
    (&["PHP"], r"function\s+\w+"),
    (&["Go"], r"func\s+"),
    (&["Kotlin", "Java"], r"fun\s+"),
    (
        &["TypeScript", "JavaScript"],
        r"(?:function\s+|(?:const|let|var)\s+\w+\s*=\s*(?:async\s+)?(?:\([^)]*\)|[a-zA-Z_]\w*)\s*=>)",
    ),
    (&["Rust"], r"fn\s+"),
    (&["Python"], r"def\s+"),
];
const FALLBACK_FUNCTION_PATTERN: &str = r"function\s+|func\s+|fn\s+|def\s+";

/// Compiled once. The patterns are constants, so a compile failure is a programming
/// error caught by `function_patterns_all_compile`, not a runtime condition.
static FUNCTION_RES: LazyLock<Vec<(&'static [&'static str], regex::Regex)>> = LazyLock::new(|| {
    FUNCTION_PATTERNS
        .iter()
        .map(|&(langs, p)| {
            (
                langs,
                regex::Regex::new(p).expect("function pattern is a valid regex"),
            )
        })
        .collect()
});
static FALLBACK_FUNCTION_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(FALLBACK_FUNCTION_PATTERN)
        .expect("fallback function pattern is a valid regex")
});

/// Ticket reference such as `ABC-123`: 2–10 capitals, a dash, digits.
///
/// Shared by commit validation and the reports, which used to disagree — the report
/// accepted any capitals (`A-1`, `UTF-8`), so its ticket rate overstated what commit
/// validation would pass.
static TICKET_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"[A-Z]{2,10}-\d+").expect("ticket pattern is a valid regex")
});

/// A lint rule hit in the file.
pub(crate) struct LineViolation {
    pub rule_id: String,
    pub name: String,
}

/// Everything measured about one file — computed in exactly one place.
///
/// `analyze_file` and `analyze_project` each carried their own copy of this
/// computation; the copies had drifted before (see `quality_score`). Both now
/// render from this struct, so they cannot disagree about a file again.
pub(crate) struct FileFacts {
    pub total_lines: usize,
    pub blank_lines: usize,
    pub comment_lines: usize,
    pub code_lines: usize,
    /// (1-based line, declaration text truncated to 80 chars)
    pub functions: Vec<(usize, String)>,
    pub max_nesting: usize,
    /// 1-based line of the first line reaching `max_nesting`; 0 for an empty file.
    pub max_nesting_line: usize,
    /// Lines nested four or more levels deep.
    pub deep_lines: usize,
    /// (declaration, length) of functions longer than 50 lines.
    pub long_functions: Vec<(String, usize)>,
    pub imports: usize,
    pub violations: Vec<LineViolation>,
}

impl FileFacts {
    pub(crate) fn score(&self) -> (i32, Grade) {
        quality_score(&ScoreInputs {
            total_lines: self.total_lines,
            func_count: self.functions.len(),
            max_nesting: self.max_nesting,
            imports: self.imports,
            comment_lines: self.comment_lines,
            code_lines: self.code_lines,
            long_funcs: self.long_functions.len(),
            violations: self.violations.len(),
        })
    }
}

/// Result of validating a single commit message against project conventions.
pub struct CommitMessageReport {
    pub has_conventional_prefix: bool,
    pub has_ticket_ref: bool,
    pub subject_length: usize,
    pub is_too_long: bool,     // subject >72 chars
    pub failures: Vec<String>, // human-readable issues
}

/// Conventional Commit prefixes recognized by `validate_commit_message`.
const CONVENTIONAL_PREFIXES: &[&str] = &[
    "feat:",
    "fix:",
    "docs:",
    "build:",
    "chore:",
    "refactor:",
    "test:",
    "ci:",
    "perf:",
    "style:",
    "revert:",
    "feat(",
    "fix(",
    "docs(",
    "build(",
    "chore(",
    "refactor(",
    "test(",
    "ci(",
    "perf(",
    "style(",
    "revert(",
];

/// Public file metrics struct for cross-module use.
pub struct FileMetricsPub {
    pub path: String,
    pub total_lines: usize,
    pub functions: usize,
    pub max_nesting: usize,
    pub violations: usize,
    pub score: i32,
    pub grade: Grade,
    pub violation_details: Vec<(String, String)>,
}

#[cfg(test)]
mod tests;

mod fetch;
mod logic;
pub use self::fetch::*;
pub use self::logic::*;
