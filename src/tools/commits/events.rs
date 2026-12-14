//! commits: a user's events inside a time window, with truncation detection.

#[allow(unused_imports)]
use super::*;

/// Event pages read per user and window (100 events each). GitLab filters by
/// date on its side, so only a very busy window reaches this.
const MAX_EVENT_PAGES: usize = 50;

/// A user's events inside a time window.
#[derive(Debug, Default)]
pub struct UserEvents {
    pub events: Vec<Value>,
    /// The page ceiling was reached before the window start: counts derived
    /// from `events` are a lower bound.
    pub truncated: bool,
}

/// Fetch a user's events since `since_ts`, newest first, marking truncation.
pub async fn fetch_user_events_window(
    client: &GitLabClient,
    user_id: u64,
    since_ts: i64,
) -> Result<UserEvents> {
    // `after` is exclusive and date-only: start a day early, trim exactly below.
    let after = chrono::DateTime::from_timestamp(since_ts - 86_400, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    let mut params = vec![("sort", "desc")];
    if !after.is_empty() {
        params.push(("after", after.as_str()));
    }
    let all: Vec<Value> = client
        .get_all_pages(
            &format!("/users/{user_id}/events"),
            &params,
            MAX_EVENT_PAGES,
        )
        .await?;
    let at_ceiling = all.len() >= MAX_EVENT_PAGES * 100;
    let ts = |e: &Value| {
        e["created_at"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp())
    };
    // Truncated only if even the oldest event read is still inside the window.
    let truncated = at_ceiling && all.last().and_then(ts).is_some_and(|t| t >= since_ts);
    let events = all
        .into_iter()
        .filter(|e| ts(e).is_some_and(|t| t >= since_ts))
        .collect();
    Ok(UserEvents { events, truncated })
}

/// Fetch user events for a time window (events only).
pub async fn fetch_user_events(
    client: &GitLabClient,
    user_id: u64,
    since_ts: i64,
) -> Result<Vec<Value>> {
    Ok(fetch_user_events_window(client, user_id, since_ts)
        .await?
        .events)
}

/// Note for output whose counts come from a truncated event window.
pub(crate) fn truncation_note(usernames: &[&str]) -> Option<String> {
    (!usernames.is_empty()).then(|| {
        format!(
            "*Event history capped at {} events for {}: their counts are a lower bound.*",
            MAX_EVENT_PAGES * 100,
            usernames
                .iter()
                .map(|u| format!("@{u}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}
