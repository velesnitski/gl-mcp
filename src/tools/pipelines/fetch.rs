//! pipelines: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// List pipelines for a project.
pub async fn list_pipelines(
    client: &GitLabClient,
    project_id: &str,
    status: &str,
    ref_name: &str,
    source: &str,
    per_page: u32,
) -> Result<String> {
    let per_page_str = per_page.to_string();
    let path = format!("/projects/{}/pipelines", urlencoding::encode(project_id));

    let mut params: Vec<(&str, &str)> = vec![
        ("per_page", &per_page_str),
        ("order_by", "updated_at"),
        ("sort", "desc"),
    ];
    if !status.is_empty() {
        params.push(("status", status));
    }
    if !ref_name.is_empty() {
        params.push(("ref", ref_name));
    }
    if !source.is_empty() {
        params.push(("source", source));
    }

    let pipelines: Vec<Value> = client.get(&path, &params).await?;

    Ok(render_list_pipelines(source, pipelines))
}

/// Analyze pipeline health and cluster failures for a project or a whole group.
///
/// Separates **automated/operator runs** (the real signal) from development CI,
/// then pulls the log of each recent automated failure, extracts a root-cause
/// signature, clusters identical causes and triages each as transient (safe to
/// retry) or config/state (retrying just burns cycles).
pub async fn analyze_pipeline_failures(
    client: &GitLabClient,
    project_id: &str,
    group_path: &str,
    days: u32,
    max_logs: usize,
) -> Result<String> {
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    // Resolve the scope to a concrete project list.
    let projects: Vec<(u64, String)> = if !group_path.is_empty() {
        let enc = urlencoding::encode(group_path);
        let list: Vec<Value> = client
            .get_all_pages(
                &format!("/groups/{enc}/projects"),
                &[
                    ("include_subgroups", "true"),
                    ("archived", "false"),
                    ("order_by", "last_activity_at"),
                    ("sort", "desc"),
                ],
                3,
            )
            .await?;
        list.iter()
            .filter_map(|p| {
                Some((
                    p["id"].as_u64()?,
                    p["path_with_namespace"].as_str()?.to_string(),
                ))
            })
            .collect()
    } else {
        let enc = urlencoding::encode(project_id);
        let p: Value = client.get(&format!("/projects/{enc}"), &[]).await?;
        vec![(
            p["id"].as_u64().unwrap_or_default(),
            p["path_with_namespace"]
                .as_str()
                .unwrap_or(project_id)
                .to_string(),
        )]
    };

    if projects.is_empty() {
        return Ok(format!("No projects found for '{group_path}{project_id}'."));
    }

    struct Run {
        project: String,
        project_id: u64,
        id: u64,
        status: String,
        automated: bool,
        source: String,
        duration: f64,
        /// created→finished; the only measure bridge pipelines always report.
        wall: Option<f64>,
        web_url: String,
    }

    // Fetch each project's recent pipelines, bounded concurrency.
    let mut runs: Vec<Run> = Vec::new();
    for chunk in projects.chunks(ANALYZE_CONCURRENCY) {
        let futs = chunk.iter().map(|(pid, path)| {
            let since = since.clone();
            async move {
                let list: Vec<Value> = client
                    .get(
                        &format!("/projects/{pid}/pipelines"),
                        &[("updated_after", since.as_str()), ("per_page", "100")],
                    )
                    .await
                    .or_default_logged();
                (*pid, path.clone(), list)
            }
        });
        for (pid, path, list) in futures::future::join_all(futs).await {
            for p in &list {
                let source = p["source"].as_str().unwrap_or("unknown").to_string();
                let status = p["status"].as_str().unwrap_or("?").to_string();
                let wall = pipeline_end_ts(p, &status)
                    .and_then(|end| wall_clock_secs(p["created_at"].as_str().unwrap_or(""), end));
                runs.push(Run {
                    project: path.clone(),
                    project_id: pid,
                    id: p["id"].as_u64().unwrap_or(0),
                    status,
                    automated: is_automated_source(&source),
                    source,
                    duration: p["duration"].as_f64().unwrap_or(0.0),
                    wall,
                    web_url: p["web_url"].as_str().unwrap_or("").to_string(),
                });
            }
        }
    }

    if runs.is_empty() {
        return Ok(format!(
            "No pipelines in the last {days}d for {} project(s).",
            projects.len()
        ));
    }

    let tally = |auto: bool, st: &str| {
        runs.iter()
            .filter(|r| r.automated == auto && r.status == st)
            .count()
    };
    let (a_total, d_total) = (
        runs.iter().filter(|r| r.automated).count(),
        runs.iter().filter(|r| !r.automated).count(),
    );
    let (a_ok, a_fail) = (tally(true, "success"), tally(true, "failed"));
    let (_d_ok, d_fail) = (tally(false, "success"), tally(false, "failed"));
    let finished = a_ok + a_fail;
    let rate = if finished > 0 {
        a_ok as f64 / finished as f64 * 100.0
    } else {
        0.0
    };
    // Wall clock, not job time: it answers "how long until this was done" and it
    // exists for bridge pipelines, whose `duration` is null.
    let mut durs: Vec<f64> = runs
        .iter()
        .filter(|r| r.automated && r.status == "success")
        .filter_map(|r| {
            r.wall.or(if r.duration > 0.0 {
                Some(r.duration)
            } else {
                None
            })
        })
        .collect();
    durs.sort_by(|a, b| a.total_cmp(b));
    // Bridge/child pipelines report a null duration, so this can legitimately be
    // empty — say so rather than printing a confident "0s".
    let median = match durs.get(durs.len() / 2) {
        Some(d) => format!("{} wall clock", human_secs(*d)),
        None => "n/a".to_string(),
    };

    let scope = if group_path.is_empty() {
        project_id
    } else {
        group_path
    };
    let mut out = vec![
        format!("# Pipeline failure analysis: `{scope}` (last {days}d)"),
        String::new(),
        format!(
            "**Automated / operator runs — the production signal:** {a_total} runs · ✅ {a_ok} · ❌ {a_fail} · success rate **{rate:.0}%** · median {median}"
        ),
        format!(
            "**Development CI (push / merge_request):** {d_total} runs · ❌ {d_fail} — *excluded from the numbers above; branch/MR failures are not customer impact*"
        ),
        String::new(),
    ];

    // Source mix — makes the signal/noise split auditable rather than asserted.
    let mut by_source: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for r in &runs {
        *by_source.entry(r.source.as_str()).or_default() += 1;
    }
    out.push(format!(
        "_Sources: {}_",
        by_source
            .iter()
            .map(|(s, n)| format!("{s} {n}"))
            .collect::<Vec<_>>()
            .join(" · ")
    ));
    out.push(String::new());

    // Cluster the automated failures by root cause.
    let mut failures: Vec<&Run> = runs
        .iter()
        .filter(|r| r.automated && r.status == "failed")
        .collect();
    failures.sort_by_key(|x| std::cmp::Reverse(x.id));
    let analyzed: Vec<&&Run> = failures.iter().take(max_logs).collect();

    if failures.is_empty() {
        out.push("No automated-run failures in the window. ✅".to_string());
        return Ok(out.join("\n"));
    }

    // (signature, class) -> (count, example run)
    let mut clusters: std::collections::BTreeMap<(String, String), (usize, String, String)> =
        std::collections::BTreeMap::new();

    for chunk in analyzed.chunks(ANALYZE_CONCURRENCY) {
        let futs = chunk.iter().map(|r| async move {
            let jobs: Vec<Value> = client
                .get(
                    &format!("/projects/{}/pipelines/{}/jobs", r.project_id, r.id),
                    &[("per_page", "100")],
                )
                .await
                .or_default_logged();
            let failed = jobs
                .iter()
                .find(|j| j["status"].as_str() == Some("failed"))
                .cloned();
            let (reason, sig, log_tail) = match failed {
                Some(j) => {
                    let reason = j["failure_reason"].as_str().unwrap_or("").to_string();
                    let job_id = j["id"].as_u64().unwrap_or(0);
                    // Redact before *any* use: the signature is derived from these
                    // lines and becomes a cluster label in the report.
                    let log = redact_log(
                        &client
                            .get_text(
                                &format!("/projects/{}/jobs/{job_id}/trace", r.project_id),
                                &[],
                            )
                            .await
                            .or_default_logged(),
                    );
                    // Keep a bounded tail for classification — the decisive
                    // evidence sits below the Error: header that names the cluster.
                    let tail: String = log
                        .chars()
                        .rev()
                        .take(4000)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    (reason.clone(), error_signature(&log), tail)
                }
                None => (String::new(), None, String::new()),
            };
            (r, reason, sig, log_tail)
        });
        for (r, reason, sig, log_tail) in futures::future::join_all(futs).await {
            let signature = sig.unwrap_or_else(|| {
                if reason.is_empty() {
                    "(no error line found in log)".to_string()
                } else {
                    format!("({reason})")
                }
            });
            let class = failure_class(&signature, &reason, &log_tail).to_string();
            let e = clusters.entry((class, signature)).or_insert((
                0,
                r.project.clone(),
                r.web_url.clone(),
            ));
            e.0 += 1;
        }
    }

    out.push(format!(
        "## Failure clusters ({} of {a_fail} automated failures analyzed)",
        analyzed.len()
    ));
    out.push(String::new());
    out.push("| # | Class | Root cause | Example |".to_string());
    out.push("|---|-------|-----------|---------|".to_string());
    let mut rows: Vec<_> = clusters.iter().collect();
    rows.sort_by_key(|x| std::cmp::Reverse(x.1.0));
    for ((class, sig), (count, project, url)) in &rows {
        let icon = match class.as_str() {
            "transient" => "🔁",
            "config" => "🛠",
            "state" => "🧭",
            _ => "❔",
        };
        let link = if url.is_empty() {
            project.clone()
        } else {
            format!("[{project}]({url})")
        };
        out.push(format!("| {count} | {icon} {class} | `{sig}` | {link} |"));
    }

    let transient: usize = rows
        .iter()
        .filter(|((c, _), _)| c == "transient")
        .map(|(_, (n, _, _))| n)
        .sum();
    let config: usize = rows
        .iter()
        .filter(|((c, _), _)| c == "config")
        .map(|(_, (n, _, _))| n)
        .sum();

    let state: usize = rows
        .iter()
        .filter(|((c, _), _)| c == "state")
        .map(|(_, (n, _, _))| n)
        .sum();

    out.push(String::new());
    out.push("## Retry guidance".to_string());
    out.push(format!(
        "- 🔁 **{transient} transient** — infrastructure/network noise; retrying is likely to succeed."
    ));
    out.push(format!(
        "- 🧭 **{state} state drift** — **do not retry**: the recorded state and reality disagree (object already exists, or a delete found nothing). Reconcile instead — import the existing object, drop it from state, or fix delete ordering."
    ));
    out.push(format!(
        "- 🛠 **{config} config** — **do not retry**: the same run will fail identically until the configuration is fixed."
    ));
    out.push(
        "- ❔ **unknown** — inspect with `get_job_log` before deciding; not classified as retryable."
            .to_string(),
    );
    out.push(String::new());
    out.push(
        "> ⚠️ Before retrying infra pipelines, check the plan for **destroy** operations — a partial apply can leave state inconsistent, and a blind retry can make it worse."
            .to_string(),
    );

    Ok(out.join("\n"))
}

pub async fn get_pipeline(
    client: &GitLabClient,
    project_id: &str,
    pipeline_id: u64,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);
    let path = format!("/projects/{encoded}/pipelines/{pipeline_id}");
    let p: Value = client.get(&path, &[]).await?;

    let status = p["status"].as_str().unwrap_or("?");
    let ref_name = p["ref"].as_str().unwrap_or("?");
    let source = p["source"].as_str().unwrap_or("?");
    let created = p["created_at"].as_str().unwrap_or("?");
    let finished = p["finished_at"].as_str().unwrap_or("running");
    let duration = p["duration"].as_f64().unwrap_or(0.0);
    let web_url = p["web_url"].as_str().unwrap_or("");
    let user = p["user"]["username"].as_str().unwrap_or("?");

    let duration_str = if duration >= 60.0 {
        format!("{}m {}s", duration as u64 / 60, duration as u64 % 60)
    } else {
        format!("{:.0}s", duration)
    };

    let mut parts = vec![
        format!("# Pipeline #{pipeline_id}"),
        String::new(),
        format!("**Status:** {status}"),
        format!("**Ref:** {ref_name}"),
        format!("**Source:** {source}"),
        format!("**Triggered by:** @{user}"),
        format!("**Duration:** {duration_str} (job time)"),
    ];
    // A pipeline GitLab could not even build (invalid .gitlab-ci.yml) fails with
    // zero jobs and no log anywhere — the reason lives only in this field.
    if let Some(err) = p["yaml_errors"].as_str().filter(|e| !e.is_empty()) {
        parts.push(format!("**Configuration error:** {err}"));
    }

    // Wall clock and queue time. `duration` counts execution only, so a run that
    // waited hours for a runner looks identical to one that started at once —
    // misleading wherever the question is "how long until this was done".
    if let Some(wall) = wall_clock_secs(created, finished) {
        let queued = p["queued_duration"].as_f64().unwrap_or(0.0);
        let mut line = format!("**Wall clock:** {} (created → finished)", human_secs(wall));
        if queued >= 1.0 {
            let _ = write!(line, " · **queued {}**", human_secs(queued));
        }
        // Long idle with little execution is the signature of runner starvation.
        if wall > 300.0 && duration > 0.0 && wall > duration * 10.0 {
            let _ = write!(
                line,
                " ⚠️ only {duration:.0}s executing — the rest was waiting"
            );
        }
        parts.push(line);
    }

    parts.extend([
        format!("**Created:** {created}"),
        format!("**Finished:** {finished}"),
        format!("**URL:** {web_url}"),
    ]);

    // Fetch jobs
    let jobs_path = format!("/projects/{encoded}/pipelines/{pipeline_id}/jobs");
    let jobs: Vec<Value> = client.get(&jobs_path, &[("per_page", "100")]).await?;

    // Failed before creating a single job: no log, and REST only carries
    // `yaml_errors`. Other causes (a blocked user, missing permission, an instance
    // or compliance policy) are recorded only as GraphQL `failureReason`.
    if jobs.is_empty() && status == "failed" && p["yaml_errors"].as_str().unwrap_or("").is_empty() {
        parts.push(zero_job_reason(client, &encoded, &p).await);
    }

    if !jobs.is_empty() {
        // Group by stage
        let mut stages: std::collections::BTreeMap<String, Vec<&Value>> =
            std::collections::BTreeMap::new();
        for job in &jobs {
            let stage = job["stage"].as_str().unwrap_or("unknown").to_string();
            stages.entry(stage).or_default().push(job);
        }

        parts.push(String::new());
        parts.push(format!("## Jobs ({})", jobs.len()));

        for (stage, stage_jobs) in &stages {
            parts.push(format!("\n### {stage}"));
            for job in stage_jobs {
                let job_id = job["id"].as_u64().unwrap_or(0);
                let name = job["name"].as_str().unwrap_or("?");
                let status = job["status"].as_str().unwrap_or("?");
                let duration = job["duration"].as_f64().unwrap_or(0.0);

                let icon = match status {
                    "success" => "✅",
                    "failed" => "❌",
                    "running" => "🔄",
                    "pending" => "⏳",
                    "canceled" => "⛔",
                    "skipped" => "⏭️",
                    "manual" => "👆",
                    _ => "❓",
                };

                // Include the numeric job id so get_job_log can be called directly.
                let mut line =
                    format!("- {icon} **{name}** [{status}] (job {job_id}) {duration:.0}s");
                if status == "failed"
                    && let Some(reason) = job["failure_reason"].as_str()
                    && !reason.is_empty()
                {
                    let _ = write!(line, " — {reason}");
                }
                parts.push(line);
            }
        }

        // A pending job renders the same whether it is queued or can never start.
        // Only when something is pending is the runner list worth one extra call.
        let pending: Vec<(&str, Vec<String>)> = jobs
            .iter()
            .filter(|j| j["status"].as_str() == Some("pending"))
            .map(|j| {
                (
                    j["name"].as_str().unwrap_or("?"),
                    crate::tools::projects::str_list(&j["tag_list"]),
                )
            })
            .collect();
        if !pending.is_empty() {
            let runners: Result<Vec<Value>> = client
                .get(
                    &format!("/projects/{encoded}/runners"),
                    &[("per_page", "100")],
                )
                .await;
            let runners = match runners {
                Ok(r) => Some(crate::tools::projects::with_runner_details(client, r).await),
                Err(_) => None,
            };
            parts.extend(render_runner_check(&pending, runners.as_deref()));
        }
    }

    // Downstream (multi-project) pipelines. A provisioning run commonly spans
    // several projects via bridge jobs, so the failure that matters is often two
    // hops below the pipeline you're looking at; without this the parent is just
    // red with no explanation.
    //
    // `trigger_jobs` superseded `bridges` in GitLab 19.2 — try the current route
    // first and fall back, so this works across instance versions.
    let mut bridges: Vec<Value> = client
        .get(&format!("{path}/trigger_jobs"), &[("per_page", "100")])
        .await
        .or_default_logged();
    if bridges.is_empty() {
        bridges = client
            .get(&format!("{path}/bridges"), &[("per_page", "100")])
            .await
            .or_default_logged();
    }
    if !bridges.is_empty() {
        parts.push(String::new());
        parts.push(format!("## Downstream pipelines ({})", bridges.len()));
        for b in &bridges {
            let name = b["name"].as_str().unwrap_or("?");
            let b_status = b["status"].as_str().unwrap_or("?");
            let d = &b["downstream_pipeline"];
            match d["id"].as_u64() {
                Some(did) => {
                    let d_status = d["status"].as_str().unwrap_or("?");
                    let d_url = d["web_url"].as_str().unwrap_or("");
                    let icon = if d_status == "failed" { "❌" } else { "•" };
                    parts.push(format!(
                        "- {icon} **{name}** [{b_status}] → pipeline #{did} [{d_status}] {d_url}"
                    ));
                }
                // A bridge with no downstream never spawned one — usually the
                // trigger itself failed, which is worth seeing.
                None => parts.push(format!(
                    "- ⚠️ **{name}** [{b_status}] → no downstream pipeline created"
                )),
            }
        }
    }

    // Trigger variables. For `trigger`/`api` pipelines these are often the only
    // link from a CI failure back to the business object it was acting on (which
    // org, which network), so they turn "pipeline failed" into "customer X's
    // provisioning failed". Values are default-deny redacted — see
    // `render_variable`. Needs elevated scope; a 403/404 just omits the section.
    let vars: Vec<Value> = client
        .get(&format!("{path}/variables"), &[])
        .await
        .or_default_logged();
    if !vars.is_empty() {
        parts.push(String::new());
        parts.push(format!("## Trigger variables ({})", vars.len()));
        parts.push("_Values shown only for plain identifiers; everything else redacted._".into());
        for v in &vars {
            let key = v["key"].as_str().unwrap_or("?");
            let value = v["value"].as_str().unwrap_or("");
            parts.push(render_variable(key, value));
        }
    }

    Ok(parts.join("\n"))
}

pub async fn get_job_log(
    client: &GitLabClient,
    project_id: &str,
    job_id: u64,
    tail: usize,
    pattern: &str,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    // Get job metadata first
    let job: serde_json::Value = client
        .get(&format!("/projects/{encoded}/jobs/{job_id}"), &[])
        .await?;

    let name = job["name"].as_str().unwrap_or("?");
    let status = job["status"].as_str().unwrap_or("?");
    let stage = job["stage"].as_str().unwrap_or("?");
    let duration = job["duration"].as_f64().unwrap_or(0.0);
    let failure_reason = job["failure_reason"].as_str().unwrap_or("");
    let meta = if status == "failed" && !failure_reason.is_empty() {
        format!(
            "**Stage:** {stage} | **Status:** {status} ({failure_reason}) | **Duration:** {duration:.0}s"
        )
    } else {
        format!("**Stage:** {stage} | **Status:** {status} | **Duration:** {duration:.0}s")
    };

    // The trace endpoint returns plain text, not JSON — use get_text (get::<String>
    // would try to JSON-deserialize the trace and fail with a parse error).
    // Strip the ANSI colour/erase codes GitLab embeds before processing.
    let log_text = redact_log(&strip_ansi(
        &client
            .get_text(&format!("/projects/{encoded}/jobs/{job_id}/trace"), &[])
            .await?,
    ));

    if log_text.trim().is_empty() {
        return Ok(format!(
            "## Job #{job_id}: {name}\n{meta}\n\n*(log is empty — the job may be pending/created, or its trace was erased)*"
        ));
    }

    // Pattern search scans the whole log, not the tail window — reaching the lines
    // the tail cuts off is the entire point of searching.
    if !pattern.is_empty() {
        let re = match regex::RegexBuilder::new(pattern)
            .case_insensitive(true)
            .build()
        {
            Ok(re) => re,
            Err(e) => {
                return Err(Error::user_input(format!(
                    "invalid pattern `{pattern}`: {e}"
                )));
            }
        };
        let total_lines = log_text.lines().count();
        let (total, hits) = grep_lines(&log_text, &re, tail);
        if total == 0 {
            return Ok(format!(
                "## Job #{job_id}: {name}\n{meta}\n\n*No line matches `{pattern}` ({total_lines} lines searched).*"
            ));
        }
        let note = if hits.len() < total {
            format!(
                "*`{pattern}`: {total} matching lines of {total_lines}, showing last {}*",
                hits.len()
            )
        } else {
            format!("*`{pattern}`: {total} matching lines of {total_lines}*")
        };
        let mut parts = vec![
            format!("## Job #{job_id}: {name}"),
            meta,
            note,
            String::new(),
        ];
        parts.push("```".to_string());
        for (n, l) in hits {
            parts.push(format!("{n}: {l}"));
        }
        parts.push("```".to_string());
        return Ok(parts.join("\n"));
    }

    // Tail: take last N lines
    let lines: Vec<&str> = log_text.lines().collect();
    let start = if lines.len() > tail {
        lines.len() - tail
    } else {
        0
    };
    let tail_lines = &lines[start..];

    let mut parts = vec![format!("## Job #{job_id}: {name}"), meta];

    if start > 0 {
        parts.push(format!("*...{start} lines skipped, showing last {tail}*"));
    }
    parts.push(String::new());
    parts.push("```".to_string());
    parts.push(tail_lines.join("\n"));
    parts.push("```".to_string());

    Ok(parts.join("\n"))
}

/// Create a pipeline schedule, after proving the ref resolves.
///
/// GitLab accepts a schedule whose `ref` does not exist: the API returns success, the
/// schedule appears in the UI, and it then simply never fires. Reporting success for
/// something that cannot run is worse than an error, because nobody goes looking, so
/// the ref is resolved first and a bad one is refused rather than created.
pub async fn create_pipeline_schedule(
    client: &GitLabClient,
    project_id: &str,
    description: &str,
    ref_name: &str,
    cron: &str,
    cron_timezone: &str,
    active: bool,
) -> Result<String> {
    validate_cron(cron, "created")?;
    ensure_ref_resolves(client, project_id, ref_name, "created").await?;
    let enc = urlencoding::encode(project_id);

    let body = serde_json::json!({
        "description": description,
        "ref": ref_name,
        "cron": cron,
        "cron_timezone": if cron_timezone.is_empty() { "UTC" } else { cron_timezone },
        "active": active,
    });
    let s: Value = client
        .post(&format!("/projects/{enc}/pipeline_schedules"), &body)
        .await?;

    let id = s["id"].as_u64().unwrap_or(0);
    let next = s["next_run_at"].as_str().unwrap_or("?");
    Ok([format!("Pipeline schedule **{description}** created for **{project_id}**."),
        String::new(),
        format!("**ID:** {id}"),
        format!("**Ref:** {ref_name} (verified to resolve)"),
        format!("**Cron:** `{cron}` ({})", if cron_timezone.is_empty() { "UTC" } else { cron_timezone }),
        format!("**Active:** {active}"),
        format!("**Next run:** {next}"),
        String::new(),
        format!("_Prove it now rather than waiting for the interval: `play_pipeline_schedule` with schedule_id {id}._")]
    .join("\n"))
}

/// Refuse a ref that does not resolve: GitLab accepts a schedule on it and then never
/// fires it. The commits endpoint takes a branch, tag or SHA, so one call covers them.
pub(super) async fn ensure_ref_resolves(
    client: &GitLabClient,
    project_id: &str,
    ref_name: &str,
    verb: &str,
) -> Result<()> {
    let path = format!(
        "/projects/{}/repository/commits/{}",
        urlencoding::encode(project_id),
        urlencoding::encode(ref_name)
    );
    if client.get::<Value>(&path, &[]).await.is_err() {
        return Err(Error::user_input(format!(
            "ref `{ref_name}` does not resolve in {project_id}, so a schedule on it would be accepted by GitLab and then never fire. Nothing was {verb}."
        )));
    }
    Ok(())
}

/// List a project's pipeline schedules.
pub async fn list_pipeline_schedules(client: &GitLabClient, project_id: &str) -> Result<String> {
    let enc = urlencoding::encode(project_id);
    let schedules: Vec<Value> = client
        .get(
            &format!("/projects/{enc}/pipeline_schedules"),
            &[("per_page", "100")],
        )
        .await?;
    Ok(render_schedules(project_id, &schedules))
}

/// Update a pipeline schedule. A new cron or ref is validated exactly as on creation.
#[allow(clippy::too_many_arguments)]
pub async fn update_pipeline_schedule(
    client: &GitLabClient,
    project_id: &str,
    schedule_id: u64,
    description: Option<&str>,
    ref_name: Option<&str>,
    cron: Option<&str>,
    cron_timezone: Option<&str>,
    active: Option<bool>,
) -> Result<String> {
    let mut body = serde_json::Map::new();
    if let Some(d) = description {
        body.insert("description".into(), d.into());
    }
    if let Some(c) = cron {
        validate_cron(c, "updated")?;
        body.insert("cron".into(), c.into());
    }
    if let Some(tz) = cron_timezone {
        body.insert("cron_timezone".into(), tz.into());
    }
    if let Some(a) = active {
        body.insert("active".into(), a.into());
    }
    if let Some(r) = ref_name {
        ensure_ref_resolves(client, project_id, r, "updated").await?;
        body.insert("ref".into(), r.into());
    }
    if body.is_empty() {
        return Err(Error::user_input(
            "nothing to update — pass at least one of description, ref_name, cron, cron_timezone, active.",
        ));
    }
    let changed: Vec<String> = body.keys().cloned().collect();
    let enc = urlencoding::encode(project_id);
    let sc: Value = client
        .put(
            &format!("/projects/{enc}/pipeline_schedules/{schedule_id}"),
            &Value::Object(body),
        )
        .await?;
    // One row, without render_schedules' "schedules on project: N" heading, which
    // read as the project's total.
    let table = render_schedules(project_id, std::slice::from_ref(&sc));
    let rows: Vec<&str> = table.lines().skip_while(|l| !l.starts_with('|')).collect();
    Ok(format!(
        "Schedule **{schedule_id}** on **{project_id}** updated ({}).\n\n{}",
        changed.join(", "),
        rows.join("\n")
    ))
}

/// Delete a pipeline schedule.
pub async fn delete_pipeline_schedule(
    client: &GitLabClient,
    project_id: &str,
    schedule_id: u64,
) -> Result<String> {
    let enc = urlencoding::encode(project_id);
    client
        .delete(&format!("/projects/{enc}/pipeline_schedules/{schedule_id}"))
        .await?;
    Ok(format!(
        "Schedule **{schedule_id}** deleted from **{project_id}**."
    ))
}

/// Create or update a variable on a pipeline schedule. The value is never echoed back.
pub async fn set_pipeline_schedule_variable(
    client: &GitLabClient,
    project_id: &str,
    schedule_id: u64,
    key: &str,
    value: &str,
    variable_type: &str,
) -> Result<String> {
    let enc = urlencoding::encode(project_id);
    let base = format!("/projects/{enc}/pipeline_schedules/{schedule_id}");
    let sc: Value = client.get(&base, &[]).await?;
    let exists = sc["variables"]
        .as_array()
        .is_some_and(|vars| vars.iter().any(|v| v["key"].as_str() == Some(key)));
    let body = serde_json::json!({
        "key": key,
        "value": value,
        "variable_type": if variable_type.is_empty() { "env_var" } else { variable_type },
    });
    let verb = if exists {
        let _: Value = client
            .put(
                &format!("{base}/variables/{}", urlencoding::encode(key)),
                &body,
            )
            .await?;
        "updated"
    } else {
        let _: Value = client.post(&format!("{base}/variables"), &body).await?;
        "created"
    };
    Ok(format!(
        "Variable `{key}` {verb} on schedule **{schedule_id}** ({project_id}). Value not shown."
    ))
}

/// Delete a variable from a pipeline schedule.
pub async fn delete_pipeline_schedule_variable(
    client: &GitLabClient,
    project_id: &str,
    schedule_id: u64,
    key: &str,
) -> Result<String> {
    let enc = urlencoding::encode(project_id);
    client
        .delete(&format!(
            "/projects/{enc}/pipeline_schedules/{schedule_id}/variables/{}",
            urlencoding::encode(key)
        ))
        .await?;
    Ok(format!(
        "Variable `{key}` deleted from schedule **{schedule_id}** ({project_id})."
    ))
}

/// Run a pipeline schedule immediately.
///
/// A schedule's first real proof is a run. Waiting an interval to discover that it was
/// misconfigured is the slowest possible feedback loop.
pub async fn play_pipeline_schedule(
    client: &GitLabClient,
    project_id: &str,
    schedule_id: u64,
) -> Result<String> {
    let enc = urlencoding::encode(project_id);
    let _: Value = client
        .post(
            &format!("/projects/{enc}/pipeline_schedules/{schedule_id}/play"),
            &serde_json::json!({}),
        )
        .await?;
    Ok(format!(
        "Schedule **{schedule_id}** on **{project_id}** was triggered.\n\n_GitLab enqueues this asynchronously — confirm with `list_pipelines` (source=schedule) rather than assuming it ran._"
    ))
}

/// Start a pipeline on `ref_name` with optional pipeline variables.
pub async fn create_pipeline(
    client: &GitLabClient,
    project_id: &str,
    ref_name: &str,
    variables: Option<&std::collections::BTreeMap<String, String>>,
) -> Result<String> {
    let vars = variables.cloned().unwrap_or_default();
    if let Some(bad) = vars.keys().find(|k| !valid_variable_key(k)) {
        return Err(Error::user_input(format!(
            "Invalid variable key `{bad}`: use letters, digits and underscores only."
        )));
    }
    let body = serde_json::json!({
        "ref": ref_name,
        "variables": vars
            .iter()
            .map(|(k, v)| serde_json::json!({"key": k, "value": v}))
            .collect::<Vec<_>>(),
    });
    let enc = urlencoding::encode(project_id);
    match client
        .post::<Value>(&format!("/projects/{enc}/pipeline"), &body)
        .await
    {
        Ok(p) => Ok(render_created_pipeline(project_id, &p, &vars)),
        Err(Error::GitLab { status, message }) if status.as_u16() == 400 => Err(Error::user_input(
            explain_refused_pipeline(ref_name, &message),
        )),
        Err(e) => Err(e),
    }
}
