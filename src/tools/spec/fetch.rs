//! spec: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Previous snapshot, if any. A missing file is the normal first run; an unreadable
/// or corrupt one is logged and treated as absent, so the audit still runs.
pub(super) async fn load_snapshot(
    project_id: &str,
    ref_name: &str,
    map_key: &str,
) -> Option<SpecSnapshot> {
    let path = map_path(project_id, ref_name, map_key);
    let content = match tokio::fs::read_to_string(&path).await {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::warn!("cannot read spec map {}: {e}", path.display());
            return None;
        }
    };
    serde_json::from_str(&content)
        .inspect_err(|e| tracing::warn!("ignoring corrupt spec map {}: {e}", path.display()))
        .ok()
}

pub(super) async fn save_snapshot(snap: &SpecSnapshot, map_key: &str) -> std::io::Result<()> {
    let path = map_path(&snap.project_id, &snap.ref_name, map_key);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(&path, serde_json::to_string_pretty(snap)?).await
}

/// Raw blob-search results (each has `path`, `startline`, `data`).
pub(super) async fn search_blobs(
    client: &GitLabClient,
    encoded: &str,
    query: &str,
    search_ref: &str,
    per_page: &str,
) -> Vec<Value> {
    let mut params: Vec<(&str, &str)> = vec![
        ("scope", "blobs"),
        ("search", query),
        ("per_page", per_page),
    ];
    if !search_ref.is_empty() {
        params.push(("ref", search_ref));
    }
    client
        .get(&format!("/projects/{encoded}/search"), &params)
        .await
        .or_default_logged()
}

/// Search one route in the repo, returning capped (file, line) hits.
pub(super) async fn search_route(
    client: &GitLabClient,
    encoded: &str,
    query: &str,
    search_ref: &str,
) -> Vec<(String, u64)> {
    search_blobs(client, encoded, query, search_ref, "5")
        .await
        .iter()
        .take(5)
        .map(|r| {
            (
                r["path"].as_str().unwrap_or("?").to_string(),
                r["startline"].as_u64().unwrap_or(0),
            )
        })
        .collect()
}

/// Harvest path literals across the repo via seed searches, mining each result
/// snippet for `"/..."` literals. Returns (path, line, file). Noisier than a
/// dedicated routes file, so callers namespace-filter the output.
pub(super) async fn harvest_via_search(
    client: &GitLabClient,
    encoded: &str,
    search_ref: &str,
) -> Vec<(String, u64, String)> {
    let futs = HARVEST_SEEDS.iter().map(|seed| {
        let client = client.clone();
        let encoded = encoded.to_string();
        let search_ref = search_ref.to_string();
        let seed = seed.to_string();
        async move { search_blobs(&client, &encoded, &seed, &search_ref, "20").await }
    });
    let batches = join_all(futs).await;

    let mut out: Vec<(String, u64, String)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for results in batches {
        for r in &results {
            let file = r["path"].as_str().unwrap_or("").to_string();
            let line = r["startline"].as_u64().unwrap_or(0);
            let data = r["data"].as_str().unwrap_or("");
            for cap in LITERAL_PATH_RE.captures_iter(data) {
                if let Some(m) = cap.get(1)
                    && let Some(norm) = normalize_code_path(m.as_str())
                    && seen.insert(norm.clone())
                {
                    out.push((norm, line, file.clone()));
                }
            }
        }
    }
    out
}

/// Resolve a `routes_file` value into (path, content) pairs to harvest.
/// Accepts a comma-separated list; each entry is either a file (fetched as-is)
/// or a directory (every code file under it, recursively). Fetches concurrently.
pub(super) async fn resolve_routes_files(
    client: &GitLabClient,
    project_id: &str,
    search_ref: &str,
    routes_file: &str,
) -> Vec<(String, String)> {
    let encoded = urlencoding::encode(project_id);

    // Build the flat list of file paths to fetch.
    let mut paths: Vec<String> = Vec::new();
    for entry in routes_file
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        let mut params: Vec<(&str, &str)> =
            vec![("path", entry), ("recursive", "true"), ("per_page", "100")];
        if !search_ref.is_empty() {
            params.push(("ref", search_ref));
        }
        let tree: Vec<Value> = client
            .get(&format!("/projects/{encoded}/repository/tree"), &params)
            .await
            .or_default_logged();
        let blobs: Vec<String> = tree
            .iter()
            .filter(|t| t["type"].as_str() == Some("blob"))
            .filter_map(|t| t["path"].as_str())
            .filter(|p| is_code_file(p))
            .map(String::from)
            .collect();
        if blobs.is_empty() {
            // Not a directory (or empty) — treat the entry as a single file.
            paths.push(entry.to_string());
        } else {
            paths.extend(blobs);
        }
    }
    if paths.len() > ROUTES_FILE_CAP {
        tracing::warn!(
            "routes_file expanded to {} files; capping at {ROUTES_FILE_CAP}",
            paths.len()
        );
        paths.truncate(ROUTES_FILE_CAP);
    }

    // Fetch concurrently (chunks of 10), keeping only files that exist.
    let mut out: Vec<(String, String)> = Vec::new();
    for chunk in paths.chunks(10) {
        let futs = chunk.iter().map(|path| {
            let client = client.clone();
            let project = project_id.to_string();
            let path = path.clone();
            let search_ref = search_ref.to_string();
            async move {
                crate::tools::commits::get_file_raw(&client, &project, &path, &search_ref)
                    .await
                    .map(|c| (path, c))
            }
        });
        out.extend(join_all(futs).await.into_iter().flatten());
    }
    out
}

/// Run the full audit (routes + version + security + reverse-drift) and persist
/// the metadata-map snapshot. Pure computation — no presentation.
pub(crate) async fn compute_audit(
    client: &GitLabClient,
    project_id: &str,
    spec: &str,
    ref_name: &str,
    routes_file: &str,
    map_key: &str,
) -> Result<AuditOutcome> {
    let encoded = urlencoding::encode(project_id);

    // Project metadata for links + default branch.
    let project: Value = client.get(&format!("/projects/{encoded}"), &[]).await?;
    let web_url = project["web_url"].as_str().unwrap_or("").to_string();
    let default_branch = project["default_branch"].as_str().unwrap_or("main");
    let search_ref = if ref_name.is_empty() {
        default_branch
    } else {
        ref_name
    };

    let parsed = parse_spec(spec);

    // Latest tag for the version check.
    let tags: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/repository/tags"),
            &[("per_page", "1"), ("order_by", "updated"), ("sort", "desc")],
        )
        .await
        .or_default_logged();
    let latest_tag = tags
        .first()
        .and_then(|t| t["name"].as_str())
        .map(String::from);
    let version_verdict = compare_versions(parsed.version.as_deref(), latest_tag.as_deref());

    // Documented match-keys and namespaces, captured before `parsed.routes` is
    // consumed below — used for reverse-drift.
    let documented_keys: std::collections::HashSet<String> =
        parsed.routes.iter().map(|r| path_key(&r.path)).collect();
    let documented_ns: std::collections::HashSet<String> = parsed
        .routes
        .iter()
        .filter_map(|r| first_segment(&r.path))
        .collect();

    // Search searchable routes concurrently (chunks of 10); non-searchable routes
    // go straight to NeedsReview with no API call.
    let mut audits: Vec<RouteAudit> = Vec::with_capacity(parsed.routes.len());
    let mut searchable: Vec<DocRoute> = Vec::new();
    for route in parsed.routes {
        if route.query.is_some() {
            searchable.push(route);
        } else {
            audits.push(RouteAudit {
                verdict: Verdict::NeedsReview,
                route,
                hits: Vec::new(),
            });
        }
    }

    for chunk in searchable.chunks(10) {
        let futs = chunk.iter().map(|route| {
            let client = client.clone();
            let encoded = encoded.to_string();
            let query = route.query.clone().unwrap_or_default();
            let search_ref = search_ref.to_string();
            let route = route.clone();
            async move {
                let hits = search_route(&client, &encoded, &query, &search_ref).await;
                let verdict = classify(route.status, true, !hits.is_empty());
                RouteAudit {
                    route,
                    hits,
                    verdict,
                }
            }
        });
        audits.extend(join_all(futs).await);
    }

    // Security: secrets pasted into the spec, cross-referenced against the code.
    let mut secret_audits: Vec<SecretAudit> = Vec::new();
    for chunk in extract_secrets(spec).chunks(10) {
        let futs = chunk.iter().map(|finding| {
            let client = client.clone();
            let encoded = encoded.to_string();
            let query = secret_search_query(finding);
            let search_ref = search_ref.to_string();
            let finding = finding.clone();
            async move {
                let hardcoded_in = search_route(&client, &encoded, &query, &search_ref).await;
                SecretAudit {
                    finding,
                    hardcoded_in,
                }
            }
        });
        secret_audits.extend(join_all(futs).await);
    }

    // Reverse drift: endpoints in code the spec never documented. Build a
    // code-side inventory (from a named routes file if given, else harvested by
    // search) and subtract the documented paths by match-key.
    let (code_endpoints, harvest_mode): (Vec<(String, u64, String)>, &str) =
        if !routes_file.is_empty() {
            // routes_file may be a single file, a comma-separated list, or a directory
            // (expanded to every code file under it). Harvest all, dedup by path.
            let files = resolve_routes_files(client, project_id, search_ref, routes_file).await;
            (harvest_multi(&files), "file")
        } else {
            // Search-harvested literals are noisy — keep only paths in a namespace
            // the spec already documents (suppresses filesystem/asset junk).
            let eps = harvest_via_search(client, &encoded, search_ref)
                .await
                .into_iter()
                .filter(|(p, _, _)| {
                    first_segment(p)
                        .map(|s| documented_ns.contains(&s))
                        .unwrap_or(false)
                })
                .collect();
            (eps, "search")
        };
    let mut undocumented: Vec<(String, u64, String)> = code_endpoints
        .into_iter()
        .filter(|(p, _, _)| !documented_keys.contains(&path_key(p)))
        .collect();
    undocumented.sort_by(|a, b| a.0.cmp(&b.0));

    // Local metadata map: diff against the previous run, then persist this one.
    let prev = load_snapshot(project_id, search_ref, map_key).await;
    let scanned_at = chrono::Utc::now().format("%Y-%m-%d %H:%M UTC").to_string();
    let snapshot = build_snapshot(
        project_id,
        search_ref,
        scanned_at,
        parsed.version.as_deref(),
        version_verdict,
        &audits,
        &secret_audits,
        &undocumented,
    );
    let changes = prev
        .as_ref()
        .map(|p| (p.scanned_at.clone(), diff_snapshots(p, &snapshot)));
    if let Err(e) = save_snapshot(&snapshot, map_key).await {
        tracing::warn!("failed to persist spec map: {e}");
    }

    Ok(AuditOutcome {
        project_id: project_id.to_string(),
        search_ref: search_ref.to_string(),
        web_url,
        doc_version: parsed.version,
        latest_tag,
        version_verdict,
        audits,
        secrets: secret_audits,
        undocumented,
        harvest_mode: harvest_mode.to_string(),
        changes,
    })
}

/// Audit a documented spec against a project's code: markdown report.
pub async fn audit_spec_drift(
    client: &GitLabClient,
    project_id: &str,
    spec: &str,
    ref_name: &str,
    routes_file: &str,
    summary_only: bool,
) -> Result<String> {
    let o = compute_audit(client, project_id, spec, ref_name, routes_file, "").await?;
    Ok(render_report(
        &o.project_id,
        &o.search_ref,
        &o.web_url,
        o.doc_version.as_deref(),
        o.latest_tag.as_deref(),
        o.version_verdict,
        &o.audits,
        &o.secrets,
        &o.undocumented,
        &o.harvest_mode,
        o.changes.as_ref(),
        summary_only,
    ))
}

/// Audit a documented spec against a project's code: HTML report.
pub async fn generate_spec_audit_report(
    client: &GitLabClient,
    project_id: &str,
    spec: &str,
    ref_name: &str,
    routes_file: &str,
) -> Result<String> {
    let o = compute_audit(client, project_id, spec, ref_name, routes_file, "").await?;
    Ok(render_html(&o))
}

/// Audit several specs against their repos concurrently, rolled up into one
/// cross-platform table. Each target audits independently (and persists its own
/// metadata-map snapshot via compute_audit); a failure on one platform doesn't
/// sink the others.
pub async fn sweep_spec_audit(
    client: &GitLabClient,
    targets: &[SweepTarget],
    summary_only: bool,
) -> Result<String> {
    require_targets(targets)?;
    let mut rows: Vec<SweepRow> = Vec::with_capacity(targets.len());
    for chunk in targets.chunks(SWEEP_CONCURRENCY) {
        let futs = chunk.iter().map(|t| {
            let client = client.clone();
            async move {
                // Disambiguate the metadata-map snapshot by label so platforms
                // sharing a repo+ref (e.g. Windows & macOS desktop) don't collide.
                let r = compute_audit(
                    &client,
                    &t.project_id,
                    &t.spec,
                    &t.ref_name,
                    &t.routes_file,
                    &t.label,
                )
                .await;
                (t.label.clone(), r)
            }
        });
        for (label, result) in join_all(futs).await {
            match result {
                Ok(o) => rows.push(sweep_row(&label, &o)),
                Err(e) => rows.push(SweepRow {
                    label,
                    error: Some(e.short_message()),
                    version: String::new(),
                    cleanup: 0,
                    drift: 0,
                    stale: 0,
                    undoc: 0,
                    approx: false,
                    secrets: 0,
                    hardcoded: 0,
                    in_sync: 0,
                }),
            }
        }
    }
    if rows.iter().all(|r| r.error.is_some()) {
        return Err(Error::other(format!(
            "all {} spec audits failed — first: {}",
            rows.len(),
            rows[0].error.as_deref().unwrap_or("?")
        )));
    }
    Ok(render_sweep(&rows, summary_only))
}

/// Audit several teams' specs against their repos concurrently and render one
/// clickable cross-team HTML report (summary cards, team table, per-team detail).
pub async fn generate_sweep_report(
    client: &GitLabClient,
    targets: &[SweepTarget],
) -> Result<String> {
    require_targets(targets)?;
    let mut teams: Vec<(String, Option<AuditOutcome>)> = Vec::with_capacity(targets.len());
    for chunk in targets.chunks(SWEEP_CONCURRENCY) {
        let futs = chunk.iter().map(|t| {
            let client = client.clone();
            async move {
                let r = compute_audit(
                    &client,
                    &t.project_id,
                    &t.spec,
                    &t.ref_name,
                    &t.routes_file,
                    &t.label,
                )
                .await
                .ok();
                (t.label.clone(), r)
            }
        });
        teams.extend(join_all(futs).await);
    }
    if teams.iter().all(|(_, outcome)| outcome.is_none()) {
        return Err(Error::other(format!(
            "all {} spec audits failed — no report rendered rather than an empty one.",
            teams.len()
        )));
    }
    Ok(render_sweep_html(&teams))
}
