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

/// Credentials written into CI files (ADR 077), as items: they get the same new /
/// fixed / open-for-N-weeks treatment as packages. The key omits the line number, so
/// an edit above the secret does not make it "new"; commenting it out does change
/// it (active → commented), which reads as one fixed and one new, lower item.
/// Ecosystem label of CI-file literals. They have their own email and snapshot
/// (ADR 079) and never appear in the dependency email.
pub(crate) const CI_LITERAL: &str = "CI secret";

/// Ecosystem label of unmasked secret CI/CD variables (ADR 080): CI-literal email only.
pub(crate) const CI_VARIABLE: &str = "CI variable";

/// One value stored in unmasked CI/CD variables, and every place it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VarGroup {
    pub keys: Vec<String>,
    /// (repository, environment scope, protected), sorted.
    pub places: Vec<(String, String, bool)>,
    pub kind: super::security::VarKind,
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

/// One repository's open findings, scored for "fix first".
#[derive(Debug)]
pub(crate) struct RepoRank<'a> {
    pub repo: &'a str,
    pub tooling: bool,
    pub score: f64,
    pub items: Vec<&'a Item>,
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

// ─── HTML ───
// Inline styles throughout: Gmail strips <style> blocks, and this is read in mail.

const SEV_COLORS: [(&str, &str); 5] = [
    ("CRITICAL", "#b91c1c"),
    ("HIGH", "#c2410c"),
    ("MEDIUM", "#a16207"),
    ("LOW", "#4b5563"),
    ("UNRATED", "#6b7280"),
];

const TH: &str = "text-align:left;padding:6px 8px;border-bottom:2px solid #e5e7eb;font-size:12px;color:#6b7280;font-weight:600";
const TD: &str =
    "padding:6px 8px;border-bottom:1px solid #f3f4f6;font-size:13px;vertical-align:top";
const H2: &str = "font-size:17px;margin:28px 0 8px;color:#111827";
const MUTED: &str = "color:#6b7280;font-size:12px";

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
    /// Repositories with no activity for over a year → month of their last change.
    /// Still reported (they may be deployed); marked so readers can archive them.
    pub dormant: BTreeMap<String, String>,
    pub warnings: &'a str,
}

/// No activity for longer than this marks a repository dormant in the emails.
pub(crate) const DORMANT_DAYS: i64 = 365;

/// Repositories whose last activity is more than `DORMANT_DAYS` before `today`,
/// with the month of that activity ("2022-01"). Unparseable dates are skipped.
pub(crate) fn dormant_repos(
    last_activity: &BTreeMap<String, String>,
    today: &str,
) -> BTreeMap<String, String> {
    let Ok(today) = chrono::NaiveDate::parse_from_str(today, "%Y-%m-%d") else {
        return BTreeMap::new();
    };
    last_activity
        .iter()
        .filter_map(|(repo, at)| {
            let d = chrono::NaiveDate::parse_from_str(at, "%Y-%m-%d").ok()?;
            ((today - d).num_days() > DORMANT_DAYS).then(|| (repo.clone(), at[..7].to_string()))
        })
        .collect()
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
            dormant: dormant_repos(&audit.last_activity, today),
            warnings: &audit.warnings,
        }
    }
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
mod tests;

mod fetch;
mod logic;
mod render;
pub use self::fetch::*;
pub(crate) use self::logic::*;
pub(crate) use self::render::*;
