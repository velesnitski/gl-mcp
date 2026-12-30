//! Dependency vulnerability audit.
//!
//! Lockfiles are read over the GitLab API (no clone) and every pinned public
//! dependency is matched against OSV.dev — the open vulnerability database that
//! aggregates GitHub, RustSec, Go, PyPA and other advisory feeds, with exact
//! affected-version ranges and fixed versions per ecosystem.
//!
//! Two properties are deliberate:
//! - Only packages from public registries are sent to OSV. Anything resolved from
//!   the GitLab host itself, a git URL, or a local path is an internal package; its
//!   name never leaves the network.
//! - An audit that could not look is an error, not a clean result: an unreachable
//!   OSV fails the tool, and repositories with nothing auditable are listed as such.

use std::collections::{BTreeMap, BTreeSet};

use futures::future::join_all;
use futures::{StreamExt, stream};
use serde_json::{Value, json};

use crate::client::GitLabClient;
use crate::error::{Error, FanOut, Result};

use super::bun_lock;
use super::infra;
use super::npm_roles::{self, Role};

// ─── Ecosystems and lockfiles ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Ecosystem {
    CratesIo,
    Npm,
    Packagist,
    Go,
    PyPI,
    RubyGems,
    Maven,
    /// Swift Package Manager, keyed by repository URL.
    SwiftURL,
    /// Vendored WordPress components, matched against WPVulnerability (ADR 091).
    WordPressPlugin,
    WordPressTheme,
    WordPressCore,
}

impl Ecosystem {
    /// Matched against OSV; WordPress components are not in it.
    pub(crate) fn in_osv(self) -> bool {
        !matches!(
            self,
            Self::WordPressPlugin | Self::WordPressTheme | Self::WordPressCore
        )
    }

    /// The ecosystem name OSV expects (also the report's label).
    pub(crate) fn osv_name(self) -> &'static str {
        match self {
            Self::CratesIo => "crates.io",
            Self::Npm => "npm",
            Self::Packagist => "Packagist",
            Self::Go => "Go",
            Self::PyPI => "PyPI",
            Self::RubyGems => "RubyGems",
            Self::Maven => "Maven",
            Self::SwiftURL => "SwiftURL",
            Self::WordPressPlugin => "WordPress plugin",
            Self::WordPressTheme => "WordPress theme",
            Self::WordPressCore => "WordPress",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockKind {
    CargoLock,
    PackageLock,
    YarnLock,
    PnpmLock,
    /// Bun's text lockfile (ADR 098).
    BunLock,
    /// Bun's old binary lockfile: named in the report, not read.
    BunLockb,
    ComposerLock,
    GoSum,
    /// The build list Go actually selects — preferred over `go.sum`, which keeps a
    /// checksum for every version ever seen in the module graph.
    GoMod,
    /// Swift Package Manager pins.
    SwiftResolved,
    /// Gradle version catalog: declared versions of direct dependencies only.
    GradleCatalog,
    PoetryLock,
    /// uv's lockfile: the same `[[package]]` TOML shape as Poetry's.
    UvLock,
    PipfileLock,
    Requirements,
    GemfileLock,
    GradleLockfile,
    /// Recognised but not auditable against OSV (no CocoaPods feed).
    PodfileLock,
    /// Terraform provider pins; providers are Go modules in OSV.
    TerraformLock,
    /// `build.gradle(.kts)`: literal coordinates of direct dependencies only (ADR 092).
    GradleBuild,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Dep {
    pub ecosystem: Ecosystem,
    pub name: String,
    pub version: String,
}

/// What a lockfile yielded: auditable public dependencies, and how many entries were
/// kept out of the audit because they resolve to internal or non-registry sources.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub deps: Vec<Dep>,
    /// Parallel to `deps`: declared as a development-only dependency.
    pub dev: Vec<bool>,
    pub internal_skipped: usize,
    /// Pinned to a branch or commit rather than a release: nothing to match.
    pub unversioned: usize,
}

impl Parsed {
    fn push(&mut self, ecosystem: Ecosystem, name: &str, version: &str) {
        self.push_dev(ecosystem, name, version, false);
    }

    fn push_dev(&mut self, ecosystem: Ecosystem, name: &str, version: &str, dev: bool) {
        let (name, version) = (name.trim(), version.trim());
        if !name.is_empty() && !version.is_empty() {
            self.deps.push(Dep {
                ecosystem,
                name: name.to_string(),
                version: version.to_string(),
            });
            self.dev.push(dev);
        }
    }
}

// ─── Severity ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum VulnSeverity {
    Critical,
    High,
    Medium,
    Low,
    Unrated,
}

impl VulnSeverity {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Critical => "CRITICAL",
            Self::High => "HIGH",
            Self::Medium => "MEDIUM",
            Self::Low => "LOW",
            Self::Unrated => "UNRATED",
        }
    }

    /// The inverse of [`label`](Self::label).
    pub(crate) fn from_label(label: &str) -> Option<Self> {
        [
            Self::Critical,
            Self::High,
            Self::Medium,
            Self::Low,
            Self::Unrated,
        ]
        .into_iter()
        .find(|s| s.label() == label)
    }

    /// A threshold a caller names: critical, high, medium or low (any case).
    pub(crate) fn parse_threshold(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "critical" => Some(Self::Critical),
            "high" => Some(Self::High),
            "medium" => Some(Self::Medium),
            "low" => Some(Self::Low),
            _ => None,
        }
    }

    fn from_score(score: f64) -> Self {
        match score {
            s if s >= 9.0 => Self::Critical,
            s if s >= 7.0 => Self::High,
            s if s >= 4.0 => Self::Medium,
            s if s > 0.0 => Self::Low,
            _ => Self::Unrated,
        }
    }
}

/// The advisory facts the report shows for one vulnerable dependency.
#[derive(Debug, Clone)]
pub(crate) struct Advisory {
    pub id: String,
    pub cve: Option<String>,
    pub summary: String,
    pub severity: VulnSeverity,
    /// Fixed versions published for this package, in advisory order.
    pub fixed: Vec<String>,
    /// Other ids of the same issue (CVE, GHSA, GO-, RUSTSEC-…).
    pub aliases: Vec<String>,
}

// ─── OSV client ───

/// Batch size OSV accepts per `querybatch` call.
const OSV_BATCH: usize = 1000;

pub(crate) struct Osv {
    http: reqwest::Client,
    base: String,
}

impl Osv {
    /// `OSV_API_URL` points at a mirror (an air-gapped osv.dev instance); default is
    /// the public API.
    pub(crate) fn from_env() -> Result<Self> {
        let base =
            std::env::var("OSV_API_URL").unwrap_or_else(|_| "https://api.osv.dev".to_string());
        let http = crate::client::http_builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| Error::config(format!("OSV client: {e}")))?;
        Ok(Self {
            http,
            base: base.trim_end_matches('/').to_string(),
        })
    }

    /// Vulnerability ids per dependency, in input order.
    async fn query_batch(&self, deps: &[Dep]) -> Result<Vec<Vec<String>>> {
        let mut out = Vec::with_capacity(deps.len());
        for chunk in deps.chunks(OSV_BATCH) {
            let queries: Vec<Value> = chunk
                .iter()
                .map(|d| json!({"package": {"name": d.name, "ecosystem": d.ecosystem.osv_name()}, "version": d.version}))
                .collect();
            let resp = self
                .http
                .post(format!("{}/v1/querybatch", self.base))
                .json(&json!({ "queries": queries }))
                .send()
                .await?;
            if !resp.status().is_success() {
                return Err(Error::other(format!(
                    "OSV query failed: HTTP {}",
                    resp.status()
                )));
            }
            let body: Value = resp.json().await?;
            let results = body["results"].as_array().cloned().unwrap_or_default();
            if results.len() != chunk.len() {
                return Err(Error::other(
                    "OSV returned a result count that does not match the query",
                ));
            }
            out.extend(results.iter().map(|r| {
                r["vulns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["id"].as_str().map(str::to_string))
                    .collect()
            }));
        }
        Ok(out)
    }

    pub(crate) async fn vuln(&self, id: &str) -> Result<Value> {
        let resp = self
            .http
            .get(format!(
                "{}/v1/vulns/{}",
                self.base,
                urlencoding::encode(id)
            ))
            .send()
            .await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(Error::NotFound(format!("{id} is not in OSV")));
        }
        if !resp.status().is_success() {
            return Err(Error::other(format!(
                "OSV lookup failed: HTTP {}",
                resp.status()
            )));
        }
        Ok(resp.json().await?)
    }
}

// ─── Audit ───

/// Lockfiles read per repository at most; monorepos beyond this are reported as capped.
const MAX_LOCKFILES_PER_REPO: usize = 12;
/// Infrastructure files read per repository at most.
/// CI definition files read per repository for secrets (ADR 077).
const MAX_CI_FILES_PER_REPO: usize = 10;
const MAX_INFRA_FILES_PER_REPO: usize = 40;
/// Tree pages (100 entries each) walked per repository.
const TREE_PAGES: usize = 20;
/// When that is not enough: top-level folders walked on their own, and the page
/// budget of each (ADR 092).
const MAX_TOP_DIRS: usize = 100;
const SUBTREE_PAGES: usize = 10;
/// Top-level folders not walked separately: installed dependencies, generated
/// output and media, where no project lockfile lives.
const SKIP_TOP_DIRS: [&str; 14] = [
    "node_modules",
    "vendor",
    "Pods",
    "third_party",
    "wp-admin",
    "wp-includes",
    ".git",
    "assets",
    "images",
    "img",
    "fonts",
    "dist",
    "build",
    "uploads",
];
/// Repositories scanned at once. Bounded; results are put back in target order, so the
/// report is identical to a one-at-a-time scan; GitLab 429s are retried by the client.
const REPO_CONCURRENCY: usize = 16;
/// File downloads in flight within one repository scan.
const FILE_CONCURRENCY: usize = 4;
/// Advisory records fetched from OSV at once.
const ADVISORY_CONCURRENCY: usize = 16;

/// What one repository contributed.
#[derive(Debug, Default)]
pub(crate) struct RepoScan {
    pub path: String,
    /// (lockfile path, dependency count)
    pub lockfiles: Vec<(String, usize)>,
    /// Lockfiles found but not auditable against OSV (e.g. Podfile.lock).
    pub unsupported: Vec<String>,
    /// Gradle version catalogs: declared direct dependencies, not a resolved graph.
    pub declared_only: Vec<String>,
    pub internal_skipped: usize,
    pub unversioned: usize,
    pub capped: bool,
    /// Too large to list in one walk, and a folder walk hit its own budget too:
    /// files deep in that folder may not have been seen (ADR 092).
    pub tree_partial: bool,
    pub deps: Vec<Dep>,
    /// Which lockfile each dependency came from (same order as `deps`).
    pub dep_lockfile: Vec<String>,
    /// Development-only, per dependency (same order as `deps`).
    pub dep_dev: Vec<bool>,
    /// Reached only through build tooling (npm), per dependency (same order as `deps`).
    pub dep_build: Vec<bool>,
    /// Infrastructure files read (Dockerfiles, compose/CI/k8s YAML, Terraform).
    pub infra_files: usize,
    pub infra_capped: bool,
    /// (file, declared version) for images and platform versions.
    pub infra_refs: Vec<(String, infra::InfraRef)>,
    /// (file, image) public images without a version.
    pub unpinned_images: Vec<(String, String)>,
    /// Images from private registries: covered through their own Dockerfiles.
    pub internal_images: usize,
    /// CI definition files read for secrets written into them (ADR 077).
    pub ci_files: usize,
    /// Literal credentials in those files: location, key and length, never a value.
    pub ci_exposure: Vec<super::ci_exposure::SecretHit>,
    /// Unmasked secret CI/CD variables (ADR 080); None when the token may not read
    /// the project's variables: not checked, never "clean".
    pub variables: Option<Vec<super::security::VarHit>>,
}

/// One vulnerable package version, with every advisory against it and every place it
/// is pinned.
#[derive(Debug, Clone)]
pub(crate) struct PackageFinding {
    pub dep: Dep,
    pub advisories: Vec<Advisory>,
    /// "repo:lockfile" locations.
    pub locations: Vec<String>,
    /// Pinned somewhere as a runtime (not dev-only) dependency.
    pub runtime: bool,
    /// Repositories that pin it as a runtime dependency.
    pub runtime_repos: BTreeSet<String>,
    /// Repositories where only build tooling reaches it.
    pub build_repos: BTreeSet<String>,
}

impl PackageFinding {
    /// " · build" / " · dev" suffix for non-runtime packages.
    pub(crate) fn role_suffix(&self) -> &'static str {
        if self.runtime {
            ""
        } else if !self.build_repos.is_empty() {
            " · build"
        } else {
            " · dev"
        }
    }
}

impl PackageFinding {
    pub(crate) fn severity(&self) -> VulnSeverity {
        self.advisories
            .iter()
            .map(|a| a.severity)
            .min()
            .unwrap_or(VulnSeverity::Unrated)
    }
}

/// Everything one audit run gathered, before rendering.
#[derive(Debug, Default)]
pub(crate) struct Audit {
    pub scope: String,
    /// Short name for subjects and titles: the group, "first + N groups", or the
    /// instance host when every top-level group was audited.
    pub name: String,
    pub total_repos: usize,
    pub scans: Vec<RepoScan>,
    /// The groups above those repositories, path `group/*`: only `variables` is set.
    pub group_scans: Vec<RepoScan>,
    pub unique_deps: usize,
    pub findings: Vec<PackageFinding>,
    /// End-of-life findings: base images, platform versions, the GitLab instance.
    pub infra: Vec<infra::InfraFinding>,
    /// The platform answered this run — instance version, runner list — so its
    /// previous findings can be judged fixed even when nothing is reported now.
    pub platform: PlatformChecked,
    /// Path → last activity date (YYYY-MM-DD), to mark dormant repositories.
    pub last_activity: BTreeMap<String, String>,
    /// Partial-failure notes (some repos or advisories could not be fetched).
    pub warnings: String,
}

impl Audit {
    /// Everything that can hold CI/CD variables: repositories, then their groups.
    pub(crate) fn variable_scans(&self) -> impl Iterator<Item = &RepoScan> {
        self.scans.iter().chain(&self.group_scans)
    }
}

/// Platform pseudo-repositories: findings about the GitLab instance and its
/// runners, named "<kind> (<detail>)". One definition for writer and reader.
pub(crate) const PLATFORM_INSTANCE: &str = "GitLab instance";
pub(crate) const PLATFORM_RUNNERS: &str = "GitLab runners";

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct PlatformChecked {
    pub instance: bool,
    pub runners: bool,
}

/// Scan lockfiles and match them against OSV. Shared by the MCP tool and the
/// weekly report CLI, so both see exactly the same findings.
/// `group_path` as given: named groups, or `*` (every top-level group) with
/// `-name` exclusions. Pure, so the expansion rules are testable without GitLab.
#[derive(Debug, PartialEq)]
pub(crate) struct GroupSpec {
    pub all: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

impl GroupSpec {
    pub(crate) fn parse(spec: &str) -> Self {
        let mut out = GroupSpec {
            all: false,
            include: Vec::new(),
            exclude: Vec::new(),
        };
        for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if part == "*" {
                out.all = true;
            } else if let Some(x) = part.strip_prefix('-') {
                out.exclude.push(x.trim().to_string());
            } else {
                out.include.push(part.to_string());
            }
        }
        out
    }

    /// Groups to audit: the named ones, plus every listed top-level group when
    /// `*`, minus exclusions; deduplicated, order kept.
    pub(crate) fn select(&self, top_level: impl Iterator<Item = String>) -> Vec<String> {
        let mut seen = BTreeSet::new();
        self.include
            .iter()
            .cloned()
            .chain(top_level.filter(|_| self.all))
            .filter(|g| !self.exclude.iter().any(|x| x.eq_ignore_ascii_case(g)))
            .filter(|g| seen.insert(g.to_lowercase()))
            .collect()
    }

    /// Scope label (compared week to week by the email's diff) and short name.
    /// For `*` the label does not list the groups: a group appearing later is new
    /// coverage, reported as new findings, not a reason to restart the baseline.
    pub(crate) fn label(&self, groups: &[String], host: &str) -> (String, String) {
        if self.all {
            let mut label = "all top-level groups".to_string();
            if !self.exclude.is_empty() {
                let mut x = self.exclude.clone();
                x.sort();
                label.push_str(" except ");
                label.push_str(
                    &x.iter()
                        .map(|g| format!("`{g}`"))
                        .collect::<Vec<_>>()
                        .join(", "),
                );
            }
            let name = if host.is_empty() {
                "all groups".to_string()
            } else {
                host.to_string()
            };
            return (label, name);
        }
        match groups {
            [one] => (format!("group `{one}`"), one.clone()),
            [first, rest @ ..] => (
                format!(
                    "groups {}",
                    groups
                        .iter()
                        .map(|g| format!("`{g}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                format!(
                    "{first} + {} group{}",
                    rest.len(),
                    if rest.len() == 1 { "" } else { "s" }
                ),
            ),
            [] => (String::new(), String::new()),
        }
    }
}

/// Where to upgrade a package to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpgradeTarget {
    /// The lowest version fixing every advisory that has a fix; `None` when none has.
    pub version: Option<String>,
    /// That version crosses a major version (for 0.x, a minor one).
    pub major: bool,
    /// Advisories with no fixed version above the current one.
    pub unfixed: usize,
}

impl UpgradeTarget {
    pub(crate) fn label(&self) -> String {
        let unfixed = match self.unfixed {
            0 => String::new(),
            1 => "1 advisory has no fix yet".to_string(),
            n => format!("{n} advisories have no fix yet"),
        };
        match (&self.version, self.unfixed) {
            (None, _) => "no fix yet".to_string(),
            (Some(v), 0) if self.major => format!("→ {v} (major upgrade)"),
            (Some(v), 0) => format!("→ {v}"),
            (Some(v), _) if self.major => format!("→ {v} (major upgrade; {unfixed})"),
            (Some(v), _) => format!("→ {v} ({unfixed})"),
        }
    }
}

#[cfg(test)]
mod concurrency_tests;
#[cfg(test)]
mod tests;

mod build_files;
mod fetch;
mod logic;
mod render;
mod wordpress;
pub use self::fetch::*;
pub(crate) use self::logic::*;
pub(crate) use self::render::*;
pub(crate) use self::wordpress::*;
