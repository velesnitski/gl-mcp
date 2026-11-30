//! pipelines: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Sources meaning "something automated or an operator ran this" — the product
/// triggering infra work, a schedule, an API call, a Run-pipeline click.
///
/// The rest (`push`, `merge_request_event`) is development CI. Keeping them apart
/// is the whole point: a template repo whose MR pipelines are all red looks like a
/// total outage while production provisioning is perfectly healthy.
pub(super) fn is_automated_source(source: &str) -> bool {
    matches!(
        source,
        "trigger" | "api" | "schedule" | "pipeline" | "web" | "external"
    )
}

/// Collapse a raw error line into a stable, clusterable signature.
///
/// Masking volatile IDs is what makes repeats cluster, but on a message that is
/// mostly numbers it eats the whole thing and yields a useless `error: …`. When
/// the masked form retains almost no words, keep the original text instead —
/// a slightly over-specific cluster beats an empty one.
pub(super) fn normalize_signature(s: &str) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let masked = VOLATILE_RE.replace_all(&collapsed, "…");
    let words_left = masked.chars().filter(|c| c.is_alphabetic()).count();
    let chosen: &str = if words_left < 8 { &collapsed } else { &masked };
    let mut out: String = chosen.chars().take(140).collect();
    if chosen.chars().count() > 140 {
        out.push('…');
    }
    out
}

/// Best-effort root-cause line from a job log.
///
/// Prefers the first *specific* error over the generic `ERROR: Job failed: exit
/// code N` trailer, which every failed job ends with and which says nothing.
pub(super) fn error_signature(log: &str) -> Option<String> {
    let clean = strip_ansi(log);
    let mut fallback: Option<String> = None;
    for line in clean.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(pos) = ["error:", "fatal:", "panic:"]
            .iter()
            .filter_map(|m| lower.find(m))
            .min()
        else {
            continue;
        };
        let sig = normalize_signature(line[pos..].trim());
        if sig.is_empty() {
            continue;
        }
        if sig.to_ascii_lowercase().starts_with("error: job failed") {
            fallback.get_or_insert(sig);
            continue;
        }
        return Some(sig);
    }
    fallback
}

pub(super) fn http_status(hay: &str) -> Option<u16> {
    HTTP_STATUS_RE
        .captures_iter(hay)
        .filter_map(|c| c.get(1).or_else(|| c.get(2)))
        .filter_map(|m| m.as_str().parse::<u16>().ok())
        .find(|c| (400..600).contains(c))
}

/// Triage a failure. Deliberately conservative: anything not clearly transient is
/// **not** advertised as safe to retry.
///
/// Classified against the **whole log**, not just the cluster signature: the
/// decisive evidence ("already exists", `status-code=404`) is usually a few lines
/// below the `Error:` header that names the cluster.
///
/// `state` is separate from `config` on purpose. Both mean "do not retry", but the
/// remediation is unrelated — state drift is reconciled (import, state rm, delete
/// ordering), configuration is edited. Reporting drift as config sends people to
/// the wrong fix.
pub(super) fn failure_class(signature: &str, failure_reason: &str, log: &str) -> &'static str {
    let r = failure_reason.to_ascii_lowercase();
    if r.contains("runner_system_failure")
        || r.contains("stuck_or_timeout")
        || r.contains("scheduler_failure")
        || r.contains("api_failure")
    {
        return "transient";
    }
    let s = signature.to_ascii_lowercase();
    let hay = format!("{s} {}", log.to_ascii_lowercase());

    // State drift: the provider's view and reality disagree.
    const STATE: &[&str] = &[
        "already exists",
        "already managed",
        "duplicate key",
        "state lock",
        "resource already",
        "currently in use",
    ];
    if STATE.iter().any(|m| hay.contains(m)) {
        return "state";
    }
    // A delete/destroy that 404s: the object is already gone — also drift, and the
    // desired end state is in fact reached.
    let removing = ["deleting", "destroying", "destroy", "removing"]
        .iter()
        .any(|m| hay.contains(m));
    let missing = ["not found", "status-code=404", "404", "no longer exists"]
        .iter()
        .any(|m| hay.contains(m));
    if removing && missing {
        return "state";
    }

    // A status code states the verdict that the surrounding prose often leaves out.
    // Checked before the word lists so that "403 Forbidden" is read as permission
    // rather than matching some unrelated word elsewhere in the log.
    if let Some(code) = http_status(&hay) {
        match code {
            408 | 425 | 429 | 500 | 502 | 503 | 504 => return "transient",
            400 | 401 | 403 | 404 | 405 | 409 | 422 => return "config",
            _ => {}
        }
    }
    const TRANSIENT: &[&str] = &[
        "timeout",
        "timed out",
        "connection reset",
        "temporarily unavailable",
        "rate limit",
        "too many requests",
        "tls handshake",
        "no space left",
        "i/o timeout",
        "unexpected eof",
        "could not resolve host",
        "connection refused",
        "deadline exceeded",
    ];
    const CONFIG: &[&str] = &[
        "missing",
        "must be set",
        "not found",
        "no such file",
        "invalid",
        "unauthorized",
        "forbidden",
        "permission denied",
        "undefined",
        "undeclared",
        "does not exist",
        "unknown variable",
        "parse error",
        "syntax",
        "already exists",
        "conflict",
        "not set",
        "required",
        "unsupported",
    ];
    if TRANSIENT.iter().any(|m| s.contains(m)) {
        return "transient";
    }
    if CONFIG.iter().any(|m| s.contains(m)) {
        return "config";
    }
    "unknown"
}

/// Seconds between two RFC-3339 timestamps.
///
/// GitLab's `duration` counts only job execution, so a run that waited an hour for
/// a runner reports the same number as one that started instantly. For provisioning
/// the customer-facing figure is created→finished, and bridge/child pipelines report
/// a null `duration` entirely — wall clock is the only measure that always exists.
pub(super) fn wall_clock_secs(created: &str, finished: &str) -> Option<f64> {
    let c = chrono::DateTime::parse_from_rfc3339(created).ok()?;
    let f = chrono::DateTime::parse_from_rfc3339(finished).ok()?;
    let secs = (f - c).num_seconds();
    (secs >= 0).then_some(secs as f64)
}

/// End timestamp for a pipeline, tolerating the list endpoint's thinner shape.
///
/// `GET /projects/:id/pipelines` returns only `created_at` and `updated_at` — no
/// `finished_at`, no `duration`. Aggregates built from a listing therefore had no
/// timing sample at all and every median printed `n/a`, which reads as "too few
/// runs" rather than "this field is not in the response".
///
/// For a pipeline in a terminal state `updated_at` **is** the completion write, so
/// it stands in for `finished_at`. For one still running it is only the last
/// heartbeat — an elapsed-so-far, not a duration — so it is refused rather than
/// quietly widening the sample with numbers that mean something else.
pub(super) fn pipeline_end_ts<'a>(p: &'a Value, status: &str) -> Option<&'a str> {
    if let Some(f) = p["finished_at"].as_str().filter(|s| !s.is_empty()) {
        return Some(f);
    }
    if matches!(status, "success" | "failed" | "canceled" | "skipped") {
        return p["updated_at"].as_str().filter(|s| !s.is_empty());
    }
    None
}

/// Human duration: `1h 37m` / `4m 12s` / `26s`.
pub(super) fn human_secs(s: f64) -> String {
    let s = s as u64;
    if s >= 3600 {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

/// Mask credential material in a job log.
///
/// `get_pipeline` redacts trigger variables, but that protects one endpoint, not the
/// value: a CI script running under `set -x` echoes the same payload into its trace,
/// which is served by a different endpoint the variables rule never reached. A value
/// shown as `<redacted>` on the pipeline is therefore readable in full from the log
/// of a job on it, and a payload echo is what puts key and certificate bodies there.
/// Log output needs its own pass.
///
/// Widest rules first: PEM blocks, then secret-ish assignments, then bare token
/// shapes, then any long base64 run — the last catches key material whose field name
/// gave nothing away (`*_CRT`, `payload`, an array element).
///
/// **Short values are deliberately left alone.** A credential is not 6 characters
/// long, and redacting them would erase the evidence for the single most common CI
/// fault of all — the variable was never set. A blanked-out empty token looks
/// exactly like a present one.
pub(crate) fn redact_log(log: &str) -> String {
    let out = PEM_RE.replace_all(log, "<redacted PEM block>");
    let out = SECRET_ASSIGN_RE.replace_all(&out, |c: &regex::Captures| {
        let val = c[2].trim_matches(|ch| ch == '"' || ch == '\'');
        if val.len() < 8 {
            c[0].to_string()
        } else {
            format!("{}<redacted>", &c[1])
        }
    });
    let out = TOKENISH_RE.replace_all(&out, "<redacted token>");
    LONG_B64_RE
        .replace_all(&out, |c: &regex::Captures| {
            format!("<redacted base64: {} chars>", c[0].len())
        })
        .into_owned()
}

/// Remove ANSI escape sequences and carriage returns that GitLab embeds in CI
/// job traces, so the log is readable (no `\x1b[0K`/`\x1b[32;1m` noise) and
/// fewer tokens are spent on control codes.
pub(crate) fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if chars.peek() == Some(&'[') {
                    chars.next(); // consume '['
                    // CSI: param/intermediate bytes, then a final byte in @..~
                    while let Some(&nc) = chars.peek() {
                        chars.next();
                        if ('\u{40}'..='\u{7e}').contains(&nc) {
                            break;
                        }
                    }
                } else {
                    chars.next(); // drop the byte following a lone ESC
                }
            }
            '\r' => {} // drop carriage returns (progress-line overwrites)
            _ => out.push(c),
        }
    }
    out
}

/// Get CI job log (trace).
/// Lines of `log` matching `re`, 1-indexed, keeping at most `limit` — the **last**
/// matches, since the decisive error in a CI log sits near the end.
///
/// Returns the total number of matches alongside the kept ones, so a truncated
/// result can say how much it left out instead of looking complete.
pub(crate) fn grep_lines<'a>(
    log: &'a str,
    re: &regex::Regex,
    limit: usize,
) -> (usize, Vec<(usize, &'a str)>) {
    let hits: Vec<(usize, &str)> = log
        .lines()
        .enumerate()
        .filter(|(_, l)| re.is_match(l))
        .map(|(i, l)| (i + 1, l))
        .collect();
    let total = hits.len();
    let start = total.saturating_sub(limit);
    (total, hits[start..].to_vec())
}

/// A schedule's cron must have exactly five fields; GitLab's own error for anything
/// else is less specific than this.
pub(super) fn validate_cron(cron: &str, verb: &str) -> Result<()> {
    if cron.split_whitespace().count() != 5 {
        return Err(Error::user_input(format!(
            "`{cron}` is not a 5-field cron expression (minute hour day month weekday). Nothing was {verb}."
        )));
    }
    Ok(())
}

pub(super) fn valid_variable_key(k: &str) -> bool {
    !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The refusal arrives as JSON (`{"base": ["…"]}`, or keyed by attribute); keep the
/// human text only. Anything that is not such JSON is returned as is.
pub(super) fn refusal_text(message: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(message) else {
        return message.to_string();
    };
    let mut parts = Vec::new();
    match &v {
        Value::Object(map) => {
            for list in map.values() {
                parts.extend(crate::tools::projects::str_list(list));
                if let Some(s) = list.as_str() {
                    parts.push(s.to_string());
                }
            }
        }
        Value::String(s) => parts.push(s.clone()),
        _ => {}
    }
    if parts.is_empty() {
        message.to_string()
    } else {
        parts.join(" ")
    }
}

/// GitLab answers a pipeline it will not create with a 400 whose message is either
/// the rules outcome or the configuration errors. Say which, and what to do.
pub(crate) fn explain_refused_pipeline(ref_name: &str, message: &str) -> String {
    let message = refusal_text(message);
    let lower = message.to_lowercase();
    // Rules first: their wording also contains "configuration".
    let hint = if lower.contains("rules configuration")
        || lower.contains("will not run for the selected trigger")
        || lower.contains("would have been empty")
    {
        "No job's `rules` matched this ref and these variables, so there was nothing to run. Check the variable names and values the rules test for."
    } else if lower.contains("reference not found") || lower.contains("ref is invalid") {
        "The branch or tag does not exist in this project."
    } else if lower.contains("config") || lower.contains("yaml") || lower.contains("jobs:") {
        "The CI configuration on this ref is invalid — fix the keys named above (a value containing `: ` in an unquoted list item is a common cause)."
    } else {
        "GitLab refused to create the pipeline."
    };
    format!("Pipeline not created on `{ref_name}`: {message}\n\n{hint}")
}
