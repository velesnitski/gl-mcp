use super::*;

// ─── Golden master: pins the analysis output byte-for-byte across refactors ───

/// Synthetic sources in every language the analyzer distinguishes, built to
/// cross the thresholds: long functions, deep nesting, comments, imports, and
/// lines that trip rules. Regenerate with `UPDATE_GOLDEN=1 cargo test golden`.
fn golden_inputs() -> Vec<(&'static str, String)> {
    let deep = |d: usize| format!("{}x = 1;", "    ".repeat(d));
    let long_body = |n: usize| {
        (0..n)
            .map(|i| format!("    let v{i} = {i};"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    vec![
        ("src/lib.rs", format!("use std::io;\nuse std::fmt;\n// helper\nfn a() {{\n{}\n}}\nfn b() {{\n{}\n{}\n}}\n// TODO fix this\nlet port = 8080;", long_body(55), deep(5), deep(7))),
        ("app/Ctrl.php", "<?php\nuse App\\Models\\User;\nfunction handle() {\n    $x = $request->input('email');\n    // TODO clean up\n    return 4096;\n}\n".to_string()),
        ("App/View.swift", "import UIKit\nfunc load() {\n    print(\"user \\(name)\")\n}\ninit(frame: CGRect) {}\n".to_string()),
        ("cmd/main.go", "package main\nimport \"fmt\"\nfunc main() {\n\tif true {\n\t\tif true {\n\t\t\tif true {\n\t\t\t\tfmt.Println(1)\n\t\t\t}\n\t\t}\n\t}\n}\n".to_string()),
        ("src/Main.kt", "import a.b\nfun main() {\n    val x = 1\n}\nfun other() {}\n".to_string()),
        ("web/app.ts", "import x from 'y';\nfunction f() {}\nconst g = async (a) => a;\nlet h = b => b;\n".to_string()),
        ("tools/run.py", "import os\n# comment\ndef main():\n    pass\n".to_string()),
        ("deploy/site.yml", format!("- hosts: all\n  vars:\n    password: {}\n", ["sample", "value", "42"].concat())),
        ("notes.unknownext", "just some text\nfn looks_like(x)\n".to_string()),
    ]
}

fn golden_render(path: &str, content: &str) -> String {
    let lang = crate::tools::commits::detect_language(path);
    let m = compute_file_metrics(path, content, lang);
    format!(
        "{}\n---\ntotal={} functions={} max_nesting={} violations={} score={} grade={} details={:?}\n",
        analyze_content(path, "main", content),
        m.total_lines,
        m.functions,
        m.max_nesting,
        m.violations,
        m.score,
        m.grade,
        m.violation_details
    )
}

#[test]
fn golden_analysis_output_is_unchanged() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/lint");
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let mut drift = Vec::new();
    for (path, content) in golden_inputs() {
        let file = dir.join(format!("{}.txt", path.replace('/', "__")));
        let got = golden_render(path, &content);
        if update {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&file, &got).unwrap();
            continue;
        }
        let want = std::fs::read_to_string(&file)
            .unwrap_or_else(|_| panic!("missing golden {}", file.display()));
        if got != want {
            drift.push(format!("{path}\n--- want\n{want}\n--- got\n{got}"));
        }
    }
    assert!(
        drift.is_empty(),
        "analysis output changed:\n{}",
        drift.join("\n\n")
    );
}

#[test]
fn function_patterns_all_compile() {
    // Forces the LazyLock: a bad constant pattern fails here, not in production.
    assert_eq!(FUNCTION_RES.len(), FUNCTION_PATTERNS.len());
    assert!(FALLBACK_FUNCTION_RE.is_match("def x"));
}

#[test]
fn each_language_detects_its_own_declarations_only() {
    let cases: &[(&str, &str, &str)] = &[
        ("Swift", "func load()", "def load():"),
        ("Swift", "init(frame: x)", "fn load()"),
        ("Swift", "convenience init?(x: Int)", "let initial = 1"),
        ("PHP", "function handle()", "function ()"),
        ("Go", "func main()", "def main():"),
        ("Kotlin", "fun main()", "func main()"),
        ("Java", "fun main()", "def main()"),
        ("TypeScript", "const f = async (a) => a;", "const f = 1;"),
        ("JavaScript", "let h = b => b;", "def h():"),
        ("Rust", "fn main()", "def main():"),
        ("Python", "def main():", "fn main()"),
    ];
    for &(lang, yes, no) in cases {
        assert!(
            function_regex(lang).is_match(yes),
            "{lang} should detect {yes:?}"
        );
        assert!(
            !function_regex(lang).is_match(no),
            "{lang} should not detect {no:?}"
        );
    }
    assert!(function_regex("Unknown").is_match("fn x()"));
    assert!(function_regex("Unknown").is_match("function x()"));
}

#[test]
fn import_prefix_per_language() {
    assert_eq!(import_prefix("PHP"), "use ");
    assert_eq!(import_prefix("Rust"), "use ");
    assert_eq!(import_prefix("Go"), "import");
    assert_eq!(import_prefix("Swift"), "import ");
    assert_eq!(import_prefix("Unknown"), "import ");
}

#[test]
fn nesting_counts_a_tab_as_one_level() {
    assert_eq!(nesting_level("x"), 0);
    assert_eq!(nesting_level("   x"), 0, "three spaces is not a level");
    assert_eq!(nesting_level("    x"), 1);
    assert_eq!(nesting_level("\t\tx"), 2);
    assert_eq!(nesting_level("\t    x"), 2, "mixed tab and spaces");
}

#[test]
fn ticket_reference_needs_two_to_ten_capitals() {
    assert!(has_ticket_ref("fix: PROJ-12 thing"));
    assert!(has_ticket_ref("AB-1"));
    assert!(!has_ticket_ref("A-1"), "single letter is not a project key");
    assert!(!has_ticket_ref("utf-8 handling"));
    assert!(!has_ticket_ref("no ticket"));
}

#[test]
fn file_facts_boundaries() {
    let body = |n: usize| (0..n).map(|_| "  x").collect::<Vec<_>>().join("\n");
    // A function of exactly 50 lines is not long; 51 is.
    let fifty = format!("fn a() {{\n{}", body(49));
    let fifty_one = format!("fn a() {{\n{}", body(50));
    assert!(file_facts("a.rs", &fifty, "Rust").long_functions.is_empty());
    assert_eq!(
        file_facts("a.rs", &fifty_one, "Rust").long_functions.len(),
        1
    );
    let f = file_facts("a.rs", "use a;\n\n// c\n                x", "Rust");
    assert_eq!(
        (f.total_lines, f.blank_lines, f.comment_lines, f.code_lines),
        (4, 1, 1, 2)
    );
    assert_eq!(
        (f.imports, f.max_nesting, f.max_nesting_line, f.deep_lines),
        (1, 4, 4, 1)
    );
    let empty = file_facts("a.rs", "", "Rust");
    assert_eq!(empty.score(), (100, Grade::A));
}

// ─── Rule files: the gate that makes a broken rule loud ───

/// Every embedded rule source, as the binary sees it.
const RULE_SOURCES: &[(&str, &str)] = &[
    ("global.toml", include_str!("../../../rules/global.toml")),
    ("php.toml", include_str!("../../../rules/php.toml")),
    ("kotlin.toml", include_str!("../../../rules/kotlin.toml")),
    ("swift.toml", include_str!("../../../rules/swift.toml")),
    ("go.toml", include_str!("../../../rules/go.toml")),
    (
        "typescript.toml",
        include_str!("../../../rules/typescript.toml"),
    ),
    ("ansible.toml", include_str!("../../../rules/ansible.toml")),
];

#[test]
fn every_rule_file_parses_and_every_pattern_compiles() {
    // At runtime both failures are silent by design (a bad rule must not take the
    // server down): a TOML error empties a whole language, and a pattern the
    // linear-time engine rejects — lookaround, an unescaped `{` — disables the
    // rule, or, for a negative_pattern, removes its exclusion so it fires on
    // lines it was meant to skip. Rules are embedded at compile time, so this is
    // where they have to fail instead.
    let mut problems = Vec::new();
    for (file, src) in RULE_SOURCES {
        let parsed: RuleFile = match toml::from_str(src) {
            Ok(p) => p,
            Err(e) => {
                problems.push(format!("{file}: TOML does not parse: {e}"));
                continue;
            }
        };
        if parsed.rule.is_empty() {
            problems.push(format!("{file}: parses to zero rules"));
        }
        for r in &parsed.rule {
            for (field, pat) in [
                ("pattern", &r.pattern),
                ("negative_pattern", &r.negative_pattern),
                ("negative_file_pattern", &r.negative_file_pattern),
            ] {
                if !pat.is_empty()
                    && let Err(e) = regex::Regex::new(pat)
                {
                    let why = e.to_string().lines().last().unwrap_or("").to_string();
                    problems.push(format!("{file} {} {field}: {why}", r.id));
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "broken rules:\n  {}",
        problems.join("\n  ")
    );
}

#[test]
fn rule_ids_are_unique_across_all_files() {
    let mut seen = std::collections::HashMap::new();
    for (file, src) in RULE_SOURCES {
        let parsed: RuleFile = toml::from_str(src).expect("parses");
        for r in parsed.rule {
            if let Some(prev) = seen.insert(r.id.clone(), *file) {
                panic!("rule id {} defined in both {prev} and {file}", r.id);
            }
        }
    }
}

#[test]
fn language_sets_include_the_global_rules_and_aliases_resolve() {
    let global = get_compiled_rules("global").len();
    assert!(global > 0);
    for lang in ["PHP", "Kotlin", "Swift", "Go", "TypeScript", "YAML/Ansible"] {
        assert!(
            get_compiled_rules(lang).len() > global,
            "{lang} must add to the global set"
        );
    }
    assert_eq!(
        get_compiled_rules("Java").len(),
        get_compiled_rules("Kotlin").len()
    );
    assert_eq!(
        get_compiled_rules("Vue").len(),
        get_compiled_rules("TypeScript").len()
    );
    // An unknown language falls back to the global set rather than to nothing.
    assert_eq!(get_compiled_rules("Cobol").len(), global);
}

fn fires(id: &str, lang: &str, line: &str, path: &str) -> bool {
    get_compiled_rules(lang)
        .iter()
        .filter(|cr| cr.rule.id == id)
        .any(|cr| matches_compiled_rule(cr, line, path))
}

#[test]
fn rewritten_rules_fire_where_they_should_and_not_where_they_should_not() {
    // G003 / PHP014 — these never fired before (lookahead).
    assert!(fires("G003", "global", "// TODO: handle retries", "a.rs"));
    assert!(!fires(
        "G003",
        "global",
        "// TODO PROJ-12 handle retries",
        "a.rs"
    ));
    assert!(fires("PHP014", "PHP", "// TODO clean this up", "a.php"));
    assert!(!fires(
        "PHP014",
        "PHP",
        "// TODO APP-7 clean this up",
        "a.php"
    ));
    // PHP009 — raw request input, unless validated on the same line.
    assert!(fires(
        "PHP009",
        "PHP",
        "$x = $request->input('email');",
        "a.php"
    ));
    assert!(!fires(
        "PHP009",
        "PHP",
        "$x = $request->input('email')->validate();",
        "a.php"
    ));
    // ANS001 — its exclusion was dead, so it fired on vaulted values too.
    let line = format!("password: {}", ["sample", "value", "42"].concat());
    assert!(fires("ANS001", "YAML/Ansible", &line, "x.yml"));
    assert!(!fires(
        "ANS001",
        "YAML/Ansible",
        "password: \"{{ vault_db_password }}\"",
        "x.yml"
    ));
    // SW017 — interpolation in a log call; never fired before (unclosed group).
    assert!(fires(
        "SW017",
        "Swift",
        r#"print("user \(name) logged in")"#,
        "a.swift"
    ));
    assert!(!fires(
        "SW017",
        "Swift",
        r#"print("static message")"#,
        "a.swift"
    ));
    // Magic numbers: a bare literal fires, an arithmetic expression does not.
    assert!(fires("G007", "global", "if retries > 4096 {", "a.rs"));
    assert!(!fires("G007", "global", "let buf = 1024 * 1024;", "a.rs"));
    assert!(!fires("G007", "global", "let pi = 3.14159;", "a.rs"));
}

#[test]
fn a_rule_without_a_pattern_never_matches_and_negatives_exclude() {
    let rule = |pattern: &str, neg: &str, neg_file: &str| {
        CompiledRule::compile(Rule {
            id: "T1".into(),
            severity: RuleSeverity::Warning,
            name: "t".into(),
            pattern: pattern.into(),
            negative_pattern: neg.into(),
            negative_file_pattern: neg_file.into(),
            applies_to: String::new(),
            max_additions: 0,
            message: "m".into(),
        })
    };
    assert!(!matches_compiled_rule(
        &rule("", "", ""),
        "anything",
        "a.rs"
    ));
    assert!(matches_compiled_rule(
        &rule("foo", "", ""),
        "a foo b",
        "a.rs"
    ));
    assert!(!matches_compiled_rule(
        &rule("foo", "", ""),
        "a bar b",
        "a.rs"
    ));
    assert!(!matches_compiled_rule(
        &rule("foo", "ok", ""),
        "foo ok",
        "a.rs"
    ));
    assert!(!matches_compiled_rule(
        &rule("foo", "", r"_test\.rs$"),
        "foo",
        "x_test.rs"
    ));
    assert!(matches_compiled_rule(
        &rule("foo", "", r"_test\.rs$"),
        "foo",
        "x.rs"
    ));
}

// ─── Scoring: one decision, pinned at every boundary ───

fn inputs() -> ScoreInputs {
    ScoreInputs {
        total_lines: 100,
        func_count: 5,
        max_nesting: 1,
        imports: 3,
        comment_lines: 10,
        code_lines: 80,
        long_funcs: 0,
        violations: 0,
    }
}

#[test]
fn a_clean_file_scores_a_hundred() {
    assert_eq!(quality_score(&inputs()), (100, Grade::A));
}

#[test]
fn length_penalty_is_tiered_not_cumulative() {
    // The drift bug: one copy charged a >500-line file both tiers (-30).
    let at = |n| {
        quality_score(&ScoreInputs {
            total_lines: n,
            ..inputs()
        })
        .0
    };
    assert_eq!(at(300), 100);
    assert_eq!(at(301), 90);
    assert_eq!(at(500), 90);
    assert_eq!(at(501), 80, "very long is -20, not -20 and -10");
}

#[test]
fn every_other_threshold_sits_exactly_where_documented() {
    let s = |m: ScoreInputs| quality_score(&m).0;
    assert_eq!(
        s(ScoreInputs {
            func_count: 20,
            ..inputs()
        }),
        100
    );
    assert_eq!(
        s(ScoreInputs {
            func_count: 21,
            ..inputs()
        }),
        85
    );
    assert_eq!(
        s(ScoreInputs {
            max_nesting: 3,
            ..inputs()
        }),
        100
    );
    assert_eq!(
        s(ScoreInputs {
            max_nesting: 4,
            ..inputs()
        }),
        90
    );
    assert_eq!(
        s(ScoreInputs {
            max_nesting: 5,
            ..inputs()
        }),
        90
    );
    assert_eq!(
        s(ScoreInputs {
            max_nesting: 6,
            ..inputs()
        }),
        80,
        "tiered, not -30"
    );
    assert_eq!(
        s(ScoreInputs {
            imports: 15,
            ..inputs()
        }),
        100
    );
    assert_eq!(
        s(ScoreInputs {
            imports: 16,
            ..inputs()
        }),
        90
    );
    // Uncommented code is only penalised past 50 lines of it.
    assert_eq!(
        s(ScoreInputs {
            comment_lines: 0,
            code_lines: 50,
            ..inputs()
        }),
        100
    );
    assert_eq!(
        s(ScoreInputs {
            comment_lines: 0,
            code_lines: 51,
            ..inputs()
        }),
        95
    );
    assert_eq!(
        s(ScoreInputs {
            comment_lines: 1,
            code_lines: 51,
            ..inputs()
        }),
        100
    );
    assert_eq!(
        s(ScoreInputs {
            long_funcs: 3,
            ..inputs()
        }),
        85
    );
    // Violations cost one point each, capped at twenty.
    assert_eq!(
        s(ScoreInputs {
            violations: 7,
            ..inputs()
        }),
        93
    );
    assert_eq!(
        s(ScoreInputs {
            violations: 20,
            ..inputs()
        }),
        80
    );
    assert_eq!(
        s(ScoreInputs {
            violations: 500,
            ..inputs()
        }),
        80
    );
}

#[test]
fn the_score_floors_at_zero_and_grades_break_where_stated() {
    let worst = ScoreInputs {
        total_lines: 9000,
        func_count: 99,
        max_nesting: 9,
        imports: 99,
        comment_lines: 0,
        code_lines: 9000,
        long_funcs: 40,
        violations: 99,
    };
    assert_eq!(quality_score(&worst), (0, Grade::F));
    let grade = |v: usize| {
        quality_score(&ScoreInputs {
            violations: v,
            ..inputs()
        })
        .1
    };
    assert_eq!(grade(10), Grade::A); // 90
    assert_eq!(grade(11), Grade::B); // 89
    // Grades below B need more than violations alone can remove (capped at 20).
    let g = |long| {
        quality_score(&ScoreInputs {
            long_funcs: long,
            ..inputs()
        })
    };
    assert_eq!(g(5), (75, Grade::B));
    assert_eq!(g(6), (70, Grade::C));
    assert_eq!(g(8), (60, Grade::C));
    assert_eq!(g(9), (55, Grade::D));
    assert_eq!(g(12), (40, Grade::D));
    assert_eq!(g(13), (35, Grade::F));
}

#[test]
fn function_lengths_run_to_the_next_start_and_the_last_to_eof() {
    assert_eq!(function_lengths(&[], 10), Vec::<usize>::new());
    assert_eq!(function_lengths(&[0], 10), vec![10]);
    assert_eq!(function_lengths(&[0, 4, 9], 12), vec![4, 5, 3]);
}

// ─── The two analyses must agree ───

fn score_in_report(report: &str) -> i32 {
    let tail = report
        .split("Quality Score: ")
        .nth(1)
        .expect("report has a score");
    tail.split('/')
        .next()
        .unwrap()
        .trim()
        .parse()
        .expect("numeric score")
}

#[test]
fn analyze_file_and_analyze_project_score_the_same_file_identically() {
    // Regression for the drift: the same file used to score differently depending
    // on which tool was asked. Exercise the paths where the copies disagreed —
    // a very long file, and a long function sitting at the end of the file.
    let body = |n: usize| {
        (0..n)
            .map(|i| format!("    let v{i} = {i};"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let cases = [
        ("short.rs", format!("fn a() {{\n{}\n}}", body(10))),
        ("long.rs", format!("fn a() {{\n{}\n}}", body(600))),
        (
            "tail.rs",
            format!("fn a() {{}}\nfn b() {{\n{}\n}}", body(49)),
        ),
        (
            "mid.rs",
            format!("fn a() {{\n{}\n}}\nfn b() {{}}", body(320)),
        ),
    ];
    for (path, content) in &cases {
        let lang = crate::tools::commits::detect_language(path);
        let project = compute_file_metrics(path, content, lang).score;
        let file = score_in_report(&analyze_content(path, "main", content));
        assert_eq!(
            file, project,
            "{path}: analyze_file={file} analyze_project={project}"
        );
    }
}

#[test]
fn analyze_content_reports_metrics_violations_and_the_empty_case() {
    assert_eq!(analyze_content("e.rs", "main", ""), "**e.rs** — empty file");
    let src = "use std::io;\n// helper\nfn main() {\n    let token = \"abcdefghijklmnop\";\n}\n";
    let out = analyze_content("src/main.rs", "dev", src);
    assert!(out.contains("## src/main.rs"));
    assert!(out.contains("**Branch:** dev"));
    assert!(out.contains("| Total lines | 5 | OK |"));
    assert!(out.contains("| Functions | 1 | OK |"));
    assert!(out.contains("| Imports | 1 | OK |"));
    assert!(out.contains("Quality Score:"));
    let deep = format!("fn f() {{\n{}x\n}}", " ".repeat(24));
    assert!(
        analyze_content("d.rs", "m", &deep).contains("Consider flattening")
            || analyze_content("d.rs", "m", &deep).contains("Deeply nested")
    );
}

#[test]
fn list_rules_groups_by_severity_and_dedups_across_languages() {
    let all = list_rules("");
    assert!(all.starts_with("**Rules: "));
    assert!(all.contains("CRITICAL"));
    let ids: Vec<&str> = all
        .lines()
        .filter_map(|l| l.split("**[").nth(1))
        .map(|t| t.split(']').next().unwrap())
        .collect();
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(ids.len(), unique.len(), "a rule listed twice");
    assert!(list_rules("PHP").contains("PHP009"));
    assert!(!list_rules("Go").contains("PHP009"));
}

#[test]
fn commit_message_conventions() {
    let ok = validate_commit_message("feat(api): add retries PROJ-12");
    assert!(ok.has_conventional_prefix && ok.has_ticket_ref && !ok.is_too_long);
    assert!(ok.failures.is_empty());

    let bad = validate_commit_message("updated stuff");
    assert!(!bad.has_conventional_prefix && !bad.has_ticket_ref);
    assert_eq!(
        bad.failures,
        vec!["no conventional prefix", "no ticket reference"]
    );

    // The limit is 72: 72 passes, 73 fails.
    let at = |n: usize| validate_commit_message(&format!("fix: {} PROJ-1", "x".repeat(n - 12)));
    assert_eq!(at(72).subject_length, 72);
    assert!(!at(72).is_too_long);
    assert!(at(73).is_too_long);
    assert!(at(73).failures.contains(&"subject >72 chars".to_string()));
    // Prefix match is case-insensitive; only the first line is the subject.
    assert!(validate_commit_message("FIX: thing ABC-1").has_conventional_prefix);
    assert_eq!(
        validate_commit_message("fix: a\n\nbody ABC-9").subject_length,
        6
    );
    assert!(
        validate_commit_message("fix: a\n\nrefs ABC-9").has_ticket_ref,
        "ticket may live in the body"
    );
}

#[test]
fn test_should_skip_lint_file() {
    assert!(should_skip_lint_file("package-lock.json"));
    assert!(should_skip_lint_file("vendor/something.php"));
    assert!(should_skip_lint_file("image.png"));
    assert!(should_skip_lint_file("styles.min.css"));
    assert!(!should_skip_lint_file("src/main.rs"));
    assert!(!should_skip_lint_file("app/Controller.php"));
}
