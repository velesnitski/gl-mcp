//! spec: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Classify a route from its documented status and whether code search found it.
pub(crate) fn classify(status: DocStatus, searchable: bool, in_code: bool) -> Verdict {
    if !searchable {
        return Verdict::NeedsReview;
    }
    match (status, in_code) {
        (DocStatus::Deprecated, true) => Verdict::CleanupDebt,
        (DocStatus::Deprecated, false) => Verdict::StaleDoc,
        (DocStatus::Active, false) => Verdict::Drift,
        (DocStatus::Active, true) => Verdict::InSync,
    }
}

/// Strip HTML tags, template tokens and interpolation from a cell, then extract
/// the first path-like token with its query string removed. Returns None when
/// the cell has no path (e.g. an absolute URL or prose).
pub(crate) fn normalize_path(cell: &str) -> Option<String> {
    // Skip absolute URLs — those live in LINKS sections, not the route surface.
    if cell.contains("://") {
        return None;
    }
    let no_html = HTML_RE.replace_all(cell, " ");
    let no_tpl = TEMPLATE_RE.replace_all(&no_html, " ");
    let no_interp = INTERP_RE.replace_all(&no_tpl, " ");
    let candidate = PATH_RE.find(&no_interp)?.as_str();
    // Drop query string and trailing punctuation/whitespace.
    let path = candidate.split('?').next().unwrap_or(candidate);
    let path = path.trim().trim_end_matches(['.', ',', '/', '\\', ')']);
    if path.is_empty() || path == "/" {
        None
    } else {
        Some(path.to_string())
    }
}

/// Build a code-search query for a normalized path, or None when it's too
/// generic to match reliably (avoids false "in sync" from common words).
/// Multi-segment paths use the last two segments — distinctive and robust to
/// prefix differences between doc and code.
pub(crate) fn route_search_query(path: &str) -> Option<String> {
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match segs.as_slice() {
        [] => None,
        [one] => {
            // A single segment is reliable only when it's clearly distinctive.
            let distinctive = one.len() >= 6
                && one
                    .chars()
                    .any(|c| c == '-' || c == '_' || c.is_ascii_digit());
            distinctive.then(|| one.to_string())
        }
        _ => {
            let n = segs.len();
            Some(format!("{}/{}", segs[n - 2], segs[n - 1]))
        }
    }
}

/// Non-empty path segments.
pub(super) fn path_segments(path: &str) -> Vec<&str> {
    path.split('/').filter(|s| !s.is_empty()).collect()
}

/// Match key for a path: its last two segments (or the single segment). Lets a
/// code path and a doc path match despite prefix differences.
pub(crate) fn path_key(path: &str) -> String {
    let s = path_segments(path);
    match s.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        _ => format!("{}/{}", s[s.len() - 2], s[s.len() - 1]),
    }
}

/// First path segment (the API "namespace", e.g. `v3`).
pub(super) fn first_segment(path: &str) -> Option<String> {
    path_segments(path).first().map(|s| s.to_string())
}

/// Normalize a path literal pulled from code: strip `\(interp)` / `{param}`
/// segments, collapse the resulting double slashes, drop the query, trim
/// trailing punctuation. Returns None if it isn't a usable path.
pub(crate) fn normalize_code_path(p: &str) -> Option<String> {
    let no_interp = INTERP_RE.replace_all(p, "");
    let no_brace = BRACE_RE.replace_all(&no_interp, "");
    let collapsed = MULTISLASH_RE.replace_all(&no_brace, "/");
    let path = collapsed.split('?').next().unwrap_or(&collapsed);
    let path = path.trim().trim_end_matches(['/', '.', ':', '\\']);
    if path.len() >= 2 && path.starts_with('/') {
        Some(path.to_string())
    } else {
        None
    }
}

/// Extract deduped (path, 1-based line) endpoints from a source file. Handles
/// both whole path literals (`"/v3/user"`) and paths split across a `+`-joined
/// run of fragments (`"/v3" + "/user"`), so fragment-assembled routes aren't
/// missed or split into bogus pieces.
pub(crate) fn harvest_path_literals(content: &str) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let emit = |norm: String,
                line: u64,
                out: &mut Vec<(String, u64)>,
                seen: &mut std::collections::HashSet<String>| {
        if seen.insert(norm.clone()) {
            out.push((norm, line));
        }
    };
    for (i, line) in content.lines().enumerate() {
        let lineno = (i + 1) as u64;

        // 1. Concatenation runs: stitch the literal fragments into one path.
        let mut consumed: Vec<(usize, usize)> = Vec::new();
        for run in CONCAT_RE.find_iter(line) {
            let joined: String = STRING_LIT_RE
                .captures_iter(run.as_str())
                .map(|c| c.get(1).map(|m| m.as_str()).unwrap_or(""))
                .collect();
            if let Some(norm) = normalize_code_path(&joined) {
                emit(norm, lineno, &mut out, &mut seen);
            }
            consumed.push((run.start(), run.end()));
        }

        // 2. Standalone leading-slash literals outside any consumed run.
        for cap in LITERAL_PATH_RE.captures_iter(line) {
            let whole = cap.get(0).unwrap();
            if consumed
                .iter()
                .any(|(s, e)| whole.start() >= *s && whole.end() <= *e)
            {
                continue;
            }
            if let Some(m) = cap.get(1)
                && let Some(norm) = normalize_code_path(m.as_str())
            {
                emit(norm, lineno, &mut out, &mut seen);
            }
        }
    }
    out
}

/// True if a row's text marks the route as deprecated.
pub(super) fn is_deprecated(row_lower: &str) -> bool {
    DEPRECATION_MARKERS.iter().any(|m| row_lower.contains(m))
}

/// Parse a spec's markdown into version + routes. Only rows under the ROUTES
/// section become routes; the version is matched anywhere (it lives in META).
pub(crate) fn parse_spec(spec: &str) -> ParsedSpec {
    let version = VERSION_RE
        .captures(spec)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());

    let mut routes: Vec<DocRoute> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut section = Section::Other;

    for line in spec.lines() {
        // Section headers are bolded cells: **META**, **ROUTES**, **PREPROD**, **LINKS**.
        let upper = line.to_uppercase();
        if upper.contains("**ROUTES**") {
            section = Section::Routes;
            continue;
        } else if upper.contains("**META**")
            || upper.contains("**PREPROD**")
            || upper.contains("**LINKS**")
        {
            section = Section::Other;
            continue;
        }
        if section != Section::Routes {
            continue;
        }
        if !line.contains('|') {
            continue;
        }

        let cells: Vec<&str> = line
            .split('|')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .collect();
        if cells.is_empty() {
            continue;
        }
        let label = HTML_RE.replace_all(cells[0], "").trim().to_string();
        let row_lower = line.to_lowercase();
        let deprecated = is_deprecated(&row_lower);

        // The route(s) live in the value cell(s). A cell can hold several paths
        // split by <br> or newlines (e.g. v2/v3 variants of the same endpoint).
        for cell in &cells[1..] {
            for fragment in cell.split("<br").flat_map(|f| f.split('\n')) {
                if let Some(path) = normalize_path(fragment)
                    && seen.insert(path.clone())
                {
                    routes.push(DocRoute {
                        label: label.clone(),
                        query: route_search_query(&path),
                        path,
                        status: if deprecated {
                            DocStatus::Deprecated
                        } else {
                            DocStatus::Active
                        },
                    });
                }
            }
        }
    }

    ParsedSpec { version, routes }
}

/// First dotted-numeric run in a string → its components. Tolerates any prefix:
/// "v4.9.5", "release-4.9.10", "app-v2.3.0" all parse. Requires ≥1 dot.
pub(super) fn parse_semver(s: &str) -> Option<Vec<u64>> {
    let run = SEMVER_RE.find(s)?.as_str();
    let nums: Vec<u64> = run
        .split('.')
        .filter_map(|p| p.parse::<u64>().ok())
        .collect();
    if nums.is_empty() { None } else { Some(nums) }
}

/// Compare the documented version against the repo's latest tag.
pub(crate) fn compare_versions(doc: Option<&str>, tag: Option<&str>) -> VersionVerdict {
    let (Some(d), Some(t)) = (doc.and_then(parse_semver), tag.and_then(parse_semver)) else {
        return VersionVerdict::Unknown;
    };
    let len = d.len().max(t.len());
    for i in 0..len {
        let dv = d.get(i).copied().unwrap_or(0);
        let tv = t.get(i).copied().unwrap_or(0);
        if dv < tv {
            return VersionVerdict::DocBehind;
        }
        if dv > tv {
            return VersionVerdict::DocAhead;
        }
    }
    VersionVerdict::InSync
}

/// Masked, display-safe preview of a secret — never the full value.
pub(crate) fn mask_secret(kind: SecretKind, v: &str) -> String {
    match kind {
        SecretKind::Email => match v.split_once('@') {
            Some((local, domain)) => {
                let head = local
                    .chars()
                    .next()
                    .map(|c| c.to_string())
                    .unwrap_or_default();
                format!("{head}***@{domain}")
            }
            None => "***".to_string(),
        },
        SecretKind::Uuid => {
            let head: String = v.chars().take(8).collect();
            format!("{head}…")
        }
        SecretKind::Base64Secret => {
            let head: String = v.chars().take(4).collect();
            let tail: String = {
                let t: Vec<char> = v.chars().rev().take(4).collect();
                t.into_iter().rev().collect()
            };
            format!("{head}…{tail} ({} chars)", v.len())
        }
    }
}

/// Distinctive substring to search the codebase for this secret.
pub(super) fn secret_search_query(f: &SecretFinding) -> String {
    match f.kind {
        SecretKind::Base64Secret => f.value.chars().take(24).collect(),
        SecretKind::Uuid | SecretKind::Email => f.value.clone(),
    }
}

/// Extract secret-shaped strings (base64 keys/tokens, UUIDs, credential emails)
/// from the spec. Deduped by value.
pub(crate) fn extract_secrets(spec: &str) -> Vec<SecretFinding> {
    let mut out: Vec<SecretFinding> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let push = |kind: SecretKind,
                v: &str,
                key: String,
                seen: &mut std::collections::HashSet<String>,
                out: &mut Vec<SecretFinding>| {
        if seen.insert(key) {
            out.push(SecretFinding {
                kind,
                value: v.to_string(),
                masked: mask_secret(kind, v),
            });
        }
    };
    // UUIDs and emails are matched first; base64 cannot overlap them (dashes / '@').
    for m in UUID_RE.find_iter(spec) {
        push(
            SecretKind::Uuid,
            m.as_str(),
            m.as_str().to_lowercase(),
            &mut seen,
            &mut out,
        );
    }
    for m in EMAIL_RE.find_iter(spec) {
        push(
            SecretKind::Email,
            m.as_str(),
            m.as_str().to_lowercase(),
            &mut seen,
            &mut out,
        );
    }
    for m in SECRET_B64_RE.find_iter(spec) {
        let v = m.as_str();
        if looks_like_b64_secret(v) {
            push(
                SecretKind::Base64Secret,
                v,
                v.to_string(),
                &mut seen,
                &mut out,
            );
        }
    }
    out
}

/// Distinguish a real base64 key/token from a slash-delimited route path, which
/// the base64 character class (`/` included) otherwise matches. Real keys/tokens
/// carry base64 padding (`=`) or a `+`, or have no `/` at all; a long string
/// that's all `word/word/word` with neither is a path, not a secret.
pub(super) fn looks_like_b64_secret(s: &str) -> bool {
    s.contains('=') || s.contains('+') || !s.contains('/')
}

/// Reduce a caller-controlled token to a single, traversal-proof filename
/// component: keep only `[A-Za-z0-9._-]`, map everything else (path separators
/// included) to `_`, and strip leading `.` so the result can neither carry a
/// separator nor form a `.`/`..` dotfile. Allowlist by construction (CWE-22
/// defense-in-depth) rather than a denylist of "known-bad" characters.
pub(super) fn safe_component(s: &str) -> String {
    let mapped: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = mapped.trim_start_matches('.');
    if trimmed.is_empty() {
        "_".to_string()
    } else {
        trimmed.to_string()
    }
}

/// `~/.gl-mcp/spec_maps/{project}__{ref}[__{key}].json`. Every caller-controlled
/// token is reduced to a safe filename component (see [`safe_component`]), so the
/// snapshot always lands inside `spec_maps/` regardless of input — no path
/// traversal is possible.
///
/// `map_key` disambiguates multiple specs audited against the same project+ref
/// (e.g. Windows and macOS specs both targeting one desktop repo in a sweep), so
/// their snapshots — and their "changes since last audit" history — don't collide.
pub(super) fn map_path(project_id: &str, ref_name: &str, map_key: &str) -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let name = if map_key.is_empty() {
        format!(
            "{}__{}.json",
            safe_component(project_id),
            safe_component(ref_name)
        )
    } else {
        format!(
            "{}__{}__{}.json",
            safe_component(project_id),
            safe_component(ref_name),
            safe_component(map_key)
        )
    };
    std::path::PathBuf::from(home)
        .join(".gl-mcp")
        .join("spec_maps")
        .join(name)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_snapshot(
    project_id: &str,
    ref_name: &str,
    scanned_at: String,
    version: Option<&str>,
    version_verdict: VersionVerdict,
    audits: &[RouteAudit],
    secrets: &[SecretAudit],
    undocumented: &[(String, u64, String)],
) -> SpecSnapshot {
    SpecSnapshot {
        project_id: project_id.to_string(),
        ref_name: ref_name.to_string(),
        scanned_at,
        version: version.map(String::from),
        version_verdict: version_verdict.as_str().to_string(),
        routes: audits
            .iter()
            .map(|a| RouteSnap {
                path: a.route.path.clone(),
                verdict: a.verdict.as_str().to_string(),
            })
            .collect(),
        secrets: secrets
            .iter()
            .map(|s| SecretSnap {
                masked: s.finding.masked.clone(),
                kind: s.finding.kind.label().to_string(),
                hardcoded: !s.hardcoded_in.is_empty(),
            })
            .collect(),
        undocumented: undocumented.iter().map(|(p, _, _)| p.clone()).collect(),
    }
}

/// Human-readable changes from `prev` to `new`. Empty when nothing material moved.
pub(super) fn diff_snapshots(prev: &SpecSnapshot, new: &SpecSnapshot) -> Vec<String> {
    use std::collections::HashMap;
    let mut lines: Vec<String> = Vec::new();

    if prev.version_verdict != new.version_verdict {
        lines.push(format!(
            "version verdict: {} → {}",
            prev.version_verdict, new.version_verdict
        ));
    }

    let prev_routes: HashMap<&str, &str> = prev
        .routes
        .iter()
        .map(|r| (r.path.as_str(), r.verdict.as_str()))
        .collect();
    let new_routes: HashMap<&str, &str> = new
        .routes
        .iter()
        .map(|r| (r.path.as_str(), r.verdict.as_str()))
        .collect();
    for r in &new.routes {
        match prev_routes.get(r.path.as_str()) {
            None => lines.push(format!("+ route `{}` ({})", r.path, r.verdict)),
            Some(&pv) if pv != r.verdict => {
                lines.push(format!("~ route `{}`: {} → {}", r.path, pv, r.verdict))
            }
            _ => {}
        }
    }
    for r in &prev.routes {
        if !new_routes.contains_key(r.path.as_str()) {
            lines.push(format!("- route `{}` removed from spec", r.path));
        }
    }

    let prev_secrets: HashMap<&str, bool> = prev
        .secrets
        .iter()
        .map(|s| (s.masked.as_str(), s.hardcoded))
        .collect();
    let new_secrets: HashMap<&str, bool> = new
        .secrets
        .iter()
        .map(|s| (s.masked.as_str(), s.hardcoded))
        .collect();
    for s in &new.secrets {
        match prev_secrets.get(s.masked.as_str()) {
            None => lines.push(format!("+ secret `{}` ({})", s.masked, s.kind)),
            Some(&ph) if ph != s.hardcoded => lines.push(format!(
                "~ secret `{}`: hardcoded {} → {}",
                s.masked, ph, s.hardcoded
            )),
            _ => {}
        }
    }
    for s in &prev.secrets {
        if !new_secrets.contains_key(s.masked.as_str()) {
            lines.push(format!("- secret `{}` no longer in spec", s.masked));
        }
    }

    let prev_undoc: std::collections::HashSet<&str> =
        prev.undocumented.iter().map(String::as_str).collect();
    let new_undoc: std::collections::HashSet<&str> =
        new.undocumented.iter().map(String::as_str).collect();
    for p in &new.undocumented {
        if !prev_undoc.contains(p.as_str()) {
            lines.push(format!("+ undocumented endpoint `{p}` appeared in code"));
        }
    }
    for p in &prev.undocumented {
        if !new_undoc.contains(p.as_str()) {
            lines.push(format!(
                "- undocumented endpoint `{p}` resolved (now documented or gone)"
            ));
        }
    }

    lines
}

/// Skip clearly non-source files when expanding a directory entry — the literal
/// harvester would find nothing useful in them anyway, and they cost a fetch.
pub(super) fn is_code_file(path: &str) -> bool {
    const SKIP: &[&str] = &[
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".svg",
        ".ico",
        ".webp",
        ".bmp",
        ".pdf",
        ".lock",
        ".zip",
        ".gz",
        ".tar",
        ".woff",
        ".woff2",
        ".ttf",
        ".eot",
        ".otf",
        ".mp4",
        ".mp3",
        ".wav",
        ".bin",
        ".so",
        ".a",
        ".o",
        ".class",
        ".jar",
        ".keystore",
        ".jks",
        ".p12",
        ".ipa",
        ".apk",
        ".dmg",
    ];
    let lower = path.to_lowercase();
    !SKIP.iter().any(|ext| lower.ends_with(ext))
}

/// Harvest path literals from several (file, content) pairs, deduped by path
/// (first file wins), each tagged with its source file. Pure — testable.
pub(crate) fn harvest_multi(files: &[(String, String)]) -> Vec<(String, u64, String)> {
    let mut out: Vec<(String, u64, String)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (fpath, content) in files {
        for (p, line) in harvest_path_literals(content) {
            if seen.insert(p.clone()) {
                out.push((p, line, fpath.clone()));
            }
        }
    }
    out
}

pub(super) fn version_cell(o: &AuditOutcome) -> String {
    match o.version_verdict {
        VersionVerdict::DocBehind => format!(
            "STALE ({}<{})",
            o.doc_version.as_deref().unwrap_or("?"),
            o.latest_tag.as_deref().unwrap_or("?")
        ),
        VersionVerdict::InSync => "in-sync".to_string(),
        VersionVerdict::DocAhead => "ahead".to_string(),
        VersionVerdict::Unknown => "unknown".to_string(),
    }
}

pub(super) fn sweep_row(label: &str, o: &AuditOutcome) -> SweepRow {
    let count = |v: Verdict| o.audits.iter().filter(|a| a.verdict == v).count();
    SweepRow {
        label: label.to_string(),
        error: None,
        version: version_cell(o),
        cleanup: count(Verdict::CleanupDebt),
        drift: count(Verdict::Drift),
        stale: count(Verdict::StaleDoc),
        undoc: o.undocumented.len(),
        approx: o.harvest_mode == "search",
        secrets: o.secrets.len(),
        hardcoded: o
            .secrets
            .iter()
            .filter(|s| !s.hardcoded_in.is_empty())
            .count(),
        in_sync: count(Verdict::InSync),
    }
}

/// A sweep over nothing would render a confident report about nothing.
pub(super) fn require_targets(targets: &[SweepTarget]) -> Result<()> {
    if targets.is_empty() {
        return Err(Error::user_input(
            "no sweep targets given — pass at least one platform.",
        ));
    }
    Ok(())
}

pub(super) fn version_line(
    doc: Option<&str>,
    tag: Option<&str>,
    verdict: VersionVerdict,
) -> String {
    let doc = doc.unwrap_or("?");
    let tag = tag.unwrap_or("none");
    match verdict {
        VersionVerdict::InSync => format!("In sync — spec `{doc}` matches latest tag `{tag}`."),
        VersionVerdict::DocBehind => {
            format!(
                "**Spec is stale** — spec says `{doc}`, latest tag is `{tag}`. Refresh the spec."
            )
        }
        VersionVerdict::DocAhead => {
            format!("Spec `{doc}` is ahead of latest tag `{tag}` — unreleased, or tags lag.")
        }
        VersionVerdict::Unknown => {
            format!("Could not compare — spec version `{doc}`, latest tag `{tag}`.")
        }
    }
}
