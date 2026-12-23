//! GitLab CI/CD pipeline tools.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use serde_json::Value;
use std::fmt::Write as _;

/// Get pipeline details with jobs.
/// Repos/pipelines inspected concurrently by `analyze_pipeline_failures`.
const ANALYZE_CONCURRENCY: usize = 8;

/// UUIDs, long numbers and hashes are collapsed so the *same* failure clusters
/// together instead of splitting per run.
static VOLATILE_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        // Note: the numeric arm is deliberately NOT \b-anchored — durations and
        // sizes arrive glued to units ("1234ms", "512MB"), and a word-boundary
        // form silently fails to mask them, so the same fault would not cluster.
        r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|\b[0-9a-f]{7,}\b|\d{2,}",
    )
    .unwrap()
});

/// The first HTTP status code in a failure log, if one is stated.
///
/// Read from the **log** rather than the cluster signature: `normalize_signature`
/// masks runs of digits so that identical faults cluster together, which also erases
/// the codes — numeric markers tested against the signature could only ever fire on
/// the short-signature fallback path, and silently missed every other case.
///
/// A bare three-digit number is not evidence ("took 403 ms"), so a code counts only
/// when it sits next to a status word or carries its canonical reason phrase.
static HTTP_STATUS_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(?:status[ _-]?code|statuscode|status|https?|response|returned|error|code)\D{0,4}(\d{3})\b|\b(\d{3})\s+(?:unauthorized|forbidden|not\s+found|unprocessable|too\s+many|bad\s+gateway|service\s+unavailable|gateway\s+time)",
    )
    .expect("HTTP_STATUS_RE is a valid regex")
});

/// Key substrings whose values are **never** rendered. Checked first, so a key
/// like `<vendor>_CLIENT_ID` is denied even though it ends in `_ID`.
const SECRETISH: &[&str] = &[
    "SECRET",
    "TOKEN",
    "PASSWORD",
    "PASSWD",
    "PASS",
    "KEY",
    "CREDENTIAL",
    "PRIVATE",
    "AUTH",
    "CERT",
    "CRT",
    "PEM",
    "SALT",
    "SIGNATURE",
    "WEBHOOK",
    "DSN",
    "CLIENT_ID",
    "SESSION",
    "COOKIE",
];

static PEM_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?s)-----BEGIN [A-Z0-9 ]*-----.*?-----END [A-Z0-9 ]*-----")
        .expect("PEM_RE is a valid regex")
});

static SECRET_ASSIGN_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r#"(?i)("?[A-Za-z0-9_.-]*(?:SECRET|TOKEN|PASSWORD|PASSWD|PASSPHRASE|KEY|CREDENTIAL|PRIVATE|AUTH|CERT|CRT|SALT|SIGNATURE|WEBHOOK|DSN|SESSION|COOKIE)[A-Za-z0-9_.-]*"?\s*[:=]\s*)("[^"]*"|'[^']*'|\S+)"#,
    )
    .expect("SECRET_ASSIGN_RE is a valid regex")
});

/// Provider token prefixes, matched anywhere: redaction is default-deny, so a token
/// glued to a word is still masked. Only the short `sk-` needs a word boundary, or
/// ordinary words like "task-…" would be mangled.
static TOKENISH_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(?:glpat-[A-Za-z0-9_-]{15,}|xox[baprs]-[A-Za-z0-9-]{8,}|gh[pousr]_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|\bsk-[A-Za-z0-9]{20,})",
    )
    .expect("TOKENISH_RE is a valid regex")
});

static LONG_B64_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"[A-Za-z0-9+/]{80,}={0,2}").expect("LONG_B64_RE is a valid regex")
});

#[cfg(test)]
mod diagnose_tests;
#[cfg(test)]
mod tests;

mod diagnose;
mod fetch;
mod fetch2;
mod logic;
mod render;
pub use self::diagnose::{diagnose_job, fix_job_runner};
pub use self::fetch::*;
pub use self::fetch2::*;
pub(crate) use self::logic::*;
pub(crate) use self::render::*;
