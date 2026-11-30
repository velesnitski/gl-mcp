//! projects: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Refuse a request whose delivery route is unstated or unusable.
///
/// Shared by every tool that mints a credential, so the safe default cannot drift
/// apart between them — which is precisely what had happened: one tool asked how the
/// secret should travel while its neighbour simply printed it.
pub(crate) fn delivery_error(store_as_ci_variable: &str, reveal_token: bool) -> Option<String> {
    let storing = !store_as_ci_variable.is_empty();
    if !storing && !reveal_token {
        return Some(
            "choose how the credential is delivered before it is created.\n\n\
- `store_as_ci_variable: \"MY_KEY\"` — written into a masked CI/CD variable; only \
metadata is returned. Prefer this.\n\
- `reveal_token: true` — returned in the response, which places a live credential in \
this conversation's transcript and the model's context. Use only when something \
outside CI must consume the value.\n\n\
Nothing was created."
                .to_string(),
        );
    }
    if storing
        && !store_as_ci_variable
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Some(format!(
            "`{store_as_ci_variable}` is not a valid CI variable key (letters, digits and underscore only). Nothing was created."
        ));
    }
    None
}

/// Reject a malformed request **before** a credential exists.
///
/// Every check here is deliberately pre-flight: a token that is created and then found
/// to be undeliverable has already been minted, and cleaning that up is strictly worse
/// than never issuing it.
pub(crate) fn pat_request_error(
    scopes: &[&str],
    access_level: u32,
    store_as_ci_variable: &str,
    reveal_token: bool,
) -> Option<String> {
    if scopes.is_empty() {
        return Some(format!(
            "At least one scope is required. Valid: {}",
            PAT_SCOPES.join(", ")
        ));
    }
    for s in scopes {
        if !PAT_SCOPES.contains(s) {
            return Some(format!(
                "Invalid scope '{s}'. Valid: {}",
                PAT_SCOPES.join(", ")
            ));
        }
    }
    if !(10..=50).contains(&access_level) || !access_level.is_multiple_of(10) {
        return Some("access_level must be 10 (guest), 20 (reporter), 30 (developer), 40 (maintainer) or 50 (owner).".to_string());
    }
    delivery_error(store_as_ci_variable, reveal_token)
}

/// String list from a JSON array field (`tag_list`, `scopes`); empty when absent.
pub(crate) fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Runner facts from `GET /projects/:id/runners`, after [`with_runner_details`].
pub(crate) fn runner_facts(raw: &[Value]) -> Vec<RunnerFacts> {
    raw.iter()
        .map(|r| RunnerFacts {
            online: (r["online"].as_bool().unwrap_or(false)
                || r["status"].as_str() == Some("online"))
                && !r["paused"].as_bool().unwrap_or(false),
            tags: str_list(&r["tag_list"]),
            run_untagged: r["run_untagged"].as_bool(),
        })
        .collect()
}

/// Decide whether a job carrying `job_tags` can be picked up at all.
pub(crate) fn runner_verdict(runners: &[RunnerFacts], job_tags: &[String]) -> RunnerVerdict {
    if runners.is_empty() {
        return RunnerVerdict::NoRunners;
    }
    let online: Vec<&RunnerFacts> = runners.iter().filter(|r| r.online).collect();
    if online.is_empty() {
        return RunnerVerdict::AllOffline;
    }
    // An untagged job needs a runner willing to take untagged work; a tagged job
    // needs every one of its tags present on one runner. A runner whose settings
    // were not readable is never counted as a match, and never as a mismatch.
    let mut unknown = false;
    let eligible = online.iter().any(|r| match r.run_untagged {
        None => {
            unknown = true;
            false
        }
        Some(untagged) if job_tags.is_empty() => untagged,
        Some(_) => job_tags.iter().all(|t| r.tags.iter().any(|rt| rt == t)),
    });
    if eligible {
        RunnerVerdict::Eligible
    } else if unknown {
        RunnerVerdict::Unknown
    } else {
        RunnerVerdict::NoTagMatch
    }
}

/// "N.M" from a version string.
pub(super) fn minor_of(v: &str) -> Option<(u32, u32)> {
    let mut it = v.split('.');
    Some((
        it.next()?.trim_start_matches('v').parse().ok()?,
        it.next()?.parse().ok()?,
    ))
}

/// How far a runner is behind the instance: GitLab supports runners on the
/// instance's own major.minor; a runner on an older major is unsupported.
pub(crate) fn runner_lag(runner: &str, instance: &str) -> String {
    match (minor_of(runner), minor_of(instance)) {
        (Some((rm, rn)), Some((im, inn))) if (rm, rn) == (im, inn) => "current".into(),
        (Some((rm, _)), Some((im, _))) if rm < im => format!("⚠️ {} major behind", im - rm),
        (Some((rm, rn)), Some((im, inn))) if rm == im && rn < inn => {
            format!("{} minor behind", inn - rn)
        }
        (Some(_), Some(_)) => "ahead".into(),
        _ => "?".into(),
    }
}

/// Values of `key` in an array of objects (runner projects/groups).
pub(super) fn str_list_paths(v: &Value, key: &str) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x[key].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}
