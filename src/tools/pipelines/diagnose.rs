//! Why a job could not reach a server, and which runner can (ADR 095).
//!
//! Evidence is only what job logs show: a runner that has not tried a server is
//! "untested", never assumed to work.

use super::*;
use crate::tools::projects::{RunnerFacts, runner_facts, str_list, with_runner_details};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

const MAX_LOGS: usize = 40;

/// An Ansible result line: `changed: [host]`, `ok: [host -> delegate(address)]`,
/// `fatal: [host]: UNREACHABLE!`.
static RESULT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(ok|changed|fatal): \[([^\]\s]+)(?: -> ([^\]\s(]+)(?:\(([^)\s]+)\))?)?\](: UNREACHABLE!)?",
    )
    .expect("RESULT_RE is a valid regex")
});

static SSH_FAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"connect to host (\S+) port \d+: ([^"\\]+)"#)
        .expect("SSH_FAIL_RE is a valid regex")
});

static LOGIN_FAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"@([\w.-]+): Permission denied").expect("LOGIN_FAIL_RE is a valid regex")
});

static TASK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bTASK \[(.+)\] \*").expect("TASK_RE is a valid regex"));

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Contact {
    Reached,
    /// No connection at all: a network path or firewall matter.
    Blocked(String),
    /// Connected, login refused: a key matter, no runner change helps.
    Denied,
}

/// What one job log says about the servers it contacted.
#[derive(Debug, Default)]
pub(super) struct LogFacts {
    /// Server → last outcome in this log.
    pub contacts: BTreeMap<String, Contact>,
    /// Address → server name, where the log shows both.
    pub names: BTreeMap<String, String>,
    /// The Ansible task running at the first failed connection.
    pub step: Option<String>,
}

pub(super) fn read_contacts(log: &str) -> LogFacts {
    let mut f = LogFacts::default();
    let mut task = String::new();
    for line in log.lines() {
        if let Some(c) = TASK_RE.captures(line) {
            task = c[1].to_string();
            continue;
        }
        let ssh = SSH_FAIL_RE
            .captures(line)
            .map(|c| (c[1].to_string(), Contact::Blocked(c[2].trim().to_string())))
            .or_else(|| {
                LOGIN_FAIL_RE
                    .captures(line)
                    .map(|c| (c[1].to_string(), Contact::Denied))
            });
        let result = RESULT_RE.captures(line);
        let (host, contact) = match (result, ssh) {
            (Some(c), ssh) => {
                let delegate = c.get(3).map(|m| m.as_str());
                let host = delegate.unwrap_or(&c[2]).to_string();
                if let Some(addr) = c.get(4) {
                    f.names.insert(addr.as_str().to_string(), host.clone());
                }
                if c.get(5).is_some() {
                    let contact = match ssh {
                        Some((addr, contact)) => {
                            f.names.insert(addr, host.clone());
                            contact
                        }
                        None => Contact::Blocked("unreachable".into()),
                    };
                    (host, contact)
                } else if &c[1] == "changed"
                    || (&c[1] == "ok" && (delegate.is_some() || task == "Gathering Facts"))
                {
                    // A plain `ok` proves nothing: set_fact, assert and debug report
                    // it without ever opening a connection.
                    (host, Contact::Reached)
                } else {
                    continue;
                }
            }
            (None, Some(found)) => found,
            (None, None) => continue,
        };
        if matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1") {
            continue;
        }
        if contact != Contact::Reached && f.step.is_none() && !task.is_empty() {
            f.step = Some(task.clone());
        }
        f.contacts.insert(host, contact);
    }
    f
}

pub(super) struct Runner {
    pub id: u64,
    pub name: String,
    pub facts: RunnerFacts,
}

/// (runner id, server) → newest outcome.
pub(super) type Seen = BTreeMap<(u64, String), Contact>;

/// How well the logs support sending the job to runners with some set of tags.
#[derive(Debug, PartialEq)]
pub(super) enum Fit {
    /// Every such runner reached every server the job needs.
    Proven,
    /// At least one did, none failed, but something is untested.
    Likely(Vec<String>),
    No,
}

/// `full_list`: a successful run of this job was read, so its servers are all known.
/// Without one, servers after the first blocked one are unknown.
pub(super) fn judge(
    tags: &[String],
    runners: &[Runner],
    hosts: &BTreeSet<String>,
    seen: &Seen,
    full_list: bool,
) -> Fit {
    let with_tags: Vec<&Runner> = runners
        .iter()
        .filter(|r| r.facts.online)
        .filter(|r| match tags {
            [] => r.facts.run_untagged == Some(true),
            _ => tags.iter().all(|t| r.facts.tags.contains(t)),
        })
        .collect();
    let mut gaps = Vec::new();
    let mut one_complete = false;
    for r in &with_tags {
        let mut complete = true;
        for h in hosts {
            match seen.get(&(r.id, h.clone())) {
                Some(Contact::Reached) => {}
                Some(_) => return Fit::No,
                None => {
                    complete = false;
                    gaps.push(format!("`{}` has not tried `{h}`", r.name));
                }
            }
        }
        one_complete |= complete;
    }
    if hosts.is_empty() || !one_complete {
        return Fit::No;
    }
    if !full_list {
        gaps.push(
            "no successful run of this job was found, so it may need servers not listed here"
                .into(),
        );
    }
    if runners
        .iter()
        .any(|r| r.facts.online && r.facts.run_untagged.is_none())
    {
        gaps.push("some runners' tags are not visible to this token".into());
    }
    if gaps.is_empty() {
        Fit::Proven
    } else {
        Fit::Likely(gaps)
    }
}

/// The best single tag: proven before likely, fewest gaps, then most runners.
pub(super) fn best_tag(
    runners: &[Runner],
    hosts: &BTreeSet<String>,
    seen: &Seen,
    full_list: bool,
) -> Option<(String, Fit)> {
    let tags: BTreeSet<&String> = runners.iter().flat_map(|r| &r.facts.tags).collect();
    tags.into_iter()
        .filter_map(|t| {
            let fit = judge(std::slice::from_ref(t), runners, hosts, seen, full_list);
            let gaps = match &fit {
                Fit::Proven => 0,
                Fit::Likely(g) => g.len(),
                Fit::No => return None,
            };
            let count = runners
                .iter()
                .filter(|r| r.facts.online && r.facts.tags.contains(t))
                .count();
            Some(((gaps, std::cmp::Reverse(count)), (t.clone(), fit)))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, best)| best)
}

#[derive(Debug, PartialEq)]
pub(super) enum Verdict {
    /// No failed connection in this log.
    NotNetwork,
    LoginRefused(String),
    /// A newer run of the same job already has other tags.
    Superseded(u64, Vec<String>),
    /// The current tags are fine now: access was opened since.
    Retry,
    Pin(String, Fit),
    NoRunner,
}

pub(super) struct Diagnosis {
    pub job: Value,
    pub log: String,
    pub facts: LogFacts,
    pub hosts: BTreeSet<String>,
    pub runners: Vec<Runner>,
    pub seen: Seen,
    pub logs_read: usize,
    pub verdict: Verdict,
}

/// A job's log without colour codes and with credentials redacted. The endpoint
/// returns plain text, not JSON.
pub(super) async fn job_trace(client: &GitLabClient, project: &str, job_id: u64) -> Result<String> {
    let text = client
        .get_text(&format!("/projects/{project}/jobs/{job_id}/trace"), &[])
        .await?;
    Ok(redact_log(&strip_ansi(&text)))
}

async fn diagnose(client: &GitLabClient, project_id: &str, job_id: u64) -> Result<Diagnosis> {
    let enc = urlencoding::encode(project_id);
    let job: Value = client
        .get(&format!("/projects/{enc}/jobs/{job_id}"), &[])
        .await?;
    let status = job["status"].as_str().unwrap_or("?");
    if status != "failed" {
        return Err(Error::user_input(format!(
            "Job {job_id} is `{status}`, not failed: nothing to diagnose."
        )));
    }
    let log = job_trace(client, &enc, job_id).await?;
    let mut d = Diagnosis {
        facts: read_contacts(&log),
        job,
        log,
        hosts: BTreeSet::new(),
        runners: Vec::new(),
        seen: Seen::new(),
        logs_read: 1,
        verdict: Verdict::NotNetwork,
    };
    if !d
        .facts
        .contacts
        .values()
        .any(|c| matches!(c, Contact::Blocked(_)))
    {
        if let Some((h, _)) = d
            .facts
            .contacts
            .iter()
            .find(|(_, c)| **c == Contact::Denied)
        {
            d.verdict = Verdict::LoginRefused(h.clone());
        }
        return Ok(d);
    }

    let jobs_path = format!("/projects/{enc}/jobs");
    let runners_path = format!("/projects/{enc}/runners");
    let (jobs, runners) = futures::join!(
        client.get_all_pages::<Value>(&jobs_path, &[], 3),
        client.get::<Vec<Value>>(&runners_path, &[("per_page", "100")]),
    );
    let mut jobs = jobs.or_default_logged();
    if let Ok(raw) = runners {
        let raw = with_runner_details(client, raw).await;
        d.runners = raw
            .iter()
            .zip(runner_facts(&raw))
            .map(|(r, facts)| Runner {
                id: r["id"].as_u64().unwrap_or(0),
                name: r["description"].as_str().unwrap_or("?").to_string(),
                facts,
            })
            .collect();
    }

    jobs.retain(|j| j["id"].as_u64() != Some(job_id));
    jobs.push(d.job.clone());
    jobs.sort_by_key(|j| std::cmp::Reverse(j["id"].as_u64()));
    let same_job = |j: &Value| j["name"] == d.job["name"];
    // The newest run of each job per runner and outcome is enough evidence. Runs of
    // the same job come first: they show every server it needs.
    let mut kept = BTreeSet::new();
    let mut picked: Vec<&Value> = jobs
        .iter()
        .filter(|j| matches!(j["status"].as_str(), Some("success" | "failed")))
        .filter(|j| {
            j["runner"]["id"]
                .as_u64()
                .is_some_and(|r| kept.insert((r, j["name"].to_string(), j["status"].to_string())))
        })
        .collect();
    picked.sort_by_key(|j| !same_job(j));
    picked.truncate(MAX_LOGS);

    let mut read: Vec<(&Value, LogFacts)> = Vec::new();
    for chunk in picked.chunks(ANALYZE_CONCURRENCY) {
        let logs = futures::future::join_all(
            chunk
                .iter()
                .map(|j| job_trace(client, &enc, j["id"].as_u64().unwrap_or(0))),
        )
        .await;
        for (j, log) in chunk.iter().zip(logs) {
            if let Ok(log) = log {
                read.push((j, read_contacts(&log)));
            }
        }
    }
    d.logs_read = read.len();
    for (_, f) in &read {
        d.facts.names.extend(f.names.clone());
    }
    let canonical = |h: &String| d.facts.names.get(h).unwrap_or(h).clone();
    // Oldest first, so the newest outcome is the one that stays.
    read.sort_by_key(|(j, _)| j["id"].as_u64());
    let mut full_list = false;
    let mut hosts: BTreeSet<String> = d.facts.contacts.keys().map(canonical).collect();
    for (j, f) in &read {
        let runner = j["runner"]["id"].as_u64().unwrap_or(0);
        for (h, c) in &f.contacts {
            d.seen.insert((runner, canonical(h)), c.clone());
        }
        if same_job(j) {
            hosts.extend(f.contacts.keys().map(canonical));
            full_list |= j["status"].as_str() == Some("success") && !f.contacts.is_empty();
        }
    }
    d.hosts = hosts;

    let tags = str_list(&d.job["tag_list"]);
    let as_set = |t: &[String]| t.iter().cloned().collect::<BTreeSet<_>>();
    let newest = jobs
        .iter()
        .find(|j| same_job(j) && j["ref"] == d.job["ref"])
        .map(|j| (j["id"].as_u64().unwrap_or(0), str_list(&j["tag_list"])));
    d.verdict = match newest {
        Some((id, new)) if as_set(&new) != as_set(&tags) => Verdict::Superseded(id, new),
        _ if judge(&tags, &d.runners, &d.hosts, &d.seen, full_list) != Fit::No => Verdict::Retry,
        _ => match best_tag(&d.runners, &d.hosts, &d.seen, full_list) {
            Some((tag, fit)) => Verdict::Pin(tag, fit),
            None => Verdict::NoRunner,
        },
    };
    Ok(d)
}

/// Explain a failed job: what it could not reach, and what would fix it.
pub async fn diagnose_job(client: &GitLabClient, project_id: &str, job_id: u64) -> Result<String> {
    Ok(render_diagnosis(
        &diagnose(client, project_id, job_id).await?,
    ))
}

fn tag_text(tags: &[String]) -> String {
    if tags.is_empty() {
        "no tags".into()
    } else {
        format!("`{}`", tags.join("`, `"))
    }
}

pub(super) fn render_diagnosis(d: &Diagnosis) -> String {
    let name = d.job["name"].as_str().unwrap_or("?");
    let tags = str_list(&d.job["tag_list"]);
    let mut out = vec![
        format!("## Job #{}: {name}", d.job["id"]),
        format!(
            "**Runner:** {} | **Tags:** {}",
            d.job["runner"]["description"].as_str().unwrap_or("?"),
            tag_text(&tags)
        ),
    ];
    let address = |h: &str| {
        let found = d.facts.names.iter().find(|(a, n)| *n == h && *a != h);
        found.map_or(format!("`{h}`"), |(a, _)| format!("`{h}` ({a})"))
    };
    for (h, c) in &d.facts.contacts {
        if let Contact::Blocked(why) = c {
            let h = d.facts.names.get(h).unwrap_or(h);
            out.push(format!("**Could not connect to:** {} — {why}", address(h)));
        }
    }
    if let Some(step) = &d.facts.step {
        out.push(format!("**At step:** {step}"));
    }
    out.push(String::new());

    if !d.hosts.is_empty() {
        // Runners the job could land on today, plus any with evidence.
        let rows: Vec<&Runner> = d
            .runners
            .iter()
            .filter(|r| {
                d.hosts
                    .iter()
                    .any(|h| d.seen.contains_key(&(r.id, h.clone())))
                    || (r.facts.online
                        && !tags.is_empty()
                        && tags.iter().all(|t| r.facts.tags.contains(t)))
            })
            .collect();
        if !rows.is_empty() {
            let hosts: Vec<String> = d.hosts.iter().map(|h| address(h)).collect();
            out.push(format!("| Runner | Tags | {} |", hosts.join(" | ")));
            out.push(format!("|---|---|{}", "---|".repeat(hosts.len())));
            for r in rows {
                let cells: Vec<&str> = d
                    .hosts
                    .iter()
                    .map(|h| match d.seen.get(&(r.id, h.clone())) {
                        Some(Contact::Reached) => "✅ reached",
                        Some(Contact::Blocked(_)) => "❌ blocked",
                        Some(Contact::Denied) => "🔑 login refused",
                        None => "❔ untested",
                    })
                    .collect();
                out.push(format!(
                    "| {}{} | {} | {} |",
                    r.name,
                    if r.facts.online { "" } else { " (offline)" },
                    r.facts.tags.join(", "),
                    cells.join(" | ")
                ));
            }
            out.push(format!(
                "_Newest result per runner, from {} job logs of this project._\n",
                d.logs_read
            ));
        }
    }

    out.push(match &d.verdict {
        Verdict::NotNetwork => {
            let reason = d.job["failure_reason"].as_str().unwrap_or("");
            let sig = error_signature(&d.log).unwrap_or_else(|| "(no error line found)".into());
            let class = failure_class(&sig, reason, &d.log);
            format!(
                "**Not a connection problem.** Class: {class}. First error: `{sig}`. Read more with `get_job_log`."
            )
        }
        Verdict::LoginRefused(h) => format!(
            "**The server answered but refused the login:** {}. This is a key or account problem; changing the runner will not help.",
            address(h)
        ),
        Verdict::Superseded(id, new) => format!(
            "**Already changed:** the newest run of this job (job {id}) uses {}. Use that pipeline: a retry of this job keeps its old tags.",
            tag_text(new)
        ),
        Verdict::Retry => {
            "**Retry the job.** By the newest logs, no runner it can land on is blocked any more, and at least one reached every known server."
                .into()
        }
        Verdict::Pin(tag, fit) => {
            let mut s = match fit {
                Fit::Likely(gaps) => format!(
                    "**Likely fix, not fully proven: tag `{tag}`.** A runner with it reached every known server and none failed, but:\n{}",
                    gaps.iter().map(|g| format!("- {g}")).collect::<Vec<_>>().join("\n")
                ),
                _ => format!(
                    "**Proven fix: tag `{tag}`.** Every online runner with it reached every server this job needs."
                ),
            };
            let _ = write!(
                s,
                "\n\n```yaml\n{name}:\n  tags:\n    - {tag}\n```\n`fix_job_runner` opens this as a merge request. Start a new pipeline after the merge: a retry keeps the old tags. Other jobs that connect to these servers, such as a rollback, need the same tag."
            );
            s
        }
        Verdict::NoRunner if d.runners.is_empty() => {
            "**No fix can be recommended:** the runner list is not readable (needs Maintainer on the project)."
                .into()
        }
        Verdict::NoRunner => {
            let mut lines =
                vec!["**No runner is known to reach every server this job needs.**".to_string()];
            for h in &d.hosts {
                let by = |want: fn(&Contact) -> bool| -> Vec<&str> {
                    d.runners
                        .iter()
                        .filter(|r| r.facts.online)
                        .filter(|r| d.seen.get(&(r.id, h.clone())).is_some_and(want))
                        .map(|r| r.name.as_str())
                        .collect()
                };
                let blocked = by(|c| matches!(c, Contact::Blocked(_)));
                if !blocked.is_empty() {
                    lines.push(format!(
                        "- Allow SSH to {} from: {}",
                        address(h),
                        blocked.join(", ")
                    ));
                }
            }
            lines.push(
                "Or run the job once on an untested runner above: an unknown may turn out to work."
                    .into(),
            );
            lines.join("\n")
        }
    });
    out.join("\n")
}

/// Set a job's own `tags:` in a CI file, changing nothing else. `None` when the job is
/// not a plain top-level block here (it comes from an include, or is written inline).
pub(super) fn set_job_tag(yaml: &str, job: &str, tag: &str) -> Option<String> {
    let lines: Vec<&str> = yaml.lines().collect();
    let is_header = |l: &str| {
        let l = l.split(" #").next().unwrap_or("").trim_end();
        [
            format!("{job}:"),
            format!("\"{job}\":"),
            format!("'{job}':"),
        ]
        .iter()
        .any(|h| h == l)
    };
    let mut headers = lines.iter().enumerate().filter(|(_, l)| is_header(l));
    let start = headers.next()?.0;
    if headers.next().is_some() {
        return None; // A duplicated key: which one wins is not ours to guess.
    }
    let depth = |l: &str| l.len() - l.trim_start().len();
    let blank = |l: &str| l.trim().is_empty() || l.trim_start().starts_with('#');
    let end = (start + 1..lines.len())
        .find(|&i| !blank(lines[i]) && depth(lines[i]) == 0)
        .unwrap_or(lines.len());
    let first = (start + 1..end).find(|&i| !blank(lines[i]))?;
    let pad = depth(lines[first]);
    let indent = " ".repeat(pad);
    let block = [format!("{indent}tags:"), format!("{indent}{indent}- {tag}")];

    let old =
        (first..end).find(|&i| depth(lines[i]) == pad && lines[i].trim().starts_with("tags:"));
    let (from, to) = match old {
        // The old list ends at the next key; `- item` may sit at the key's own depth.
        Some(t) => {
            let mut to = t + 1;
            for (i, l) in lines.iter().enumerate().take(end).skip(t + 1) {
                if blank(l) {
                    continue;
                }
                if depth(l) > pad || (depth(l) == pad && l.trim_start().starts_with("- ")) {
                    to = i + 1;
                } else {
                    break;
                }
            }
            (t, to)
        }
        None => (start + 1, start + 1),
    };
    let mut out: Vec<String> = lines[..from].iter().map(|l| l.to_string()).collect();
    out.extend(block);
    out.extend(lines[to..].iter().map(|l| l.to_string()));
    let mut text = out.join("\n");
    if yaml.ends_with('\n') {
        text.push('\n');
    }
    Some(text)
}

/// Open a merge request that pins the job to the tag its logs support. Never merges.
///
/// The diagnosis is redone here rather than taken from the caller, so the tag always
/// comes from evidence.
pub async fn fix_job_runner(
    client: &GitLabClient,
    project_id: &str,
    job_id: u64,
    allow_untested: bool,
) -> Result<String> {
    const CI_FILE: &str = ".gitlab-ci.yml";
    let d = diagnose(client, project_id, job_id).await?;
    let report = render_diagnosis(&d);
    let refuse = |why: &str| Ok(format!("**Nothing changed:** {why}\n\n{report}"));
    let (tag, gaps) = match &d.verdict {
        Verdict::Pin(tag, Fit::Likely(gaps)) if allow_untested => (tag, gaps.as_slice()),
        Verdict::Pin(tag, Fit::Proven) => (tag, &[][..]),
        Verdict::Pin(..) => {
            return refuse(
                "the fix is likely but not proven. Set allow_untested: true to open the merge request anyway.",
            );
        }
        _ => return refuse("the logs do not support a runner change."),
    };
    let name = d.job["name"].as_str().unwrap_or("");
    let base = d.job["ref"].as_str().unwrap_or("");
    if base.is_empty() || base.starts_with("refs/") || d.job["tag"].as_bool() == Some(true) {
        return refuse("the job did not run on a branch, so there is no branch to fix.");
    }
    let Some(yaml) = crate::tools::commits::get_file_raw(client, project_id, CI_FILE, base).await
    else {
        return refuse("`.gitlab-ci.yml` could not be read on the job's branch.");
    };
    let Some(fixed) = set_job_tag(&yaml, name, tag) else {
        return refuse(
            "the job is not a plain block in `.gitlab-ci.yml` (it may come from an include). Add the tag where it is defined.",
        );
    };
    if fixed == yaml {
        return refuse("the branch already has this tag. Start a new pipeline.");
    }
    let mut message = format!(
        "Pin {name} to runners tagged {tag}\n\nJob {job_id} ran on a runner that cannot connect to a server it needs. Job logs show runners tagged {tag} can."
    );
    if !gaps.is_empty() {
        let _ = write!(message, "\n\nNot proven yet:");
        for g in gaps {
            let _ = write!(message, "\n- {g}");
        }
    }
    let done = crate::tools::repository::commit_files(
        client,
        project_id,
        &format!("fix/runner-tag-job-{job_id}"),
        &message,
        &[(CI_FILE.to_string(), Some(fixed), false)],
        base,
        true,
    )
    .await?;
    Ok(format!(
        "{done}\n\n_Not merged. After the merge, start a new pipeline: a retry keeps the old tags._\n\n{report}"
    ))
}
