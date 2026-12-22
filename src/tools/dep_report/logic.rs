//! dep_report: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

pub(super) fn severity_from_label(label: &str) -> VulnSeverity {
    match label {
        "CRITICAL" => VulnSeverity::Critical,
        "HIGH" => VulnSeverity::High,
        "MEDIUM" => VulnSeverity::Medium,
        "LOW" => VulnSeverity::Low,
        _ => VulnSeverity::Unrated,
    }
}

/// Explode package findings into per-repository items for this run.
pub(crate) fn items_from(findings: &[PackageFinding], today: &str) -> Vec<Item> {
    let mut items = Vec::new();
    for f in findings {
        let repos: BTreeSet<&str> = f
            .locations
            .iter()
            .map(|l| l.split_once(':').map_or(l.as_str(), |(r, _)| r))
            .collect();
        let advisories: Vec<String> = f
            .advisories
            .iter()
            .map(|a| a.cve.clone().unwrap_or_else(|| a.id.clone()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let fix = upgrade_target(&f.dep.version, &f.advisories).label();
        for repo in repos {
            items.push(Item {
                repo: repo.to_string(),
                ecosystem: f.dep.ecosystem.osv_name().to_string(),
                package: f.dep.name.clone(),
                version: f.dep.version.clone(),
                severity: f.severity().label().to_string(),
                advisories: advisories.clone(),
                runtime: f.runtime_repos.contains(repo),
                build: !f.runtime_repos.contains(repo) && f.build_repos.contains(repo),
                fix: fix.clone(),
                first_seen: today.to_string(),
            });
        }
    }
    items.sort_by(|a, b| {
        (a.sev(), !a.runtime, &a.repo, &a.package).cmp(&(b.sev(), !b.runtime, &b.repo, &b.package))
    });
    items
}

/// End-of-life findings as items: the same diff, ranking and age tracking apply.
/// An item is keyed by repo + product + version, so upgrading a base image reads as
/// "fixed" and a newly declared EOL version as "new".
pub(crate) fn items_from_infra(
    infra: &[super::super::infra::InfraFinding],
    today: &str,
) -> Vec<Item> {
    infra
        .iter()
        .map(|f| Item {
            repo: f.repo.clone(),
            ecosystem: "end of life".into(),
            package: f.product.clone(),
            version: f.version.clone(),
            severity: f.verdict.severity.to_string(),
            advisories: vec![f.verdict.note.clone()],
            runtime: true,
            build: false,
            fix: f.verdict.fix.clone(),
            first_seen: today.to_string(),
        })
        .collect()
}

pub(crate) fn items_from_unmasked_variables<'a>(
    scans: impl IntoIterator<Item = &'a super::super::dependencies::RepoScan>,
    today: &str,
) -> Vec<Item> {
    use super::super::security::VarKind;
    let mut out: Vec<Item> = Vec::new();
    for s in scans {
        for h in s.variables.iter().flatten() {
            let package = format!("CI/CD variable · {} (scope {})", h.key, h.scope);
            if out.iter().any(|i| i.repo == s.path && i.package == package) {
                continue;
            }
            out.push(Item {
                repo: s.path.clone(),
                ecosystem: CI_VARIABLE.into(),
                package,
                version: "unmasked".into(),
                severity: if h.high() { "HIGH" } else { "MEDIUM" }.into(),
                advisories: vec!["secret CI/CD variable not masked".into()],
                runtime: true,
                build: false,
                fix: match h.kind {
                    VarKind::KeyMaterial => "set variable_type=file",
                    VarKind::Json => {
                        "cannot be masked: protect and scope it, robot credential inside"
                    }
                    VarKind::Secret => "mask it (and protect it)",
                }
                .into(),
                first_seen: today.to_string(),
            });
        }
    }
    out
}

/// Group unmasked variables by value within this run, key material first, then the
/// most copied. Without a readable value (fingerprint 0) nothing is merged.
pub(crate) fn variable_groups<'a>(
    scans: impl IntoIterator<Item = &'a super::super::dependencies::RepoScan>,
) -> Vec<VarGroup> {
    use super::super::security::VarKind;
    let mut groups: Vec<(Option<u64>, VarGroup)> = Vec::new();
    for s in scans {
        for h in s.variables.iter().flatten() {
            let id = (h.fingerprint != 0).then_some(h.fingerprint);
            let i = match groups.iter().position(|(f, _)| id.is_some() && *f == id) {
                Some(i) => i,
                None => {
                    groups.push((
                        id,
                        VarGroup {
                            keys: Vec::new(),
                            places: Vec::new(),
                            kind: h.kind,
                        },
                    ));
                    groups.len() - 1
                }
            };
            let g = &mut groups[i].1;
            if !g.keys.contains(&h.key) {
                g.keys.push(h.key.clone());
            }
            g.places
                .push((s.path.clone(), h.scope.clone(), h.protected));
            if h.kind == VarKind::KeyMaterial {
                g.kind = VarKind::KeyMaterial;
            }
        }
    }
    let mut out: Vec<VarGroup> = groups
        .into_iter()
        .map(|(_, mut g)| {
            g.keys.sort();
            g.places.sort();
            g.places.dedup();
            g
        })
        .collect();
    out.sort_by(|a, b| {
        (
            a.kind != VarKind::KeyMaterial,
            std::cmp::Reverse(a.places.len()),
            &a.keys,
        )
            .cmp(&(
                b.kind != VarKind::KeyMaterial,
                std::cmp::Reverse(b.places.len()),
                &b.keys,
            ))
    });
    out
}

pub(crate) fn items_from_ci_exposure(
    scans: &[super::super::dependencies::RepoScan],
    today: &str,
) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for s in scans {
        for h in &s.ci_exposure {
            let key = if h.key == "-" {
                h.kind.describe()
            } else {
                h.key.clone()
            };
            let package = format!("{} · {key}", h.path);
            let version = if h.commented {
                "commented out"
            } else {
                "active"
            }
            .to_string();
            if out
                .iter()
                .any(|i| i.repo == s.path && i.package == package && i.version == version)
            {
                continue;
            }
            out.push(Item {
                repo: s.path.clone(),
                ecosystem: CI_LITERAL.into(),
                package,
                version,
                severity: if h.high() { "HIGH" } else { "MEDIUM" }.into(),
                advisories: vec!["credential written into a CI file".into()],
                runtime: true,
                build: false,
                fix: format!(
                    "line {}: rotate it, then use a masked, protected CI variable",
                    h.line
                ),
                first_seen: today.to_string(),
            });
        }
    }
    out
}

/// Diff this run against the previous snapshot. The previous snapshot only counts
/// when it is the same schema and scope; otherwise this run is a baseline.
pub(crate) fn diff(
    previous: Option<&Snapshot>,
    mut current: Vec<Item>,
    scope: &str,
    scanned: &BTreeSet<String>,
) -> Diff {
    let prev = previous.filter(|p| p.schema == SNAPSHOT_SCHEMA && p.scope == scope);
    let Some(prev) = prev else {
        return Diff {
            baseline: true,
            open: current,
            ..Default::default()
        };
    };
    let before: BTreeMap<_, &Item> = prev.items.iter().map(|i| (i.key(), i)).collect();
    let mut d = Diff {
        previous_date: Some(prev.date.clone()),
        ..Default::default()
    };
    for item in &mut current {
        match before.get(&item.key()).copied() {
            None => d.new.push(item.clone()),
            Some(old) => {
                item.first_seen = old.first_seen.clone();
                let added: Vec<String> = item
                    .advisories
                    .iter()
                    .filter(|a| !old.advisories.contains(a))
                    .cloned()
                    .collect();
                if !added.is_empty() {
                    d.new_advisories.push((item.clone(), added));
                }
            }
        }
    }
    let now: BTreeSet<_> = current.iter().map(Item::key).collect();
    for old in &prev.items {
        if now.contains(&old.key()) {
            continue;
        }
        if scanned.contains(&old.repo) {
            let still = current
                .iter()
                .find(|c| {
                    c.repo == old.repo && c.ecosystem == old.ecosystem && c.package == old.package
                })
                .map(|c| c.version.clone());
            d.fixed.push((old.clone(), still));
        } else {
            d.carried.push(old.clone());
        }
    }
    current.extend(d.carried.iter().cloned());
    d.open = current;
    d
}

/// Repositories whose path marks them as tests, scripts or templates: real findings,
/// but nothing there serves users, so they rank below services.
pub(crate) fn is_tooling_repo(repo: &str) -> bool {
    repo.split('/').any(|seg| {
        let s = seg.to_ascii_lowercase();
        s == "qa"
            || s.contains("test")
            || s.contains("script")
            || s.contains("template")
            || s.contains("boilerplate")
            || s.contains("example")
            || s.contains("demo")
            || s.contains("sandbox")
    })
}

pub(super) fn weight(s: VulnSeverity) -> f64 {
    match s {
        VulnSeverity::Critical => 10.0,
        VulnSeverity::High => 4.0,
        VulnSeverity::Medium => 1.0,
        VulnSeverity::Low => 0.25,
        VulnSeverity::Unrated => 0.5,
    }
}

/// Rank repositories by exposure: runtime findings weighted by severity, dev-only
/// findings at a quarter, tooling repositories at 30%. Transparent on purpose — the
/// email states the rule.
pub(crate) fn rank_repos(open: &[Item]) -> Vec<RepoRank<'_>> {
    let mut by_repo: BTreeMap<&str, Vec<&Item>> = BTreeMap::new();
    for i in open {
        by_repo.entry(i.repo.as_str()).or_default().push(i);
    }
    let mut ranks: Vec<RepoRank> = by_repo
        .into_iter()
        .map(|(repo, mut items)| {
            let tooling = is_tooling_repo(repo);
            let raw: f64 = items
                .iter()
                .map(|i| weight(i.sev()) * if i.runtime { 1.0 } else { 0.25 })
                .sum();
            items.sort_by(|a, b| {
                (a.sev(), !a.runtime, &a.package).cmp(&(b.sev(), !b.runtime, &b.package))
            });
            RepoRank {
                repo,
                tooling,
                score: if tooling { raw * 0.3 } else { raw },
                items,
            }
        })
        .collect();
    ranks.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.repo.cmp(b.repo)));
    ranks
}

pub(super) fn is_urgent(i: &Item) -> bool {
    i.runtime && i.sev() <= VulnSeverity::High
}

/// The subject line: the change first, then the standing total.
pub(crate) fn subject(scope_name: &str, d: &Diff) -> String {
    let urgent_open = d.open.iter().filter(|i| is_urgent(i)).count();
    let change = match d.urgent_new() {
        None => "baseline".to_string(),
        Some(0) => "nothing new critical/high".to_string(),
        Some(n) => format!("{n} new critical/high"),
    };
    let fixed = if d.fixed.is_empty() {
        String::new()
    } else {
        format!(" · {} fixed", d.fixed.len())
    };
    format!(
        "Dependency CVEs — {scope_name}: {change} · {urgent_open} open runtime critical/high{fixed}"
    )
}

/// New live CI credentials; `None` on a baseline run. A newly disclosed advisory
/// does not apply to a literal, so only new items count.
pub(super) fn ci_new_live(d: &Diff) -> Option<usize> {
    (!d.baseline).then(|| d.new.iter().filter(|i| is_urgent(i)).count())
}

/// Subject of the CI-literal email. Same three forms as the dependency subject
/// ("baseline", "N new live", "nothing new live"), so a mid-week gate can read it.
pub(crate) fn ci_subject(
    scope_name: &str,
    d: &Diff,
    live_distinct: usize,
    unmasked: usize,
) -> String {
    let change = match ci_new_live(d) {
        None => "baseline".to_string(),
        Some(0) => "nothing new live".to_string(),
        Some(n) => format!("{n} new live"),
    };
    let removed = if d.fixed.is_empty() {
        String::new()
    } else {
        format!(" · {} removed", d.fixed.len())
    };
    let vars = if unmasked > 0 {
        format!(" · {unmasked} unmasked variables")
    } else {
        String::new()
    };
    format!("CI credentials — {scope_name}: {change} · {live_distinct} live{vars}{removed}")
}

/// Whole weeks between two YYYY-MM-DD dates.
pub(super) fn weeks_between(from: &str, to: &str) -> Option<i64> {
    let a = NaiveDate::parse_from_str(from, "%Y-%m-%d").ok()?;
    let b = NaiveDate::parse_from_str(to, "%Y-%m-%d").ok()?;
    Some((b - a).num_days() / 7)
}

pub(super) fn badge(sev: &str) -> String {
    let color = SEV_COLORS
        .iter()
        .find(|(s, _)| *s == sev)
        .map_or("#6b7280", |(_, c)| c);
    format!(
        r#"<span style="display:inline-block;padding:1px 6px;border-radius:4px;background-color:{color};color:#fff;font-size:11px;font-weight:600;letter-spacing:.02em">{}</span>"#,
        esc(sev)
    )
}

pub(super) fn short_repo(repo: &str, scope_group: &str) -> String {
    repo.strip_prefix(scope_group)
        .map(|r| r.trim_start_matches('/'))
        .filter(|r| !r.is_empty())
        .unwrap_or(repo)
        .to_string()
}

pub(super) fn advisories_text(ids: &[String], limit: usize) -> String {
    if ids.len() > limit {
        format!("{} +{} more", ids[..limit].join(", "), ids.len() - limit)
    } else {
        ids.join(", ")
    }
}

pub(super) fn package_cell(i: &Item) -> String {
    format!(
        r#"<b>{}</b>@{} <span style="{MUTED}">{}{}</span>"#,
        esc(&i.package),
        esc(&i.version),
        esc(&i.ecosystem),
        match (i.runtime, i.build) {
            (true, _) => "",
            (false, true) => " · build",
            (false, false) => " · dev",
        }
    )
}

pub(super) fn kpi(label: &str, value: String, color: &str, note: &str) -> String {
    format!(
        r#"<td style="padding:10px 12px;border:1px solid #e5e7eb;border-radius:6px;width:25%"><div style="{MUTED}">{label}</div><div style="font-size:24px;font-weight:700;color:{color}">{value}</div><div style="{MUTED}">{note}</div></td>"#
    )
}

pub(super) fn list_short(names: &[String], group: &str, limit: usize) -> String {
    let set: BTreeSet<String> = names.iter().map(|n| short_repo(n, group)).collect();
    let v: Vec<String> = set.into_iter().collect();
    let shown: Vec<String> = v.iter().take(limit).map(|n| esc(n)).collect();
    if v.len() > limit {
        format!("{} and {} more", shown.join(", "), v.len() - limit)
    } else {
        shown.join(", ")
    }
}

/// Owning group of a repository: its namespace without the repo name, relative to the
/// report scope (`acme/web/shop` → `acme/web`). A repo directly in the scope is `(top)`.
pub(super) fn owner_group(repo: &str, scope_group: &str) -> String {
    match short_repo(repo, scope_group).rsplit_once('/') {
        Some((ns, _)) => ns.to_string(),
        None => "(top)".to_string(),
    }
}

/// The owning group of a row whose places may span groups.
fn row_group<'a>(repos: impl Iterator<Item = &'a str>, g: &str) -> String {
    let set: BTreeSet<String> = repos.map(|r| owner_group(r, g)).collect();
    if set.len() == 1 {
        set.into_iter().next().unwrap_or_default()
    } else {
        "several groups".to_string()
    }
}

/// Table rows under a heading row per owning group, so each team finds its own.
/// Groups keep the order of their first row (the table's severity order); rows keep
/// theirs within a group.
fn grouped_rows(rows: Vec<(String, String)>) -> String {
    let mut order: Vec<String> = Vec::new();
    for (grp, _) in &rows {
        if !order.contains(grp) {
            order.push(grp.clone());
        }
    }
    let mut h = String::new();
    for grp in &order {
        let mine: Vec<&String> = rows
            .iter()
            .filter(|(g, _)| g == grp)
            .map(|(_, r)| r)
            .collect();
        h.push_str(&format!(
            r#"<tr><td colspan="3" style="{TD};background:#f9fafb;font-weight:600">{} <span style="{MUTED}">· {}</span></td></tr>"#,
            esc(grp),
            mine.len()
        ));
        for r in mine {
            h.push_str(r);
        }
    }
    h
}

/// Credentials written into CI files, one row per value: a value copied into several
/// files is one rotation. Names and places only; values never reach the report.
pub(super) fn ci_credentials_section(
    creds: &[super::super::ci_exposure::Credential],
    g: &str,
) -> String {
    const SHOWN: usize = 15;
    let live = creds.iter().filter(|c| c.live).count();
    let places: usize = creds.iter().map(|c| c.places.len()).sum();
    let mut h = format!(
        r#"<h2 style="{H2}">Credentials written into CI files</h2><div style="{MUTED};margin-bottom:8px">{} distinct credentials in {places} places, {live} of them live. A value copied into several files is one credential: rotate it once at its service, then replace every copy with a masked, protected CI variable. Deleting the line does not retire it — git history keeps it until it is rotated. Values are never read into this report.</div><table style="width:100%;border-collapse:collapse"><tr><th style="{TH}">State</th><th style="{TH}">Name</th><th style="{TH}">Written in</th></tr>"#,
        creds.len()
    );
    let mut rows: Vec<(String, String)> = Vec::new();
    for c in creds.iter().take(SHOWN) {
        let state = if c.live {
            badge("HIGH")
        } else {
            badge("MEDIUM")
        };
        let repos: BTreeSet<&str> = c.places.iter().map(|p| p.0.as_str()).collect();
        let mut where_: Vec<String> = c
            .places
            .iter()
            .take(6)
            .map(|(repo, path, line, commented)| {
                format!(
                    "{} · {}:{line}{}",
                    esc(&short_repo(repo, g)),
                    esc(path),
                    if *commented { " (commented out)" } else { "" }
                )
            })
            .collect();
        if c.places.len() > 6 {
            where_.push(format!("and {} more", c.places.len() - 6));
        }
        let copies = if c.places.len() > 1 {
            format!(
                r#"<div style="{MUTED}">same value in {} places across {} repos — one rotation</div>"#,
                c.places.len(),
                repos.len()
            )
        } else {
            String::new()
        };
        let evidence = c
            .evidence
            .note()
            .map(|n| format!(r#"<div style="{MUTED}">{}</div>"#, esc(&n)))
            .unwrap_or_default();
        rows.push((
            row_group(c.places.iter().map(|p| p.0.as_str()), g),
            format!(
                r#"<tr><td style="{TD};width:80px">{state}</td><td style="{TD}">{}{copies}{evidence}</td><td style="{TD}">{}</td></tr>"#,
                esc(&c.keys.join(", ")),
                where_.join("<br>")
            ),
        ));
    }
    h.push_str(&grouped_rows(rows));
    h.push_str("</table>");
    if creds.len() > SHOWN {
        h.push_str(&format!(
            r#"<div style="{MUTED};margin-top:4px">{} more distinct credentials; every location is in the attached list.</div>"#,
            creds.len() - SHOWN
        ));
    }
    h
}

/// Secret CI/CD variables that are not masked, one row per value (ADR 080).
pub(super) fn ci_variables_section(groups: &[VarGroup], g: &str) -> String {
    use super::super::security::VarKind;
    const SHOWN: usize = 25;
    let places: usize = groups.iter().map(|v| v.places.len()).sum();
    let unprotected = groups
        .iter()
        .filter(|v| v.places.iter().any(|p| !p.2))
        .count();
    let mut h = format!(
        r#"<h2 style="{H2}">Secrets in CI/CD variables, not masked</h2><div style="{MUTED};margin-bottom:8px">{} distinct values in {places} variables; {unprotected} of them readable from unprotected branches. These are stored correctly — not in the repository — but a job that prints one writes it into the log in full. Masking keeps a value out of job logs; protection keeps it away from pipelines on unprotected branches, which is what stops any developer branch from reading it. One value in several places is one secret; <code>group/*</code> is set on the group and inherited by every project in it.</div><table style="width:100%;border-collapse:collapse"><tr><th style="{TH}">State</th><th style="{TH}">Name</th><th style="{TH}">Stored in</th></tr>"#,
        groups.len()
    );
    let mut rows: Vec<(String, String)> = Vec::new();
    for v in groups.iter().take(SHOWN) {
        let state = match v.kind {
            VarKind::KeyMaterial => badge("HIGH"),
            _ => badge("MEDIUM"),
        };
        let what = match v.kind {
            VarKind::KeyMaterial => "key material: set variable_type=file",
            VarKind::Json => "JSON, cannot be masked: protect and scope it",
            VarKind::Secret => "mask it, and protect it",
        };
        let mut where_: Vec<String> = v
            .places
            .iter()
            .take(6)
            .map(|(repo, scope, protected)| {
                format!(
                    "{}{}{}",
                    esc(&short_repo(repo, g)),
                    if scope == "*" {
                        String::new()
                    } else {
                        format!(" · {}", esc(scope))
                    },
                    if *protected { "" } else { " (unprotected)" }
                )
            })
            .collect();
        if v.places.len() > 6 {
            where_.push(format!("and {} more", v.places.len() - 6));
        }
        let copies = if v.places.len() > 1 {
            format!(r#" · same value in {} places"#, v.places.len())
        } else {
            String::new()
        };
        rows.push((
            row_group(v.places.iter().map(|p| p.0.as_str()), g),
            format!(
                r#"<tr><td style="{TD};width:80px">{state}</td><td style="{TD}">{}<div style="{MUTED}">{what}{copies}</div></td><td style="{TD}">{}</td></tr>"#,
                esc(&v.keys.join(", ")),
                where_.join("<br>")
            ),
        ));
    }
    h.push_str(&grouped_rows(rows));
    h.push_str("</table>");
    if groups.len() > SHOWN {
        h.push_str(&format!(
            r#"<div style="{MUTED};margin-top:4px">{} more; <code>audit_ci_security</code> lists every one.</div>"#,
            groups.len() - SHOWN
        ));
    }
    h
}

/// Last run's dependency snapshot. Snapshots from before the split (ADR 079) carry
/// CI literals: kept, they would read as fixed in the dependency email.
pub(super) fn dependency_previous(json: Option<&str>) -> Option<Snapshot> {
    json.and_then(|j| serde_json::from_str::<Snapshot>(j).ok())
        .map(|mut p| {
            p.items.retain(|i| i.ecosystem != CI_LITERAL);
            p
        })
}

/// The retirement GitLab confirms for `repo`, if any. `project` is `None` on a 404;
/// `archived_group` says whether an ancestor group is archived. Anything short of
/// confirmation (e.g. an answer without the expected fields) keeps the repository.
pub(crate) fn retire_reason(
    repo: &str,
    project: Option<&serde_json::Value>,
    archived_group: bool,
) -> Option<Retired> {
    let Some(p) = project else {
        return Some(Retired::Deleted);
    };
    if p["archived"].as_bool() == Some(true) || archived_group {
        return Some(Retired::Archived);
    }
    match p["path_with_namespace"].as_str() {
        Some(now) if now != repo => Some(Retired::Moved),
        _ => None,
    }
}

/// A platform entry from an earlier snapshot that this run's platform check
/// covers, whatever its name was then (an old host, another runner count), so it
/// is judged fixed when no longer reported instead of carrying forever.
pub(crate) fn platform_rescanned(
    repo: &str,
    checked: super::super::dependencies::PlatformChecked,
) -> bool {
    use super::super::dependencies::{PLATFORM_INSTANCE, PLATFORM_RUNNERS, platform_kind};
    match platform_kind(repo) {
        Some(PLATFORM_INSTANCE) => checked.instance,
        Some(PLATFORM_RUNNERS) => checked.runners,
        _ => false,
    }
}
