//! Spec-drift audit: cross-reference a documented API/metadata spec (e.g. a
//! per-platform app-spec article from a knowledge base) against the actual
//! codebase.
//!
//! Three checks:
//! - **Route drift** — each endpoint the spec documents is searched in the repo
//!   and classified: cleanup-debt (spec flags it for removal but it's still
//!   wired in), stale-doc (flagged for removal and already gone), drift (listed
//!   as active but missing), or in-sync.
//! - **Version** — the spec's documented version vs the repo's latest tag.
//! - (needs-review) routes whose path is too generic to match reliably are
//!   surfaced rather than silently guessed.
//!
//! gl-mcp stays GitLab-only: the spec text is supplied by the caller (fetch the
//! article with whatever KB tool you use, pass its markdown in via `spec`).
//! This module does only the GitLab-side analysis.
//!
//! The per-route audit set ([`RouteAudit`]) is the natural unit a future local
//! "metadata map" would persist after the first run, so run-over-run diffs and
//! reverse-drift (code endpoints absent from the spec) can be layered on top
//! without re-deriving the heuristics here.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use futures::future::join_all;
use serde_json::Value;
use std::fmt::Write as _;
use std::sync::LazyLock;

/// Inline HTML tags used for colour-coding in wiki tables.
static HTML_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"<[^>]+>").unwrap());

/// `{{api}}` / `{{cdn}}` style template tokens prefixed to documented routes.
static TEMPLATE_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\{\{[^}]*\}\}").unwrap());

/// Interpolation placeholders: `\(identifier)` or `(identifier)`.
static INTERP_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\\?\([^)]*\)").unwrap());

/// First path-like token in a cell: an absolute `/a/b` path, or a relative
/// `a/b` path with at least one slash. Bare single words don't match.
static PATH_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"/[A-Za-z0-9_][\w\-./]*|[A-Za-z0-9_]+(?:/[\w\-.]+)+").unwrap()
});

/// Documented version, requiring at least one dot (so "version 4" alone is ignored).
static VERSION_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)version[:\s]+v?([0-9]+(?:\.[0-9]+)+)").unwrap());

/// First dotted-numeric run anywhere in a string (e.g. inside a tag like `release-4.9.10`).
static SEMVER_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"[0-9]+(?:\.[0-9]+)+").unwrap());

/// Base64-ish secret blob (AES keys, encrypted tokens). Min length avoids
/// matching short obfuscated route segments.
static SECRET_B64_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"[A-Za-z0-9+/]{32,}={0,2}").unwrap());

/// UUID (app identifiers, device IDs).
static UUID_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b")
        .unwrap()
});

/// Email addresses (service-account credentials).
static EMAIL_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)\b[a-z0-9._%+\-]+@[a-z0-9.\-]+\.[a-z]{2,}\b").unwrap()
});

/// A quoted, leading-slash path literal in source code, e.g. `return "/v3/user"`.
/// Group 1 is the raw path (interpolation normalized out later).
static LITERAL_PATH_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"["'](/[A-Za-z0-9_][\w\-./{}()\\:]*)["']"#).unwrap());

/// `{identifier}` path-parameter placeholder.
static BRACE_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\{[^}]*\}").unwrap());

/// A run of 2+ string literals joined by `+` — a path split across fragments,
/// e.g. `"/v3" + "/user"`. Captures the whole run; literals mined separately.
static CONCAT_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#""[^"]*"(?:\s*\+\s*"[^"]*")+"#).unwrap());

/// A single double-quoted string literal; group 1 is its contents.
static STRING_LIT_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#""([^"]*)""#).unwrap());

/// Two or more consecutive slashes (left after stripping an interpolated segment).
static MULTISLASH_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"/{2,}").unwrap());

/// Seed queries to surface lines that define path literals when no routes file
/// is given. Each match's snippet is mined for path literals. Both double- and
/// single-quote forms are seeded so single-quote languages (PHP/Laravel, Ruby,
/// Python) aren't missed, plus call-style forms like `Route::get('/...')`.
const HARVEST_SEEDS: &[&str] = &[
    "return \"/",
    "= \"/",
    ": \"/",
    "\"/v",
    "\"/api",
    "return '/",
    "= '/",
    ": '/",
    "'/v",
    "'/api",
    "('/",
    "(\"/",
];

/// Substrings (lowercased) that mark a documented route as deprecated / scheduled
/// for removal. Mix of English and the Russian annotations used in the spec wiki.
const DEPRECATION_MARKERS: &[&str] = &[
    "неиспольз", // covers "не используется" and the misspelling "неиспользуеться"
    "не использ",
    "убрать",
    "почистить",
    "заглушка",
    "удалить",
    "moccasin", // background-color used to grey-out deprecated rows
    "deprecated",
    "obsolete",
    "remove",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocStatus {
    Active,
    Deprecated,
}

/// One route extracted from the spec.
#[derive(Debug, Clone)]
pub(crate) struct DocRoute {
    /// Human label from the left table cell, for report context.
    pub label: String,
    /// Normalized path: template token, query string and interpolation stripped.
    pub path: String,
    pub status: DocStatus,
    /// Code-search query, or None when the path is too generic to match reliably.
    pub query: Option<String>,
}

/// Parsed spec: documented version plus all routes (deduped by normalized path).
#[derive(Debug, Default)]
pub(crate) struct ParsedSpec {
    pub version: Option<String>,
    pub routes: Vec<DocRoute>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Spec flags it for removal, but it's still wired in — the actionable backlog.
    CleanupDebt,
    /// Listed as active but missing from code — investigate (renamed or dropped).
    Drift,
    /// Flagged for removal and already gone — safe to delete the spec row.
    StaleDoc,
    /// Active and present.
    InSync,
    /// Path too generic to match reliably — surfaced for a human.
    NeedsReview,
}

/// Per-route audit result. This is the unit a local metadata map would persist.
#[derive(Debug)]
pub(crate) struct RouteAudit {
    pub route: DocRoute,
    /// (file, line) matches, capped.
    pub hits: Vec<(String, u64)>,
    pub verdict: Verdict,
}

impl Verdict {
    fn as_str(self) -> &'static str {
        match self {
            Verdict::CleanupDebt => "cleanup-debt",
            Verdict::Drift => "drift",
            Verdict::StaleDoc => "stale-doc",
            Verdict::InSync => "in-sync",
            Verdict::NeedsReview => "needs-review",
        }
    }
}

#[derive(PartialEq)]
enum Section {
    Other,
    Routes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VersionVerdict {
    InSync,
    DocBehind,
    DocAhead,
    Unknown,
}

impl VersionVerdict {
    fn as_str(self) -> &'static str {
        match self {
            VersionVerdict::InSync => "in-sync",
            VersionVerdict::DocBehind => "doc-behind",
            VersionVerdict::DocAhead => "doc-ahead",
            VersionVerdict::Unknown => "unknown",
        }
    }
}

// ─── Security: secrets pasted into the spec ───

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SecretKind {
    Base64Secret,
    Uuid,
    Email,
}

impl SecretKind {
    fn label(self) -> &'static str {
        match self {
            SecretKind::Base64Secret => "key/token",
            SecretKind::Uuid => "uuid",
            SecretKind::Email => "credential email",
        }
    }
}

/// A secret-shaped string found in the spec. `value` is used only for the code
/// cross-reference and is NEVER rendered — reports show `masked` instead, so a
/// report pasted into a ticket or chat doesn't re-leak the secret.
#[derive(Debug, Clone)]
pub(crate) struct SecretFinding {
    pub kind: SecretKind,
    pub value: String,
    pub masked: String,
}

#[derive(Debug)]
pub(crate) struct SecretAudit {
    pub finding: SecretFinding,
    /// Code locations where the same literal appears (hardcoded). Empty = doc-only.
    pub hardcoded_in: Vec<(String, u64)>,
}

// ─── Local metadata map: persist each run, diff against the previous one ───
//
// After the first audit we persist a compact snapshot to `~/.gl-mcp/spec_maps/`.
// On the next run for the same project+ref we diff against it and surface what
// changed — routes that drifted or got fixed, the version verdict moving, secrets
// appearing or resolved. The file holds real internal route paths, so it lives
// in the user's data dir and is never committed.

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
struct RouteSnap {
    path: String,
    verdict: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
struct SecretSnap {
    masked: String,
    kind: String,
    hardcoded: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
pub(crate) struct SpecSnapshot {
    project_id: String,
    ref_name: String,
    scanned_at: String,
    version: Option<String>,
    version_verdict: String,
    routes: Vec<RouteSnap>,
    secrets: Vec<SecretSnap>,
    #[serde(default)]
    undocumented: Vec<String>,
}

/// Files to harvest from one routes-file resolution are capped, to bound API
/// calls when a directory entry expands to many blobs.
const ROUTES_FILE_CAP: usize = 60;

/// Everything an audit produces — shared by the markdown and HTML renderers.
pub(crate) struct AuditOutcome {
    project_id: String,
    search_ref: String,
    web_url: String,
    doc_version: Option<String>,
    latest_tag: Option<String>,
    version_verdict: VersionVerdict,
    audits: Vec<RouteAudit>,
    secrets: Vec<SecretAudit>,
    undocumented: Vec<(String, u64, String)>,
    harvest_mode: String,
    changes: Option<(String, Vec<String>)>,
}

/// One platform to audit in a sweep.
pub struct SweepTarget {
    pub label: String,
    pub project_id: String,
    pub spec: String,
    pub ref_name: String,
    pub routes_file: String,
}

/// Platforms run concurrently, but capped — each audit already fans out ~10
/// sub-requests internally, so this bounds total in-flight load on the API.
const SWEEP_CONCURRENCY: usize = 3;

/// One row of the cross-platform rollup.
struct SweepRow {
    label: String,
    error: Option<String>,
    version: String,
    cleanup: usize,
    drift: usize,
    stale: usize,
    undoc: usize,
    /// Reverse-drift was search-harvested (namespace-gated, approximate) rather
    /// than read from a routes file — undoc count is a lower bound.
    approx: bool,
    secrets: usize,
    hardcoded: usize,
    in_sync: usize,
}

/// Dark-theme styles shared with the other HTML reports (kept as a plain const
/// so no format-brace escaping is needed).
const SPEC_STYLE: &str = r#"*{margin:0;padding:0;box-sizing:border-box}
body{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif;background:#0d1117;color:#c9d1d9;padding:32px;line-height:1.6}
h1{color:#58a6ff;margin-bottom:8px;font-size:24px}
h2{color:#58a6ff;margin:36px 0 16px;font-size:18px;border-bottom:1px solid #21262d;padding-bottom:8px}
.sub{color:#8b949e;margin-bottom:24px;font-size:14px}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:14px;margin:16px 0}
.card{background:#161b22;border:1px solid #21262d;border-radius:8px;padding:18px}
.card-t{color:#8b949e;font-size:11px;text-transform:uppercase;letter-spacing:1px;margin-bottom:6px}
.card-v{font-size:28px;font-weight:700}
.card-s{color:#8b949e;font-size:12px;margin-top:4px}
.g{color:#3fb950}.r{color:#f85149}.y{color:#d29922}.b{color:#58a6ff}.gr{color:#8b949e}
table{width:100%;border-collapse:collapse;margin:12px 0}
th{background:#161b22;color:#8b949e;text-align:left;padding:10px 14px;font-size:11px;text-transform:uppercase;letter-spacing:.5px;border-bottom:2px solid #21262d}
td{padding:10px 14px;border-bottom:1px solid #21262d;font-size:14px}
.issue{background:#161b22;border:1px solid #21262d;border-radius:6px;padding:14px 18px;margin:8px 0}
.issue b{font-weight:600}.issue .m{color:#8b949e;font-size:13px;margin-top:4px}
.risk{border-left:3px solid #f85149}.warn{border-left:3px solid #d29922}.ok{border-left:3px solid #3fb950}
code{background:#21262d;padding:1px 6px;border-radius:4px;font-size:13px}
a{color:inherit;text-decoration:none;border-bottom:1px dotted #58a6ff}
a:hover{color:#58a6ff}
details{margin:24px 0;color:#8b949e;font-size:13px}
details summary{cursor:pointer;color:#58a6ff}
details p{margin-top:8px;max-width:900px}
footer{margin-top:48px;padding-top:16px;border-top:1px solid #21262d;color:#484f58;font-size:12px}
"#;

/// Expands a collapsed <details> when an in-page anchor targets something inside it.
const AUTO_OPEN_SCRIPT: &str = "<script>\nfunction openTarget(){var el=document.getElementById(location.hash.slice(1));while(el){if(el.tagName==='DETAILS'){el.open=true;break}el=el.parentElement}}\nwindow.addEventListener('hashchange',openTarget);openTarget();\n</script>\n";

#[cfg(test)]
mod tests;

mod fetch;
mod logic;
mod render;
pub use self::fetch::*;
pub(crate) use self::logic::*;
use self::render::*;
