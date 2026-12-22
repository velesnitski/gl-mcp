//! dep_report: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Drop from last week's snapshots every repository not scanned this run that
/// GitLab confirms archived, moved or deleted. Any other answer (an outage, a
/// permission error) keeps it: findings are never dropped on a guess. Platform
/// pseudo-repositories are never looked up. Returns what was dropped, and why.
pub(super) async fn drop_retired(
    client: &crate::client::GitLabClient,
    snapshots: &mut [&mut Snapshot],
    scanned: &BTreeSet<String>,
) -> BTreeMap<String, Retired> {
    let candidates: BTreeSet<String> = snapshots
        .iter()
        .flat_map(|s| s.items.iter().map(|i| &i.repo))
        .filter(|r| {
            r.contains('/')
                && super::super::dependencies::platform_kind(r).is_none()
                && !scanned.contains(*r)
        })
        .cloned()
        .collect();
    let mut groups: BTreeMap<String, bool> = BTreeMap::new();
    let mut retired = BTreeMap::new();
    for repo in candidates {
        let url = match repo.strip_suffix(super::super::security::GROUP_SUFFIX) {
            Some(group) => format!("/groups/{}", urlencoding::encode(group)),
            None => format!("/projects/{}", urlencoding::encode(&repo)),
        };
        let project = match client.get::<serde_json::Value>(&url, &[]).await {
            Ok(v) => Some(v),
            Err(crate::error::Error::GitLab { status, .. })
                if status == reqwest::StatusCode::NOT_FOUND =>
            {
                None
            }
            Err(e) => {
                tracing::warn!("previous snapshot: kept {repo}, state unknown ({e})");
                continue;
            }
        };
        let mut archived_group = false;
        if project.is_some() {
            let parts: Vec<&str> = repo.split('/').collect();
            for n in 1..parts.len() {
                let group = parts[..n].join("/");
                let archived = match groups.get(&group) {
                    Some(&a) => a,
                    None => {
                        let path = format!("/groups/{}", urlencoding::encode(&group));
                        let a = client
                            .get::<serde_json::Value>(&path, &[])
                            .await
                            .is_ok_and(|v| v["archived"].as_bool() == Some(true));
                        groups.insert(group, a);
                        a
                    }
                };
                archived_group |= archived;
            }
        }
        if let Some(why) = retire_reason(&repo, project.as_ref(), archived_group) {
            tracing::info!("previous snapshot: dropped {repo} ({why})");
            retired.insert(repo, why);
        }
    }
    for s in snapshots.iter_mut() {
        s.items.retain(|i| !retired.contains_key(&i.repo));
    }
    retired
}

/// The weekly run: audit the group, diff against the previous snapshot (raw JSON,
/// if any), and return the email plus the snapshot to keep for next week.
pub async fn weekly_report(
    client: &crate::client::GitLabClient,
    group: &str,
    max_projects: usize,
    previous_json: Option<&str>,
    ci_previous_json: Option<&str>,
    today: &str,
) -> crate::error::Result<WeeklyReport> {
    let audit = super::super::dependencies::collect_audit(client, "", group, max_projects).await?;
    // An unreadable previous snapshot means a baseline week, not a failed report.
    let mut previous = dependency_previous(previous_json);
    let mut ci_previous: Option<Snapshot> =
        ci_previous_json.and_then(|j| serde_json::from_str(j).ok());
    let mut scanned: BTreeSet<String> = audit.scans.iter().map(|s| s.path.clone()).collect();
    // The platform answers every run, so its findings can always be judged fixed.
    scanned.extend(
        audit
            .infra
            .iter()
            .filter(|f| f.files.is_empty())
            .map(|f| f.repo.clone()),
    );
    if let Some(p) = &previous {
        scanned.extend(
            p.items
                .iter()
                .map(|i| &i.repo)
                .filter(|r| platform_rescanned(r, audit.platform))
                .cloned(),
        );
    }
    // Never-rescanned repositories would otherwise carry forever (ADR 083).
    let mut prev: Vec<&mut Snapshot> = previous.iter_mut().chain(ci_previous.iter_mut()).collect();
    let ci_scanned: BTreeSet<String> = audit.variable_scans().map(|s| s.path.clone()).collect();
    drop_retired(client, &mut prev, &(&scanned | &ci_scanned)).await;
    let mut items = items_from(&audit.findings, today);
    items.extend(items_from_infra(&audit.infra, today));
    let mut ci_items = items_from_ci_exposure(&audit.scans, today);
    ci_items.extend(items_from_unmasked_variables(audit.variable_scans(), today));
    // A repository whose variables could not be read this run is not rescanned for
    // them: its variable items carry over instead of reading as fixed.
    let unread: BTreeSet<&str> = audit
        .variable_scans()
        .filter(|s| s.variables.is_none())
        .map(|s| s.path.as_str())
        .collect();
    if let Some(p) = &ci_previous {
        ci_items.extend(
            p.items
                .iter()
                .filter(|i| i.ecosystem == CI_VARIABLE && unread.contains(i.repo.as_str()))
                .cloned(),
        );
    }
    let cd = diff(ci_previous.as_ref(), ci_items, &audit.scope, &ci_scanned);
    let d = diff(previous.as_ref(), items, &audit.scope, &scanned);
    let meta = ReportMeta::from_audit(&audit, &audit.name, today);
    let body = render_email(&meta, &d, false);
    let full = render_email(&meta, &d, true);
    let snapshot = Snapshot {
        schema: SNAPSHOT_SCHEMA,
        date: today.to_string(),
        scope: audit.scope.clone(),
        scanned: scanned.into_iter().collect(),
        subject: subject(&audit.name, &d),
        urgent_new: d.urgent_new(),
        items: d.open,
    };
    let ci_body = render_ci_email(&meta, &cd);
    let ci_snapshot = Snapshot {
        schema: SNAPSHOT_SCHEMA,
        date: today.to_string(),
        scope: audit.scope.clone(),
        scanned: ci_scanned.into_iter().collect(),
        subject: ci_subject(
            &audit.name,
            &cd,
            meta.ci_credentials.iter().filter(|c| c.live).count(),
            meta.ci_variables.len(),
        ),
        urgent_new: ci_new_live(&cd),
        items: cd.open,
    };
    let to_json = |s: &Snapshot| {
        serde_json::to_string_pretty(s)
            .map_err(|e| crate::error::Error::other(format!("snapshot: {e}")))
    };
    Ok(WeeklyReport {
        body,
        full,
        snapshot: to_json(&snapshot)?,
        ci_body,
        ci_snapshot: to_json(&ci_snapshot)?,
    })
}
