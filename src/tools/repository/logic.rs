//! repository: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// The repo window a group sweep actually covered, and how to reach the rest.
///
/// A sweep that silently covers part of a group is the worst shape this server can
/// take: "no matches" over an unstated subset reads as proof of absence, which is the
/// exact claim such a sweep is run to establish. So the window is always stated, and
/// when repos remain the response spells out the literal next call rather than
/// leaving the caller to work out that one exists.
pub(super) fn sweep_note(
    offset: usize,
    scanned: usize,
    total: usize,
    full_sweep: bool,
) -> Option<String> {
    let covered = offset + scanned;
    if covered >= total {
        return None;
    }
    let remaining = total - covered;
    Some(format!(
        "> ⚠️ **Partial sweep — {remaining} of {total} repos not searched.** Covered repos {}–{} by last activity. \
This is NOT evidence of absence for the rest. Continue with `offset={covered}`, or pass `full_sweep=true` to cover all {total} in one call{}.\n",
        offset + 1,
        covered,
        if full_sweep {
            " (already raised; ceiling reached)"
        } else {
            ""
        }
    ))
}

/// Query for `GET /projects/:id/search`. A non-empty `ref_name` must reach GitLab as
/// `ref`: dropping it would search the default branch and return a plausible, wrong
/// answer for an audit against a deployed branch.
pub(crate) fn blob_search_params(
    query: &str,
    ref_name: &str,
    per_page: u32,
) -> Vec<(&'static str, String)> {
    let mut params = vec![
        ("scope", "blobs".to_string()),
        ("search", query.to_string()),
        ("per_page", per_page.to_string()),
    ];
    if !ref_name.is_empty() {
        params.push(("ref", ref_name.to_string()));
    }
    params
}

/// True when a query looks like it was written expecting regex alternation.
///
/// GitLab's search is term/substring matching — `foo|bar` is matched **literally**
/// and finds nothing. That fails in the worst possible direction: an empty result
/// reads as "this string appears nowhere in the group", which is the exact claim such
/// a sweep is run to establish.
pub(super) fn looks_like_alternation(query: &str) -> bool {
    query.contains('|') && query.split('|').filter(|t| !t.trim().is_empty()).count() >= 2
}

pub(super) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Binary by extension, or by content GitLab returned as text anyway: control bytes or
/// replacement characters make up more than a tenth of the snippet.
pub(crate) fn is_binary_hit(path: &str, data: &str) -> bool {
    let ext = file_name(path)
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase());
    if ext.is_some_and(|e| BINARY_EXTENSIONS.contains(&e.as_str())) {
        return true;
    }
    let total = data.chars().count();
    let junk = data
        .chars()
        .filter(|c| *c == '\u{FFFD}' || (c.is_control() && !matches!(c, '\n' | '\r' | '\t')))
        .count();
    total > 0 && junk * 10 > total
}

pub(crate) fn is_lockfile(path: &str) -> bool {
    LOCKFILES.contains(&file_name(path))
}

/// Split a git-style commit message into an MR title and description.
///
/// Git convention is subject, blank line, body. GitLab caps MR titles at 255
/// characters and rejects the *whole* request with 400 when that is exceeded —
/// so passing the full commit message as the title means a properly written
/// commit body silently costs you the merge request. The body belongs in the
/// description anyway.
///
/// Truncation counts characters, not bytes: commit messages here are routinely
/// Cyrillic, and slicing a UTF-8 string at byte 255 would panic.
pub(super) fn split_commit_message(msg: &str) -> (String, Option<String>) {
    const MAX_TITLE: usize = 255;

    let mut parts = msg.splitn(2, '\n');
    let subject = parts.next().unwrap_or("").trim();
    let body = parts.next().unwrap_or("").trim();

    let title = if subject.chars().count() > MAX_TITLE {
        let mut t: String = subject.chars().take(MAX_TITLE - 1).collect();
        t.push('…');
        t
    } else {
        subject.to_string()
    };

    let description = (!body.is_empty()).then(|| body.to_string());
    (title, description)
}
