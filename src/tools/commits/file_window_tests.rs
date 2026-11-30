use super::select_lines;

const SRC: &str = "one\ntwo\nthree\nfour\nfive";

#[test]
fn no_window_returns_everything_with_true_numbering() {
    let (lines, total) = select_lines(SRC, None, None).unwrap();
    assert_eq!(total, 5);
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[0], (1, "one"), "numbering is 1-indexed");
    assert_eq!(lines[4], (5, "five"));
}

#[test]
fn a_window_keeps_original_line_numbers_and_reports_the_true_total() {
    // The numbers must survive the slice, otherwise a windowed read cannot be
    // quoted back without re-fetching the file.
    let (lines, total) = select_lines(SRC, Some(2), Some(4)).unwrap();
    assert_eq!(total, 5, "total is the file's, not the window's");
    assert_eq!(lines, vec![(2, "two"), (3, "three"), (4, "four")]);

    // Open-ended windows.
    let (lines, _) = select_lines(SRC, Some(4), None).unwrap();
    assert_eq!(lines, vec![(4, "four"), (5, "five")]);
    let (lines, _) = select_lines(SRC, None, Some(2)).unwrap();
    assert_eq!(lines, vec![(1, "one"), (2, "two")]);
}

#[test]
fn an_end_past_the_file_clamps_but_a_start_past_it_is_an_error() {
    // Clamping the end is helpful; silently returning nothing for a start past
    // the end would read as "these lines are empty" rather than "no such lines".
    let (lines, _) = select_lines(SRC, Some(4), Some(999)).unwrap();
    assert_eq!(lines.len(), 2);

    let err = select_lines(SRC, Some(900), None).unwrap_err();
    assert!(err.contains("900"), "{err}");
    assert!(
        err.contains("5 lines"),
        "the error must state the real size: {err}"
    );
}

#[test]
fn inverted_and_zero_windows_are_refused() {
    assert!(
        select_lines(SRC, Some(4), Some(2)).is_err(),
        "end before start"
    );
    assert!(select_lines(SRC, Some(0), None).is_err(), "0 is not a line");
}

#[test]
fn blame_windows_are_validated_and_default_to_a_hundred_lines() {
    assert_eq!(super::blame_range(None, None).unwrap(), None);
    assert_eq!(super::blame_range(Some(10), None).unwrap(), Some((10, 109)));
    assert_eq!(super::blame_range(None, Some(40)).unwrap(), Some((1, 40)));
    assert_eq!(super::blame_range(Some(5), Some(5)).unwrap(), Some((5, 5)));
    assert!(
        super::blame_range(Some(9), Some(3))
            .unwrap_err()
            .is_user_error()
    );
    assert!(
        super::blame_range(Some(0), None)
            .unwrap_err()
            .is_user_error()
    );
}

fn blame_chunk(
    sha: &str,
    author: &str,
    date: &str,
    msg: &str,
    lines: &[&str],
) -> serde_json::Value {
    serde_json::json!({
        "commit": {"id": sha, "author_name": author, "authored_date": date, "message": msg},
        "lines": lines,
    })
}

#[test]
fn golden_blame_numbers_lines_across_chunks_and_rolls_up_authors() {
    let chunks = vec![
        blame_chunk(
            "a1b2c3d4e5f6",
            "Ada",
            "2026-01-02T10:00:00Z",
            "feat: parser\n\nlong body",
            &["fn parse() {", "    todo!()"],
        ),
        blame_chunk(
            "0011223344",
            "Lin",
            "2026-01-05T10:00:00Z",
            "fix: empty input",
            &["    if s.is_empty() { return None; }"],
        ),
        blame_chunk(
            "a1b2c3d4e5f6",
            "Ada",
            "2026-01-02T10:00:00Z",
            "feat: parser",
            &["}"],
        ),
    ];
    let out = super::render_blame("src/parser.rs", "main", 40, &chunks);
    crate::golden::assert_golden("render/blame.md", &out);
    assert!(out.contains("lines 40–43"));
    assert!(out.contains("Authors: Ada 3 (75%), Lin 1 (25%)"));
    assert!(
        out.contains("   42 │     if s.is_empty()"),
        "numbering continues across chunks"
    );
    assert!(!out.contains("long body"), "only the subject line");
}

#[test]
fn blame_output_is_capped_and_says_so() {
    let many: Vec<String> = (0..350).map(|i| format!("line {i}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let out = super::render_blame(
        "big.rs",
        "main",
        1,
        &[blame_chunk("abc", "Ada", "2026-01-01", "x", &refs)],
    );
    assert!(
        out.contains("lines 1–350"),
        "the header states the full range"
    );
    assert!(out.contains("Showing 300 of 350 lines"));
    assert!(!out.contains("line 300"), "nothing past the cap is printed");
    assert!(super::render_blame("x", "main", 1, &[]).starts_with("No blame"));
}

#[test]
fn merge_base_names_every_ref_and_the_commit() {
    let refs = vec!["main".to_string(), "feature/x".to_string()];
    let out = super::render_merge_base(
        &refs,
        &serde_json::json!({
            "id": "a1b2c3d4e5f6", "committed_date": "2026-01-03T09:00:00Z", "author_name": "Ada", "title": "chore: bump"
        }),
    );
    assert!(
        out.starts_with(
            "**Merge base of `main`, `feature/x`:** `a1b2c3d4` (2026-01-03) by Ada — chore: bump"
        ),
        "{out}"
    );
}
