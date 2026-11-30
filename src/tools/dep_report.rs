//! Weekly dependency-vulnerability report: the `audit_dependencies` findings turned
//! into an email a lead can act on in a minute.
//!
//! A full audit of a group is hundreds of rows, and the same rows every week. What
//! a lead needs is what changed (new findings, fixed ones), which repositories to
//! fix first, and how long the rest has been open. That takes memory between runs:
//! each run writes a JSON snapshot, and the next run diffs against it.
//!
//! Everything here is pure: the CLI gathers the audit and the previous snapshot,
//! these functions decide and render.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::dependencies::{Audit, PackageFinding, VulnSeverity, upgrade_target};
use super::reports::htmlescape as esc;

/// Bumped when the snapshot layout changes incompatibly; an older snapshot is then
/// treated as absent (a baseline week) rather than misread.
pub(crate) const SNAPSHOT_SCHEMA: u32 = 1;

/// One vulnerable package version pinned in one repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Item {
    pub repo: String,
    pub ecosystem: String,
    pub package: String,
    pub version: String,
    pub severity: String,
    /// CVE ids where known, else the advisory id; sorted.
    pub advisories: Vec<String>,
    pub runtime: bool,
    /// Reached only through build tooling in this repo (npm). Older snapshots lack
    /// the field; for them it reads as false.
    #[serde(default)]
    pub build: bool,
    pub fix: String,
    /// First run that saw this item (YYYY-MM-DD).
    pub first_seen: String,
}

impl Item {
    fn key(&self) -> (&str, &str, &str, &str) {
        (&self.repo, &self.ecosystem, &self.package, &self.version)
    }

    fn sev(&self) -> VulnSeverity {
        severity_from_label(&self.severity)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub schema: u32,
    pub date: String,
    pub scope: String,
    /// Repositories actually scanned this run. A finding only counts as fixed when
    /// its repository was rescanned: a scan that failed is not a fix.
    pub scanned: Vec<String>,
    pub items: Vec<Item>,
    /// Email subject line, so the sender needs no logic of its own.
    pub subject: String,
    /// New urgent findings since the previous snapshot; `None` on a baseline run.
    /// The machine-readable form of the subject's change, for mid-week gates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urgent_new: Option<usize>,
}

fn severity_from_label(label: &str) -> VulnSeverity {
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
pub(crate) fn items_from_infra(infra: &[super::infra::InfraFinding], today: &str) -> Vec<Item> {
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

/// Credentials written into CI files (ADR 077), as items: they get the same new /
/// fixed / open-for-N-weeks treatment as packages. The key omits the line number, so
/// an edit above the secret does not make it "new"; commenting it out does change
/// it (active → commented), which reads as one fixed and one new, lower item.
/// Ecosystem label of CI-file literals. They have their own email and snapshot
/// (ADR 079) and never appear in the dependency email.
pub(crate) const CI_LITERAL: &str = "CI secret";

/// Ecosystem label of unmasked secret CI/CD variables (ADR 080): CI-literal email only.
pub(crate) const CI_VARIABLE: &str = "CI variable";

pub(crate) fn items_from_unmasked_variables(
    scans: &[super::dependencies::RepoScan],
    today: &str,
) -> Vec<Item> {
    use super::security::VarKind;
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

/// One value stored in unmasked CI/CD variables, and every place it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VarGroup {
    pub keys: Vec<String>,
    /// (repository, environment scope, protected), sorted.
    pub places: Vec<(String, String, bool)>,
    pub kind: super::security::VarKind,
}

/// Group unmasked variables by value within this run, key material first, then the
/// most copied. Without a readable value (fingerprint 0) nothing is merged.
pub(crate) fn variable_groups(scans: &[super::dependencies::RepoScan]) -> Vec<VarGroup> {
    use super::security::VarKind;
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
    scans: &[super::dependencies::RepoScan],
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

/// What changed since the previous run.
#[derive(Debug, Default)]
pub(crate) struct Diff {
    /// No usable previous snapshot: this run is the baseline.
    pub baseline: bool,
    pub previous_date: Option<String>,
    /// Items not seen last time.
    pub new: Vec<Item>,
    /// Items seen before that picked up advisories since (newly disclosed).
    pub new_advisories: Vec<(Item, Vec<String>)>,
    /// Items gone from a rescanned repository, with the version now pinned there
    /// if that one is still vulnerable.
    pub fixed: Vec<(Item, Option<String>)>,
    /// Items from repositories that were not rescanned: carried over, not fixed.
    pub carried: Vec<Item>,
    /// Every open item this run, with `first_seen` carried forward.
    pub open: Vec<Item>,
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

fn weight(s: VulnSeverity) -> f64 {
    match s {
        VulnSeverity::Critical => 10.0,
        VulnSeverity::High => 4.0,
        VulnSeverity::Medium => 1.0,
        VulnSeverity::Low => 0.25,
        VulnSeverity::Unrated => 0.5,
    }
}

/// One repository's open findings, scored for "fix first".
#[derive(Debug)]
pub(crate) struct RepoRank<'a> {
    pub repo: &'a str,
    pub tooling: bool,
    pub score: f64,
    pub items: Vec<&'a Item>,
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

fn is_urgent(i: &Item) -> bool {
    i.runtime && i.sev() <= VulnSeverity::High
}

impl Diff {
    /// New urgent findings (including newly disclosed advisories on known ones);
    /// `None` when this run is the baseline. One count for subject and gate alike.
    pub(crate) fn urgent_new(&self) -> Option<usize> {
        (!self.baseline).then(|| {
            self.new.iter().filter(|i| is_urgent(i)).count()
                + self
                    .new_advisories
                    .iter()
                    .filter(|(i, _)| is_urgent(i))
                    .count()
        })
    }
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
fn ci_new_live(d: &Diff) -> Option<usize> {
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
fn weeks_between(from: &str, to: &str) -> Option<i64> {
    let a = NaiveDate::parse_from_str(from, "%Y-%m-%d").ok()?;
    let b = NaiveDate::parse_from_str(to, "%Y-%m-%d").ok()?;
    Some((b - a).num_days() / 7)
}

// ─── HTML ───
// Inline styles throughout: Gmail strips <style> blocks, and this is read in mail.

const SEV_COLORS: [(&str, &str); 5] = [
    ("CRITICAL", "#b91c1c"),
    ("HIGH", "#c2410c"),
    ("MEDIUM", "#a16207"),
    ("LOW", "#4b5563"),
    ("UNRATED", "#6b7280"),
];

fn badge(sev: &str) -> String {
    let color = SEV_COLORS
        .iter()
        .find(|(s, _)| *s == sev)
        .map_or("#6b7280", |(_, c)| c);
    format!(
        r#"<span style="display:inline-block;padding:1px 6px;border-radius:4px;background-color:{color};color:#fff;font-size:11px;font-weight:600;letter-spacing:.02em">{}</span>"#,
        esc(sev)
    )
}

const TH: &str = "text-align:left;padding:6px 8px;border-bottom:2px solid #e5e7eb;font-size:12px;color:#6b7280;font-weight:600";
const TD: &str =
    "padding:6px 8px;border-bottom:1px solid #f3f4f6;font-size:13px;vertical-align:top";
const H2: &str = "font-size:17px;margin:28px 0 8px;color:#111827";
const MUTED: &str = "color:#6b7280;font-size:12px";

fn short_repo(repo: &str, scope_group: &str) -> String {
    repo.strip_prefix(scope_group)
        .map(|r| r.trim_start_matches('/'))
        .filter(|r| !r.is_empty())
        .unwrap_or(repo)
        .to_string()
}

fn advisories_text(ids: &[String], limit: usize) -> String {
    if ids.len() > limit {
        format!("{} +{} more", ids[..limit].join(", "), ids.len() - limit)
    } else {
        ids.join(", ")
    }
}

fn package_cell(i: &Item) -> String {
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

fn kpi(label: &str, value: String, color: &str, note: &str) -> String {
    format!(
        r#"<td style="padding:10px 12px;border:1px solid #e5e7eb;border-radius:6px;width:25%"><div style="{MUTED}">{label}</div><div style="font-size:24px;font-weight:700;color:{color}">{value}</div><div style="{MUTED}">{note}</div></td>"#
    )
}

/// Inputs to the email besides the diff.
pub(crate) struct ReportMeta<'a> {
    pub group: &'a str,
    pub today: &'a str,
    pub repos_scanned: usize,
    pub total_repos: usize,
    pub unique_deps: usize,
    pub no_lockfile: Vec<String>,
    pub unsupported: Vec<String>,
    pub declared_only: Vec<String>,
    /// Infrastructure files read, and private-registry images not checked.
    pub infra_files: usize,
    pub internal_images: usize,
    /// CI definition files read for credentials written into them (ADR 077).
    pub ci_files: usize,
    /// Credentials written into those files, grouped by value (ADR 078).
    pub ci_credentials: Vec<super::ci_exposure::Credential>,
    /// Unmasked secret CI/CD variables grouped by value, and the repositories whose
    /// variables could not be read (ADR 080).
    pub ci_variables: Vec<VarGroup>,
    pub variables_unreadable: Vec<String>,
    pub warnings: &'a str,
}

impl<'a> ReportMeta<'a> {
    pub(crate) fn from_audit(audit: &'a Audit, group: &'a str, today: &'a str) -> Self {
        let mut no_lockfile = Vec::new();
        let mut unsupported = Vec::new();
        let mut declared_only = Vec::new();
        for s in &audit.scans {
            if s.lockfiles.is_empty() && s.unsupported.is_empty() && s.infra_files == 0 {
                no_lockfile.push(s.path.clone());
            }
            unsupported.extend(s.unsupported.iter().map(|_| s.path.clone()));
            declared_only.extend(s.declared_only.iter().map(|_| s.path.clone()));
        }
        ReportMeta {
            group,
            today,
            repos_scanned: audit.scans.len(),
            total_repos: audit.total_repos,
            unique_deps: audit.unique_deps,
            no_lockfile,
            unsupported,
            declared_only,
            infra_files: audit.scans.iter().map(|s| s.infra_files).sum(),
            ci_files: audit.scans.iter().map(|s| s.ci_files).sum(),
            ci_variables: variable_groups(&audit.scans),
            variables_unreadable: audit
                .scans
                .iter()
                .filter(|s| s.variables.is_none())
                .map(|s| s.path.clone())
                .collect(),
            ci_credentials: super::ci_exposure::credentials(
                audit
                    .scans
                    .iter()
                    .flat_map(|s| s.ci_exposure.iter().map(move |h| (s.path.as_str(), h))),
            ),
            internal_images: audit.scans.iter().map(|s| s.internal_images).sum(),
            warnings: &audit.warnings,
        }
    }
}

fn list_short(names: &[String], group: &str, limit: usize) -> String {
    let set: BTreeSet<String> = names.iter().map(|n| short_repo(n, group)).collect();
    let v: Vec<String> = set.into_iter().collect();
    let shown: Vec<String> = v.iter().take(limit).map(|n| esc(n)).collect();
    if v.len() > limit {
        format!("{} and {} more", shown.join(", "), v.len() - limit)
    } else {
        shown.join(", ")
    }
}

/// Credentials written into CI files, one row per value: a value copied into several
/// files is one rotation. Names and places only; values never reach the report.
fn ci_credentials_section(creds: &[super::ci_exposure::Credential], g: &str) -> String {
    const SHOWN: usize = 15;
    let live = creds.iter().filter(|c| c.live).count();
    let places: usize = creds.iter().map(|c| c.places.len()).sum();
    let mut h = format!(
        r#"<h2 style="{H2}">Credentials written into CI files</h2><div style="{MUTED};margin-bottom:8px">{} distinct credentials in {places} places, {live} of them live. A value copied into several files is one credential: rotate it once at its service, then replace every copy with a masked, protected CI variable. Deleting the line does not retire it — git history keeps it until it is rotated. Values are never read into this report.</div><table style="width:100%;border-collapse:collapse"><tr><th style="{TH}">State</th><th style="{TH}">Name</th><th style="{TH}">Written in</th></tr>"#,
        creds.len()
    );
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
        h.push_str(&format!(
            r#"<tr><td style="{TD};width:80px">{state}</td><td style="{TD}">{}{copies}{evidence}</td><td style="{TD}">{}</td></tr>"#,
            esc(&c.keys.join(", ")),
            where_.join("<br>")
        ));
    }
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
fn ci_variables_section(groups: &[VarGroup], g: &str) -> String {
    use super::security::VarKind;
    const SHOWN: usize = 25;
    let places: usize = groups.iter().map(|v| v.places.len()).sum();
    let unprotected = groups
        .iter()
        .filter(|v| v.places.iter().any(|p| !p.2))
        .count();
    let mut h = format!(
        r#"<h2 style="{H2}">Secrets in CI/CD variables, not masked</h2><div style="{MUTED};margin-bottom:8px">{} distinct values in {places} variables; {unprotected} of them readable from unprotected branches. These are stored correctly — not in the repository — but a job that prints one writes it into the log in full. Masking keeps a value out of job logs; protection keeps it away from pipelines on unprotected branches, which is what stops any developer branch from reading it. One value in several projects is one secret.</div><table style="width:100%;border-collapse:collapse"><tr><th style="{TH}">State</th><th style="{TH}">Name</th><th style="{TH}">Stored in</th></tr>"#,
        groups.len()
    );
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
            format!(r#" · same value in {} projects"#, v.places.len())
        } else {
            String::new()
        };
        h.push_str(&format!(
            r#"<tr><td style="{TD};width:80px">{state}</td><td style="{TD}">{}<div style="{MUTED}">{what}{copies}</div></td><td style="{TD}">{}</td></tr>"#,
            esc(&v.keys.join(", ")),
            where_.join("<br>")
        ));
    }
    h.push_str("</table>");
    if groups.len() > SHOWN {
        h.push_str(&format!(
            r#"<div style="{MUTED};margin-top:4px">{} more; <code>audit_ci_security</code> lists every one.</div>"#,
            groups.len() - SHOWN
        ));
    }
    h
}

/// The email. Pure: the date, the diff and the scan metadata are all inputs.
/// `full` adds the appendix of every open finding. The email body leaves it out:
/// Gmail clips bodies over ~102 KB, so the full list travels as the attachment.
pub(crate) fn render_email(meta: &ReportMeta, d: &Diff, full: bool) -> String {
    let g = meta.group;
    let urgent_open = d.open.iter().filter(|i| is_urgent(i)).count();
    let urgent_new: Vec<&Item> = d.new.iter().filter(|i| is_urgent(i)).collect();
    let ranks = rank_repos(&d.open);
    let repos_urgent = ranks
        .iter()
        .filter(|r| r.items.iter().any(|i| is_urgent(i)))
        .count();
    let packages: BTreeSet<(&str, &str, &str)> = d
        .open
        .iter()
        .map(|i| (i.ecosystem.as_str(), i.package.as_str(), i.version.as_str()))
        .collect();

    let mut h = String::new();
    h.push_str(&format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Dependency vulnerabilities — {ge} — {today}</title></head>
<body style="margin:0;padding:16px;background-color:#ffffff;color:#111827;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif">
<div style="max-width:820px;margin:0 auto">
<h1 style="font-size:22px;margin:0 0 4px">Dependency vulnerabilities — {ge}</h1>
<div style="{MUTED}">{today} · {scanned} of {total} repos scanned · {deps} distinct packages · {since}</div>
"#,
        ge = esc(g),
        today = esc(meta.today),
        scanned = meta.repos_scanned,
        total = meta.total_repos,
        deps = meta.unique_deps,
        since = match (&d.previous_date, d.baseline) {
            (Some(p), false) => format!("compared with {}", esc(p)),
            _ => "first run — this week is the baseline".to_string(),
        },
    ));
    if !meta.warnings.trim().is_empty() {
        h.push_str(&format!(
            r#"<div style="margin-top:10px;padding:8px 10px;background-color:#fef3c7;border-radius:6px;font-size:13px">⚠ {}</div>"#,
            esc(meta.warnings.trim())
        ));
    }

    // KPI row
    let new_value = if d.baseline {
        "–".to_string()
    } else {
        urgent_new.len().to_string()
    };
    let fixed_value = if d.baseline {
        "–".to_string()
    } else {
        d.fixed.len().to_string()
    };
    h.push_str(r#"<table role="presentation" style="width:100%;border-collapse:separate;border-spacing:6px;margin:14px -6px 0"><tr>"#);
    h.push_str(&kpi(
        "Open runtime critical/high",
        urgent_open.to_string(),
        "#b91c1c",
        &format!("{} vulnerable packages in total", packages.len()),
    ));
    h.push_str(&kpi(
        "New critical/high",
        new_value,
        "#c2410c",
        "since last report",
    ));
    h.push_str(&kpi("Fixed", fixed_value, "#15803d", "upgraded or removed"));
    h.push_str(&kpi(
        "Repos to act on",
        repos_urgent.to_string(),
        "#1d4ed8",
        "with runtime critical/high",
    ));
    h.push_str("</tr></table>\n");

    // What changed
    if !d.baseline {
        h.push_str(&format!(
            r#"<h2 style="{H2}">New since {}</h2>"#,
            esc(d.previous_date.as_deref().unwrap_or(""))
        ));
        let mut new_rows: Vec<(&Item, Option<&Vec<String>>)> =
            d.new.iter().map(|i| (i, None)).collect();
        new_rows.extend(d.new_advisories.iter().map(|(i, a)| (i, Some(a))));
        new_rows.sort_by(|a, b| {
            (a.0.sev(), !a.0.runtime, &a.0.repo).cmp(&(b.0.sev(), !b.0.runtime, &b.0.repo))
        });
        if new_rows.is_empty() {
            h.push_str(r#"<p style="font-size:14px">Nothing new. 👍</p>"#);
        } else {
            h.push_str(&format!(
                r#"<table style="width:100%;border-collapse:collapse"><tr><th style="{TH}">Severity</th><th style="{TH}">Package</th><th style="{TH}">Repository</th><th style="{TH}">Why new</th><th style="{TH}">Fix</th></tr>"#
            ));
            for (i, added) in new_rows.iter().take(40) {
                let why = match added {
                    Some(a) => format!("newly disclosed: {}", esc(&advisories_text(a, 3))),
                    None => format!(
                        "newly pinned or disclosed: {}",
                        esc(&advisories_text(&i.advisories, 3))
                    ),
                };
                h.push_str(&format!(
                    r#"<tr><td style="{TD}">{}</td><td style="{TD}">{}</td><td style="{TD}">{}</td><td style="{TD}">{why}</td><td style="{TD}">{}</td></tr>"#,
                    badge(&i.severity),
                    package_cell(i),
                    esc(&short_repo(&i.repo, g)),
                    esc(&i.fix)
                ));
            }
            h.push_str("</table>");
            if new_rows.len() > 40 {
                h.push_str(&format!(
                    r#"<div style="{MUTED}">{} more in the attachment.</div>"#,
                    new_rows.len() - 40
                ));
            }
        }
        if !d.fixed.is_empty() {
            h.push_str(&format!(r#"<h2 style="{H2}">Fixed since {} ✅</h2><ul style="font-size:13px;padding-left:18px;margin:0">"#, esc(d.previous_date.as_deref().unwrap_or(""))));
            let mut by_repo: BTreeMap<&str, Vec<String>> = BTreeMap::new();
            for (i, still) in &d.fixed {
                let what = match still {
                    Some(v) => format!(
                        "{} {} → {} (still vulnerable)",
                        esc(&i.package),
                        esc(&i.version),
                        esc(v)
                    ),
                    None => format!("{} {}", esc(&i.package), esc(&i.version)),
                };
                by_repo.entry(i.repo.as_str()).or_default().push(what);
            }
            for (repo, list) in by_repo {
                h.push_str(&format!(
                    "<li><b>{}</b>: {}</li>",
                    esc(&short_repo(repo, g)),
                    list.join(", ")
                ));
            }
            h.push_str("</ul>");
        }
        if !d.carried.is_empty() {
            h.push_str(&format!(
                r#"<div style="{MUTED};margin-top:8px">{} findings carried over from repositories that could not be rescanned this week — not counted as fixed.</div>"#,
                d.carried.len()
            ));
        }
    }

    // Fix first
    h.push_str(&format!(
        r#"<h2 style="{H2}">Fix first — by repository</h2>"#
    ));
    h.push_str(&format!(
        r#"<div style="{MUTED};margin-bottom:8px">Ranked by exposure: runtime findings weighted by severity (critical 10, high 4, medium 1), build tooling and dev-only at ¼, test/script/template repos at 30%.</div>"#
    ));
    for r in ranks
        .iter()
        .filter(|r| r.items.iter().any(|i| i.sev() <= VulnSeverity::High))
        .take(12)
    {
        let crit = r
            .items
            .iter()
            .filter(|i| i.sev() == VulnSeverity::Critical)
            .count();
        let high = r
            .items
            .iter()
            .filter(|i| i.sev() == VulnSeverity::High)
            .count();
        let tag = if r.tooling {
            r#" <span style="font-size:11px;color:#6b7280;border:1px solid #d1d5db;border-radius:4px;padding:0 4px">tooling</span>"#
        } else {
            ""
        };
        h.push_str(&format!(
            r#"<div style="border:1px solid #e5e7eb;border-radius:8px;padding:10px 12px;margin:8px 0"><div style="font-size:15px;font-weight:600">{}{tag} <span style="{MUTED};font-weight:400">· {crit} critical · {high} high · {} vulnerable packages</span></div><table style="width:100%;border-collapse:collapse;margin-top:6px">"#,
            esc(&short_repo(r.repo, g)),
            r.items.len()
        ));
        for i in r.items.iter().take(5) {
            let age = weeks_between(&i.first_seen, meta.today)
                .filter(|w| *w >= 1)
                .map(|w| format!(r#" <span style="{MUTED}">· open {w} wk</span>"#))
                .unwrap_or_default();
            h.push_str(&format!(
                r#"<tr><td style="{TD};width:80px">{}</td><td style="{TD}">{}{age}<div style="{MUTED}">{}</div></td><td style="{TD};white-space:nowrap">{}</td></tr>"#,
                badge(&i.severity),
                package_cell(i),
                esc(&advisories_text(&i.advisories, 3)),
                esc(&i.fix)
            ));
        }
        h.push_str("</table>");
        if r.items.len() > 5 {
            h.push_str(&format!(
                r#"<div style="{MUTED};margin-top:4px">+{} more in the attachment</div>"#,
                r.items.len() - 5
            ));
        }
        h.push_str("</div>");
    }

    // Coverage
    h.push_str(&format!(r#"<h2 style="{H2}">What this does not cover</h2><ul style="font-size:13px;padding-left:18px;margin:0">"#));
    if !meta.no_lockfile.is_empty() {
        h.push_str(&format!(
            "<li><b>{} repos have no lockfile</b>, so their dependencies cannot be audited: {}. Committing a lockfile brings a repo into the report.</li>",
            meta.no_lockfile.len(),
            list_short(&meta.no_lockfile, g, 6)
        ));
    }
    if !meta.unsupported.is_empty() {
        h.push_str(&format!(
            "<li><b>CocoaPods</b> ({}): no public advisory feed exists for it.</li>",
            list_short(&meta.unsupported, g, 6)
        ));
    }
    if !meta.declared_only.is_empty() {
        h.push_str(&format!(
            "<li><b>Gradle version catalogs</b> ({}): direct dependencies only; enable Gradle dependency locking to cover transitive ones.</li>",
            list_short(&meta.declared_only, g, 6)
        ));
    }
    if meta.infra_files > 0 {
        h.push_str(&format!(
            "<li><b>Infrastructure</b>: {} files read (Dockerfiles, compose/CI/Kubernetes YAML, Terraform) for base-image and platform versions, checked for end of life together with the GitLab instance itself. {} images from private registries are covered through their own Dockerfiles.</li>",
            meta.infra_files, meta.internal_images
        ));
    }
    h.push_str("<li>Packages: only versions pinned in lockfiles are checked. Infrastructure: end of life, not individual image CVEs — OS packages inside images need an image scanner. Code you wrote is out of scope.</li></ul>");

    // Appendix
    if !full {
        h.push_str(&format!(
            r#"<p style="font-size:13px;margin-top:20px">The full list of all {} open findings is in the attached report.</p>"#,
            d.open.len()
        ));
    }
    if full {
        h.push_str(&format!(r#"<h2 style="{H2}">All open findings</h2>"#));
        h.push_str(&format!(
        r#"<table style="width:100%;border-collapse:collapse"><tr><th style="{TH}">Severity</th><th style="{TH}">Repository</th><th style="{TH}">Package</th><th style="{TH}">Advisories</th><th style="{TH}">Fix</th></tr>"#
    ));
        let mut all: Vec<&Item> = d.open.iter().collect();
        all.sort_by(|a, b| {
            (a.sev(), !a.runtime, &a.repo, &a.package).cmp(&(
                b.sev(),
                !b.runtime,
                &b.repo,
                &b.package,
            ))
        });
        for i in &all {
            h.push_str(&format!(
            r#"<tr><td style="{TD}">{}</td><td style="{TD}">{}</td><td style="{TD}">{}</td><td style="{TD}">{}</td><td style="{TD}">{}</td></tr>"#,
            badge(&i.severity),
            esc(&short_repo(&i.repo, g)),
            package_cell(i),
            esc(&advisories_text(&i.advisories, 4)),
            esc(&i.fix)
        ));
        }
        h.push_str("</table>");
    }
    h.push_str(&format!(
        r#"<p style="{MUTED};margin-top:20px">Matched against OSV.dev (GitHub, RustSec, Go, PyPA and other advisory feeds). Advisories for one issue are merged; severity is the advisory's own rating, else its CVSS v3 score. "Fix" is the lowest version that resolves every advisory with a published fix — verify it against your changelog before upgrading. Generated by gl-mcp v{}.</p>
</div></body></html>
"#,
        env!("CARGO_PKG_VERSION")
    ));
    h
}

/// The CI-literal email (ADR 079): credentials written into CI files, for the people
/// who rotate them. Names and places only. Pure, like `render_email`.
pub(crate) fn render_ci_email(meta: &ReportMeta, d: &Diff) -> String {
    let g = meta.group;
    let creds = &meta.ci_credentials;
    let live = creds.iter().filter(|c| c.live).count();
    let new_live: Vec<&Item> = d.new.iter().filter(|i| is_urgent(i)).collect();
    let mut h = format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>CI credentials — {ge} — {today}</title></head>
<body style="margin:0;padding:16px;background-color:#ffffff;color:#111827;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif">
<div style="max-width:820px;margin:0 auto">
<h1 style="font-size:22px;margin:0 0 4px">CI credentials — {ge}</h1>
<div style="{MUTED}">{today} · {files} CI files read in {scanned} repos · {since}</div>
"#,
        ge = esc(g),
        today = esc(meta.today),
        files = meta.ci_files,
        scanned = meta.repos_scanned,
        since = match (&d.previous_date, d.baseline) {
            (Some(p), false) => format!("compared with {}", esc(p)),
            _ => "first run — this list is the baseline".to_string(),
        },
    );
    let dash = |n: usize| {
        if d.baseline {
            "–".to_string()
        } else {
            n.to_string()
        }
    };
    h.push_str(r#"<table role="presentation" style="width:100%;border-collapse:separate;border-spacing:6px;margin:14px -6px 0"><tr>"#);
    h.push_str(&kpi(
        "Live credentials",
        live.to_string(),
        "#b91c1c",
        "distinct values in CI files",
    ));
    h.push_str(&kpi(
        "New live",
        dash(new_live.len()),
        "#c2410c",
        "since last report",
    ));
    h.push_str(&kpi(
        "Removed",
        dash(d.fixed.len()),
        "#15803d",
        "rotate if not done",
    ));
    h.push_str(&kpi(
        "Unmasked variables",
        meta.ci_variables.len().to_string(),
        "#1d4ed8",
        "distinct secret values in CI/CD settings",
    ));
    h.push_str("</tr></table>\n");
    if !d.baseline && !d.new.is_empty() {
        h.push_str(&format!(
            r#"<h2 style="{H2}">New since {}</h2><ul style="font-size:13px;padding-left:18px;margin:0">"#,
            esc(d.previous_date.as_deref().unwrap_or(""))
        ));
        for i in &d.new {
            h.push_str(&format!(
                "<li>{} <b>{}</b>: {} ({})</li>",
                badge(&i.severity),
                esc(&short_repo(&i.repo, g)),
                esc(&i.package),
                esc(&i.version)
            ));
        }
        h.push_str("</ul>");
    }
    if !d.baseline && !d.fixed.is_empty() {
        h.push_str(&format!(
            r#"<h2 style="{H2}">No longer in the file</h2><div style="{MUTED};margin-bottom:6px">Removing the line does not retire the credential: git history still has it. Rotate it if that has not been done.</div><ul style="font-size:13px;padding-left:18px;margin:0">"#
        ));
        for (i, _) in &d.fixed {
            h.push_str(&format!(
                "<li><b>{}</b>: {} ({})</li>",
                esc(&short_repo(&i.repo, g)),
                esc(&i.package),
                esc(&i.version)
            ));
        }
        h.push_str("</ul>");
    }
    if creds.is_empty() {
        h.push_str(r#"<p style="font-size:14px;margin-top:16px">No credentials written into CI files. 👍</p>"#);
    } else {
        h.push_str(&ci_credentials_section(creds, g));
    }
    if !meta.ci_variables.is_empty() {
        h.push_str(&ci_variables_section(&meta.ci_variables, g));
    }
    if !meta.variables_unreadable.is_empty() {
        h.push_str(&format!(
            r#"<div style="{MUTED};margin-top:8px">CI/CD variables of {} repos could not be read (the token needs the Maintainer role there): not checked.</div>"#,
            meta.variables_unreadable.len()
        ));
    }
    h.push_str(&format!(
        r#"<p style="{MUTED};margin-top:20px">Covers <code>.gitlab-ci.yml</code>, the CI YAML under <code>.gitlab/</code> or <code>ci/</code>, and local includes: assignments, auth headers, password flags, credentials in URLs and well-known key formats. Secrets kept in CI variables are not visible here. Values are never read into this report. Restricted distribution: do not forward. Generated by gl-mcp v{}.</p>
</div></body></html>
"#,
        env!("CARGO_PKG_VERSION")
    ));
    h
}

/// Last run's dependency snapshot. Snapshots from before the split (ADR 079) carry
/// CI literals: kept, they would read as fixed in the dependency email.
fn dependency_previous(json: Option<&str>) -> Option<Snapshot> {
    json.and_then(|j| serde_json::from_str::<Snapshot>(j).ok())
        .map(|mut p| {
            p.items.retain(|i| i.ecosystem != CI_LITERAL);
            p
        })
}

/// Why a repository from last week's snapshot will never be rescanned (ADR 083).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Retired {
    /// The project, or an ancestor group, is archived: the audit lists only active projects.
    Archived,
    /// The old path redirects to a project now scanned under its new path.
    Moved,
    /// GitLab answers 404.
    Deleted,
}

impl std::fmt::Display for Retired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Retired::Archived => "archived",
            Retired::Moved => "moved",
            Retired::Deleted => "deleted",
        })
    }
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
    checked: super::dependencies::PlatformChecked,
) -> bool {
    use super::dependencies::{PLATFORM_INSTANCE, PLATFORM_RUNNERS, platform_kind};
    match platform_kind(repo) {
        Some(PLATFORM_INSTANCE) => checked.instance,
        Some(PLATFORM_RUNNERS) => checked.runners,
        _ => false,
    }
}

/// Drop from last week's snapshots every repository not scanned this run that
/// GitLab confirms archived, moved or deleted. Any other answer (an outage, a
/// permission error) keeps it: findings are never dropped on a guess. Platform
/// pseudo-repositories are never looked up. Returns what was dropped, and why.
async fn drop_retired(
    client: &crate::client::GitLabClient,
    snapshots: &mut [&mut Snapshot],
    scanned: &BTreeSet<String>,
) -> BTreeMap<String, Retired> {
    let candidates: BTreeSet<String> = snapshots
        .iter()
        .flat_map(|s| s.items.iter().map(|i| &i.repo))
        .filter(|r| {
            r.contains('/')
                && super::dependencies::platform_kind(r).is_none()
                && !scanned.contains(*r)
        })
        .cloned()
        .collect();
    let mut groups: BTreeMap<String, bool> = BTreeMap::new();
    let mut retired = BTreeMap::new();
    for repo in candidates {
        let project = match client
            .get::<serde_json::Value>(&format!("/projects/{}", urlencoding::encode(&repo)), &[])
            .await
        {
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
    let audit = super::dependencies::collect_audit(client, "", group, max_projects).await?;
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
    drop_retired(client, &mut prev, &scanned).await;
    let mut items = items_from(&audit.findings, today);
    items.extend(items_from_infra(&audit.infra, today));
    let ci_scanned: BTreeSet<String> = audit.scans.iter().map(|s| s.path.clone()).collect();
    let mut ci_items = items_from_ci_exposure(&audit.scans, today);
    ci_items.extend(items_from_unmasked_variables(&audit.scans, today));
    // A repository whose variables could not be read this run is not rescanned for
    // them: its variable items carry over instead of reading as fixed.
    let unread: BTreeSet<&str> = audit
        .scans
        .iter()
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

pub struct WeeklyReport {
    /// Email body: everything but the full appendix.
    pub body: String,
    /// The same report with every open finding, for the attachment.
    pub full: String,
    pub snapshot: String,
    /// The separate CI-literal email and its snapshot (ADR 079).
    pub ci_body: String,
    pub ci_snapshot: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(repo: &str, pkg: &str, ver: &str, sev: &str, runtime: bool, first_seen: &str) -> Item {
        Item {
            repo: repo.into(),
            ecosystem: "npm".into(),
            package: pkg.into(),
            version: ver.into(),
            severity: sev.into(),
            advisories: vec![format!("CVE-2099-{pkg}")],
            runtime,
            build: false,
            fix: "→ 9.9.9".into(),
            first_seen: first_seen.into(),
        }
    }

    #[test]
    fn build_tooling_is_labelled_and_old_snapshots_still_load() {
        let mut i = item(
            "acme/web",
            "loader-utils",
            "1.4.0",
            "CRITICAL",
            false,
            "2024-10-26",
        );
        i.build = true;
        assert!(package_cell(&i).contains("· build"));
        assert!(!is_urgent(&i), "build tooling is not runtime exposure");
        let mut old = serde_json::to_value(&i).unwrap();
        old.as_object_mut().unwrap().remove("build");
        let back: Item = serde_json::from_value(old).unwrap();
        assert!(
            !back.build,
            "a snapshot from before the field reads as not-build"
        );
    }

    fn snap(date: &str, items: Vec<Item>) -> Snapshot {
        Snapshot {
            schema: SNAPSHOT_SCHEMA,
            date: date.into(),
            scope: "group `acme`".into(),
            scanned: items.iter().map(|i| i.repo.clone()).collect(),
            items,
            subject: String::new(),
            urgent_new: None,
        }
    }

    fn scanned(repos: &[&str]) -> BTreeSet<String> {
        repos.iter().map(|r| r.to_string()).collect()
    }

    #[test]
    fn first_run_is_a_baseline() {
        let d = diff(
            None,
            vec![item(
                "acme/api",
                "lodash",
                "4.17.15",
                "HIGH",
                true,
                "2024-10-26",
            )],
            "group `acme`",
            &scanned(&["acme/api"]),
        );
        assert!(d.baseline);
        assert!(d.new.is_empty(), "a baseline reports nothing as new");
        assert_eq!(d.open.len(), 1);
    }

    #[test]
    fn another_scope_or_schema_is_a_baseline_too() {
        let mut prev = snap("2024-10-19", vec![]);
        prev.scope = "group `other`".into();
        assert!(diff(Some(&prev), vec![], "group `acme`", &scanned(&[])).baseline);
        let mut prev = snap("2024-10-19", vec![]);
        prev.schema = SNAPSHOT_SCHEMA + 1;
        assert!(diff(Some(&prev), vec![], "group `acme`", &scanned(&[])).baseline);
    }

    #[test]
    fn retired_repos_need_gitlab_to_confirm() {
        let p = |path: &str, archived: bool| serde_json::json!({"path_with_namespace": path, "archived": archived});
        assert_eq!(
            retire_reason("acme/gone", None, false),
            Some(Retired::Deleted)
        );
        assert_eq!(
            retire_reason("acme/old", Some(&p("acme/old", true)), false),
            Some(Retired::Archived)
        );
        assert_eq!(
            retire_reason("acme/lib/x", Some(&p("acme/lib/x", false)), true),
            Some(Retired::Archived),
            "archived group"
        );
        assert_eq!(
            retire_reason("acme/a/svc", Some(&p("acme/b/svc", false)), false),
            Some(Retired::Moved)
        );
        assert_eq!(
            retire_reason("acme/svc", Some(&p("acme/svc", false)), false),
            None,
            "active: carried, not dropped"
        );
        assert_eq!(
            retire_reason("acme/svc", Some(&serde_json::json!({})), false),
            None,
            "unreadable answer keeps it"
        );
    }

    /// A one-thread fake GitLab: answers each request by path, 404 otherwise,
    /// 500 for paths listed as failing. Offline; std only.
    fn fake_gitlab(
        routes: Vec<(&'static str, serde_json::Value)>,
        failing: Vec<&'static str>,
    ) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                // Drain the headers; GET requests carry no body.
                let mut h = String::new();
                while reader.read_line(&mut h).is_ok_and(|n| n > 2) {
                    h.clear();
                }
                let path = line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .to_string();
                let (status, body) = if failing.iter().any(|f| path.ends_with(f)) {
                    (
                        "500 Internal Server Error",
                        r#"{"message":"boom"}"#.to_string(),
                    )
                } else if let Some((_, v)) = routes.iter().find(|(r, _)| path.ends_with(r)) {
                    ("200 OK", v.to_string())
                } else {
                    (
                        "404 Not Found",
                        r#"{"message":"404 Not Found"}"#.to_string(),
                    )
                };
                let _ = write!(
                    &stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        url
    }

    #[tokio::test]
    async fn drop_retired_asks_gitlab_and_keeps_anything_unconfirmed() {
        let proj = |path: &str, archived: bool| serde_json::json!({"path_with_namespace": path, "archived": archived});
        let url = fake_gitlab(
            vec![
                ("/projects/acme%2Fold", proj("acme/old", true)),
                ("/projects/acme%2Fa%2Fsvc", proj("acme/b/svc", false)),
                ("/projects/acme%2Flib%2Fx", proj("acme/lib/x", false)),
                ("/groups/acme%2Flib", serde_json::json!({"archived": true})),
                ("/projects/acme%2Flive", proj("acme/live", false)),
                ("/groups/acme", serde_json::json!({"archived": false})),
            ],
            vec!["/projects/acme%2Fflaky"],
        );
        let inst = crate::config::GitLabInstance {
            name: "t".into(),
            url,
            token: "t".into(),
        };
        let client = crate::client::GitLabClient::new(&inst).unwrap();
        let repos = [
            "acme/old",
            "acme/a/svc",
            "acme/lib/x",
            "acme/gone",
            "acme/live",
            "acme/flaky",
            "acme/scanned",
            "GitLab runners (2)",
        ];
        let mut dep = snap(
            "2026-01-05",
            repos
                .iter()
                .map(|r| item(r, "pkg", "1.0.0", "HIGH", true, "2026-01-05"))
                .collect(),
        );
        let mut ci = snap(
            "2026-01-05",
            vec![item(
                "acme/old",
                "other",
                "1.0.0",
                "HIGH",
                true,
                "2026-01-05",
            )],
        );
        let dropped = drop_retired(
            &client,
            &mut [&mut dep, &mut ci],
            &scanned(&["acme/scanned"]),
        )
        .await;
        let expect: BTreeMap<String, Retired> = [
            ("acme/a/svc", Retired::Moved),
            ("acme/gone", Retired::Deleted),
            ("acme/lib/x", Retired::Archived),
            ("acme/old", Retired::Archived),
        ]
        .into_iter()
        .map(|(r, w)| (r.to_string(), w))
        .collect();
        assert_eq!(dropped, expect);
        let left: Vec<&str> = dep.items.iter().map(|i| i.repo.as_str()).collect();
        assert_eq!(
            left,
            [
                "acme/live",
                "acme/flaky",
                "acme/scanned",
                "GitLab runners (2)"
            ],
            "active, unknown (500), scanned and platform entries stay"
        );
        assert!(ci.items.is_empty(), "every snapshot passed in is pruned");
    }

    #[test]
    fn urgent_new_is_none_on_baseline_and_counts_new_advisories() {
        let base = Diff {
            baseline: true,
            ..Default::default()
        };
        assert_eq!(base.urgent_new(), None);
        let d = Diff {
            new: vec![
                item("acme/a", "p", "1", "HIGH", true, "2026-01-05"),
                item("acme/a", "q", "1", "LOW", true, "2026-01-05"),
            ],
            new_advisories: vec![(
                item("acme/b", "r", "1", "CRITICAL", true, "2026-01-05"),
                vec!["X".into()],
            )],
            ..Default::default()
        };
        assert_eq!(d.urgent_new(), Some(2));
    }

    #[test]
    fn platform_entries_are_judged_only_when_the_platform_answered() {
        use super::super::dependencies::PlatformChecked;
        let both = PlatformChecked {
            instance: true,
            runners: true,
        };
        assert!(
            platform_rescanned("GitLab instance (old.example.com)", both),
            "renamed host: judged, not carried"
        );
        assert!(
            platform_rescanned("GitLab runners (3)", both),
            "another runner count: judged"
        );
        assert!(
            !platform_rescanned(
                "GitLab runners (3)",
                PlatformChecked {
                    instance: true,
                    runners: false
                }
            ),
            "no runner list: carried"
        );
        assert!(
            !platform_rescanned("GitLab instance (x)", PlatformChecked::default()),
            "instance unreachable: carried"
        );
        assert!(!platform_rescanned("acme/svc", both));
    }

    #[test]
    fn diff_finds_new_fixed_upgraded_and_carries_age() {
        let prev = snap(
            "2024-10-19",
            vec![
                item("acme/api", "lodash", "4.17.15", "HIGH", true, "2024-09-28"),
                item(
                    "acme/api",
                    "minimist",
                    "0.0.8",
                    "CRITICAL",
                    true,
                    "2024-10-05",
                ),
                item("acme/web", "axios", "0.19.2", "HIGH", true, "2024-10-12"),
                item("acme/gone", "qs", "6.5.2", "HIGH", true, "2024-10-12"),
            ],
        );
        let mut lodash = item("acme/api", "lodash", "4.17.15", "HIGH", true, "2024-10-26");
        lodash.advisories.push("CVE-2099-fresh".into());
        let current = vec![
            lodash,
            item("acme/web", "axios", "0.21.1", "HIGH", true, "2024-10-26"),
            item("acme/web", "vite", "5.2.0", "CRITICAL", true, "2024-10-26"),
        ];
        // acme/gone failed to scan this week.
        let d = diff(
            Some(&prev),
            current,
            "group `acme`",
            &scanned(&["acme/api", "acme/web"]),
        );
        assert!(!d.baseline);
        let new: Vec<_> = d
            .new
            .iter()
            .map(|i| format!("{}@{}", i.package, i.version))
            .collect();
        assert_eq!(new, vec!["axios@0.21.1", "vite@5.2.0"]);
        assert_eq!(d.new_advisories.len(), 1);
        assert_eq!(d.new_advisories[0].1, vec!["CVE-2099-fresh".to_string()]);
        let fixed: Vec<_> = d
            .fixed
            .iter()
            .map(|(i, still)| (i.package.as_str(), still.clone()))
            .collect();
        assert_eq!(
            fixed,
            vec![("minimist", None), ("axios", Some("0.21.1".to_string()))]
        );
        assert_eq!(
            d.carried.len(),
            1,
            "a repo that failed to scan is not fixed"
        );
        assert_eq!(d.carried[0].repo, "acme/gone");
        let lodash = d.open.iter().find(|i| i.package == "lodash").unwrap();
        assert_eq!(lodash.first_seen, "2024-09-28", "age survives across runs");
        assert_eq!(d.open.len(), 4, "3 current + 1 carried");
    }

    #[test]
    fn tooling_repos_rank_below_services() {
        assert!(is_tooling_repo("acme/qa/web-tests"));
        assert!(is_tooling_repo("acme/frontend/boilerplates"));
        assert!(is_tooling_repo("acme/tools/qa-scripts"));
        assert!(!is_tooling_repo("acme/backend/api"));
        let open = vec![
            item(
                "acme/qa/e2e-tests",
                "a",
                "1",
                "CRITICAL",
                true,
                "2024-10-26",
            ),
            item(
                "acme/qa/e2e-tests",
                "b",
                "1",
                "CRITICAL",
                true,
                "2024-10-26",
            ),
            item("acme/backend/api", "c", "1", "CRITICAL", true, "2024-10-26"),
            item("acme/web", "d", "1", "CRITICAL", false, "2024-10-26"),
        ];
        let order: Vec<&str> = rank_repos(&open).iter().map(|r| r.repo).collect();
        // api 10 > tests 2×10×0.3 = 6 > web dev-only 2.5
        assert_eq!(
            order,
            vec!["acme/backend/api", "acme/qa/e2e-tests", "acme/web"]
        );
    }

    #[test]
    fn subject_leads_with_the_change() {
        let d = diff(
            None,
            vec![item("acme/api", "x", "1", "HIGH", true, "2024-10-26")],
            "group `acme`",
            &scanned(&["acme/api"]),
        );
        assert_eq!(
            subject("acme", &d),
            "Dependency CVEs — acme: baseline · 1 open runtime critical/high"
        );
        let prev = snap(
            "2024-10-19",
            vec![item("acme/api", "old", "1", "HIGH", true, "2024-10-12")],
        );
        let d = diff(
            Some(&prev),
            vec![
                item("acme/api", "x", "1", "CRITICAL", true, "2024-10-26"),
                item("acme/api", "y", "1", "HIGH", false, "2024-10-26"),
            ],
            "group `acme`",
            &scanned(&["acme/api"]),
        );
        assert_eq!(
            subject("acme", &d),
            "Dependency CVEs — acme: 1 new critical/high · 1 open runtime critical/high · 1 fixed"
        );
    }

    fn meta(today: &'static str) -> ReportMeta<'static> {
        ReportMeta {
            group: "acme",
            today,
            repos_scanned: 4,
            total_repos: 4,
            unique_deps: 900,
            no_lockfile: vec!["acme/docs".into()],
            unsupported: vec!["acme/ios".into()],
            declared_only: vec!["acme/android".into()],
            infra_files: 3,
            ci_files: 0,
            ci_credentials: Vec::new(),
            ci_variables: Vec::new(),
            variables_unreadable: Vec::new(),
            internal_images: 1,
            warnings: "",
        }
    }

    #[test]
    fn golden_weekly_email() {
        let prev = snap(
            "2024-10-19",
            vec![
                item(
                    "acme/backend/api",
                    "lodash",
                    "4.17.15",
                    "HIGH",
                    true,
                    "2024-09-28",
                ),
                item(
                    "acme/backend/api",
                    "minimist",
                    "0.0.8",
                    "CRITICAL",
                    true,
                    "2024-10-05",
                ),
            ],
        );
        let current = vec![
            item(
                "acme/backend/api",
                "lodash",
                "4.17.15",
                "HIGH",
                true,
                "2024-10-26",
            ),
            item("acme/web", "vite", "5.2.0", "CRITICAL", true, "2024-10-26"),
            item(
                "acme/qa/e2e-tests",
                "pillow",
                "10.3.0",
                "CRITICAL",
                true,
                "2024-10-26",
            ),
            item("acme/web", "<script>", "1", "MEDIUM", false, "2024-10-26"),
        ];
        let d = diff(
            Some(&prev),
            current,
            "group `acme`",
            &scanned(&["acme/backend/api", "acme/web", "acme/qa/e2e-tests"]),
        );
        let html = render_email(&meta("2024-10-26"), &d, true);
        crate::golden::assert_golden("render/dependency_email.html", &html);
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(
            !html.contains("<style"),
            "inline styles only: mail clients strip <style>"
        );
        // Gmail strips the `background:` shorthand (badges went white-on-white);
        // only `background-color` survives.
        assert!(
            !html.contains("background:"),
            "use background-color, never the shorthand"
        );
        assert!(!html.contains("<script>"), "package names are escaped");
        assert!(html.contains("open 4 wk"), "lodash first seen 4 weeks ago");
        assert!(html.contains("Fixed since 2024-10-19"));
        assert!(html.contains("<b>backend/api</b>: minimist 0.0.8"));
        let ranking =
            &html[html.find("Fix first").unwrap()..html.find("What this does not cover").unwrap()];
        assert!(
            ranking.find(">web ").unwrap() < ranking.find(">qa/e2e-tests").unwrap(),
            "services before tooling"
        );
    }

    #[test]
    fn baseline_email_has_no_change_section() {
        let d = diff(
            None,
            vec![item(
                "acme/web",
                "vite",
                "5.2.0",
                "CRITICAL",
                true,
                "2024-10-26",
            )],
            "group `acme`",
            &scanned(&["acme/web"]),
        );
        let html = render_email(&meta("2024-10-26"), &d, false);
        assert!(html.contains("All 1 open findings") || html.contains("all 1 open findings"));
        assert!(
            !html.contains("All open findings"),
            "the body leaves the appendix to the attachment"
        );
        assert!(html.contains("first run — this week is the baseline"));
        assert!(!html.contains("New since"));
    }

    #[test]
    fn end_of_life_findings_become_items_and_diff_like_packages() {
        let f = super::super::infra::InfraFinding {
            repo: "acme/web".into(),
            files: vec!["Dockerfile".into()],
            product: "nodejs".into(),
            version: "16".into(),
            what: "node:16".into(),
            verdict: super::super::infra::Verdict {
                severity: "HIGH",
                note: "16 reached end of life".into(),
                fix: "→ 22".into(),
            },
        };
        let items = items_from_infra(&[f], "2024-10-26");
        assert_eq!(
            (
                items[0].ecosystem.as_str(),
                items[0].package.as_str(),
                items[0].runtime
            ),
            ("end of life", "nodejs", true)
        );
        assert!(is_urgent(&items[0]), "a runtime past end of life is urgent");
        // Next week the image moved to 22: the EOL item is fixed.
        let prev = snap("2024-10-26", items);
        let d = diff(Some(&prev), vec![], "group `acme`", &scanned(&["acme/web"]));
        assert_eq!(d.fixed.len(), 1);
    }

    #[test]
    fn ci_exposure_become_items_keyed_without_the_line() {
        use super::super::ci_exposure::{SecretHit, SecretKind};
        let hit = |line: usize, commented: bool| SecretHit {
            path: ".gitlab-ci.yml".into(),
            line,
            key: "DEPLOY_PASSWORD".into(),
            kind: SecretKind::Assignment,
            commented,
            len: 12,
            fingerprint: 1,
            evidence: super::super::ci_exposure::Evidence::Unclear,
        };
        let scan = |hits: Vec<SecretHit>| super::super::dependencies::RepoScan {
            path: "acme/app".into(),
            ci_exposure: hits,
            ..Default::default()
        };
        let items =
            items_from_ci_exposure(&[scan(vec![hit(30, false), hit(30, false)])], "2024-10-07");
        assert_eq!(items.len(), 1, "one key, one item");
        assert_eq!(
            (
                items[0].ecosystem.as_str(),
                items[0].package.as_str(),
                items[0].version.as_str()
            ),
            ("CI secret", ".gitlab-ci.yml · DEPLOY_PASSWORD", "active")
        );
        assert!(
            is_urgent(&items[0]),
            "a live secret in CI is urgent: it trips the mid-week alert"
        );
        // Moving the line keeps the key; commenting it out lowers it.
        assert_eq!(
            items_from_ci_exposure(&[scan(vec![hit(44, false)])], "x")[0].key(),
            items[0].key()
        );
        let c = &items_from_ci_exposure(&[scan(vec![hit(30, true)])], "x")[0];
        assert_eq!(
            (c.version.as_str(), c.severity.as_str()),
            ("commented out", "MEDIUM")
        );
        assert!(!is_urgent(c));
    }

    #[test]
    fn ci_email_groups_credentials_by_value_and_never_shows_one() {
        use super::super::ci_exposure::{credentials, find_secrets};
        let value: String = "k9".repeat(10);
        let a = find_secrets(
            ".gitlab-ci.yml",
            &format!("variables:\n  STORE_PASSWORD: {value}\n"),
        );
        let b = find_secrets(
            "ci/release.yml",
            &format!("  - export UPLOAD_PASSWORD={value}\n"),
        );
        let mut m = meta("2024-10-21");
        m.ci_credentials = credentials(
            a.iter()
                .map(|h| ("acme/desktop", h))
                .chain(b.iter().map(|h| ("acme/netkit", h))),
        );
        let mut gone = item(
            "acme/web",
            ".gitlab-ci.yml · WEBHOOK_TOKEN",
            "active",
            "HIGH",
            true,
            "2024-10-07",
        );
        gone.ecosystem = "CI secret".into();
        let d = Diff {
            previous_date: Some("2024-10-14".into()),
            fixed: vec![(gone, None)],
            ..Default::default()
        };
        let html = render_ci_email(&m, &d);
        assert!(
            !render_email(&m, &d, true).contains("STORE_PASSWORD"),
            "the dependency email carries none of it"
        );
        assert!(html.contains("1 distinct credentials in 2 places, 1 of them live"));
        assert!(html.contains("STORE_PASSWORD, UPLOAD_PASSWORD"));
        assert!(html.contains("same value in 2 places across 2 repos — one rotation"));
        assert!(html.contains("No longer in the file") && html.contains("WEBHOOK_TOKEN"));
        assert_eq!(
            ci_subject("acme", &d, 1, 0),
            "CI credentials — acme: nothing new live · 1 live · 1 removed"
        );
        assert!(
            !html.contains(&value),
            "no credential value reaches the email"
        );
    }

    #[test]
    fn ci_email_lists_unmasked_variables_grouped_by_value() {
        use super::super::security::unmasked_secret;
        let token: String = "dn5".repeat(10);
        let var = |key: &str, protected: bool| serde_json::json!({"key": key, "value": token, "masked": false, "protected": protected, "variable_type": "env_var", "environment_scope": "*"});
        let scan = |path: &str, v: serde_json::Value| super::super::dependencies::RepoScan {
            path: path.into(),
            variables: Some(unmasked_secret(&v).into_iter().collect()),
            ..Default::default()
        };
        let scans = vec![
            scan("acme/web", var("DNS_API_TOKEN", false)),
            scan("acme/api", var("DNS_API_TOKEN", true)),
        ];
        let mut m = meta("2024-10-21");
        m.ci_variables = variable_groups(&scans);
        m.variables_unreadable = vec!["acme/legacy".into()];
        assert_eq!(
            m.ci_variables.len(),
            1,
            "one token stored twice is one secret"
        );
        let items = items_from_unmasked_variables(&scans, "2024-10-21");
        assert_eq!((items.len(), items[0].severity.as_str()), (2, "MEDIUM"));
        let d = Diff {
            baseline: true,
            open: items,
            ..Default::default()
        };
        let html = render_ci_email(&m, &d);
        assert!(html.contains(
            "1 distinct values in 2 variables; 1 of them readable from unprotected branches"
        ));
        assert!(html.contains("same value in 2 projects") && html.contains("web (unprotected)"));
        assert!(html.contains("variables of 1 repos could not be read"));
        assert!(!html.contains(&token), "no value reaches the email");
    }

    #[test]
    fn snapshots_from_before_the_split_do_not_report_ci_literals_as_fixed() {
        let mut ci = item(
            "acme/app",
            ".gitlab-ci.yml · DEPLOY_PASSWORD",
            "active",
            "HIGH",
            true,
            "2024-10-07",
        );
        ci.ecosystem = CI_LITERAL.into();
        let old = snap(
            "2024-10-14",
            vec![ci, item("acme/app", "x", "1", "HIGH", true, "2024-10-07")],
        );
        let prev = dependency_previous(Some(&serde_json::to_string(&old).unwrap())).unwrap();
        let d = diff(
            Some(&prev),
            vec![item("acme/app", "x", "1", "HIGH", true, "2024-10-21")],
            &old.scope,
            &scanned(&["acme/app"]),
        );
        assert!(
            d.fixed.is_empty(),
            "a CI literal moved to its own email is not a fix"
        );
    }

    #[test]
    fn snapshot_round_trips_through_json() {
        let s = snap(
            "2024-10-19",
            vec![item(
                "acme/api",
                "lodash",
                "4.17.15",
                "HIGH",
                true,
                "2024-09-28",
            )],
        );
        let back: Snapshot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }
}
