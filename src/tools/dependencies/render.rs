//! dependencies: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Start of the report line that rolls vulnerable packages up by worst advisory.
/// Headless `--fail-on` reads the counts back from it (ADR 090), so the wording is
/// shared, not repeated.
pub(crate) const SEVERITY_ROLLUP: &str = "Vulnerable packages by worst advisory: ";
/// The report's two "no vulnerable package" sentences.
pub(crate) const NO_VULNERABILITIES: &str = "No known vulnerabilities in the pinned versions.";
pub(crate) const NOTHING_AUDITABLE: &str = "No auditable dependencies found";

/// Vulnerable packages at or above `threshold` in a full audit report (not the
/// `summary_only` line), read from the severity roll-up. Unrated packages never
/// count. `None` when the text is not a full report: the caller must fail closed.
pub(crate) fn vulnerable_at_or_above(report: &str, threshold: VulnSeverity) -> Option<usize> {
    let lines = || report.lines().map(str::trim);
    if let Some(rollup) = lines().find_map(|l| l.strip_prefix(SEVERITY_ROLLUP)) {
        let mut n = 0;
        for part in rollup.split(" · ") {
            let (label, count) = part.trim().rsplit_once(' ')?;
            let sev = VulnSeverity::from_label(label)?;
            let count: usize = count.parse().ok()?;
            if sev <= threshold {
                n += count;
            }
        }
        return Some(n);
    }
    lines()
        .any(|l| l == NO_VULNERABILITIES || l.starts_with(NOTHING_AUDITABLE))
        .then_some(0)
}

/// One line per scope, for sweeps: counts and the packages to fix first.
pub(crate) fn render_dependency_summary(
    scope: &str,
    scans: &[RepoScan],
    unique_deps: usize,
    findings: &[PackageFinding],
) -> String {
    let mut f = findings.to_vec();
    order_findings(&mut f);
    let runtime_crit_high = f
        .iter()
        .filter(|x| x.runtime && x.severity() <= VulnSeverity::High)
        .count();
    let top: Vec<String> = f
        .iter()
        .take(5)
        .map(|x| {
            format!(
                "{}@{} ({}, {} adv.)",
                x.dep.name,
                x.dep.version,
                x.severity().label(),
                x.advisories.len()
            )
        })
        .collect();
    format!(
        "{scope}: {} repos, {unique_deps} packages, {} vulnerable ({runtime_crit_high} runtime CRITICAL/HIGH). Top: {}",
        scans.len(),
        f.len(),
        if top.is_empty() {
            "–".to_string()
        } else {
            top.join("; ")
        }
    )
}

/// The audit report. Pure: ordering, roll-up, upgrade targets, coverage notes and the
/// "nothing to audit" cases are verified on plain values.
pub(crate) fn render_dependency_audit(
    scope: &str,
    total_repos: usize,
    scans: &[RepoScan],
    unique_deps: usize,
    mut findings: Vec<PackageFinding>,
    infra: &[infra::InfraFinding],
    min_severity: Option<VulnSeverity>,
) -> String {
    order_findings(&mut findings);
    let lockfiles: usize = scans.iter().map(|s| s.lockfiles.len()).sum();
    let advisories: usize = findings.iter().map(|f| f.advisories.len()).sum();
    let mut by_sev: BTreeMap<VulnSeverity, usize> = BTreeMap::new();
    for f in &findings {
        *by_sev.entry(f.severity()).or_default() += 1;
    }
    let runtime = findings.iter().filter(|f| f.runtime).count();
    let build = findings
        .iter()
        .filter(|f| f.role_suffix() == " · build")
        .count();
    let mut out = vec![
        format!("# Dependency vulnerability audit — {scope}"),
        String::new(),
        format!(
            "**{} repo(s) scanned** of {total_repos} · **{lockfiles} lockfile(s)** · **{unique_deps} distinct packages** · **{} vulnerable** ({runtime} runtime, {build} build tooling, {} dev-only) · {advisories} distinct advisories",
            scans.len(),
            findings.len(),
            findings.len() - runtime - build
        ),
    ];
    if !findings.is_empty() {
        out.push(format!(
            "{SEVERITY_ROLLUP}{}",
            by_sev
                .iter()
                .map(|(s, n)| format!("{} {n}", s.label()))
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    out.push(String::new());
    let shown: Vec<&PackageFinding> = findings
        .iter()
        .filter(|f| min_severity.is_none_or(|min| f.severity() <= min))
        .collect();
    if findings.is_empty() {
        out.push(if unique_deps == 0 {
            format!("{NOTHING_AUDITABLE} — see coverage below; this is not a clean bill of health.")
        } else {
            NO_VULNERABILITIES.to_string()
        });
    } else {
        if let Some(min) = min_severity {
            out.push(format!(
                "_Showing {} of {} vulnerable packages ({} and above)._\n",
                shown.len(),
                findings.len(),
                min.label()
            ));
        }
        out.push("| Severity | Package | Advisories | Fix | Where |".to_string());
        out.push("|----------|---------|------------|-----|-------|".to_string());
        const MAX_ROWS: usize = 120;
        for f in shown.iter().take(MAX_ROWS) {
            let ids: Vec<String> = f
                .advisories
                .iter()
                .map(|a| a.cve.clone().unwrap_or_else(|| a.id.clone()))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let ids_text = if ids.len() > 4 {
                format!("{} +{} more", ids[..4].join(", "), ids.len() - 4)
            } else {
                ids.join(", ")
            };
            let headline = &f.advisories[0];
            let fix = upgrade_target(&f.dep.version, &f.advisories).label();
            let where_ = match f.locations.len() {
                0 => "–".to_string(),
                1 => f.locations[0].clone(),
                n => format!("{} +{} more", f.locations[0], n - 1),
            };
            out.push(format!(
                "| {} | {}@{} ({}){} | {} — {}: {} | {fix} | {where_} |",
                f.severity().label(),
                f.dep.name,
                f.dep.version,
                f.dep.ecosystem.osv_name(),
                f.role_suffix(),
                f.advisories.len(),
                ids_text,
                headline.summary.replace('|', "/"),
            ));
        }
        if shown.len() > MAX_ROWS {
            out.push(format!(
                "\n_{} more packages not shown — narrow to a project or raise min_severity._",
                shown.len() - MAX_ROWS
            ));
        }
    }

    if !infra.is_empty() {
        out.push(String::new());
        out.push("## Infrastructure: end of life".to_string());
        out.push(String::new());
        out.push("| Severity | Where | What | Status | Fix |".to_string());
        out.push("|----------|-------|------|--------|-----|".to_string());
        for f in infra {
            let where_ = match f.files.as_slice() {
                [] => f.repo.clone(),
                [one] => format!("{}:{one}", f.repo),
                [one, rest @ ..] => format!("{}:{one} +{} more", f.repo, rest.len()),
            };
            out.push(format!(
                "| {} | {} | {} ({} {}) | {} | {} |",
                f.verdict.severity,
                where_.replace('|', "/"),
                f.what.replace('|', "/"),
                f.product,
                f.version,
                f.verdict.note.replace('|', "/"),
                f.verdict.fix
            ));
        }
    }

    let secrets: Vec<(&str, &super::super::ci_exposure::SecretHit)> = scans
        .iter()
        .flat_map(|s| s.ci_exposure.iter().map(move |h| (s.path.as_str(), h)))
        .collect();
    if !secrets.is_empty() {
        out.push(String::new());
        out.push("## Secrets in CI files".to_string());
        out.push(String::new());
        out.push("Credentials written into CI definitions: readable by everyone with access to the repository and kept in git history. Values are never shown. Rotate first, then move each to a masked, protected CI variable.".to_string());
        out.push(String::new());
        let creds = super::super::ci_exposure::credentials(secrets.iter().copied());
        let shared = creds.iter().filter(|c| c.places.len() > 1).count();
        out.push(format!(
            "{} distinct credentials in {} places{}. Rows with the same # hold the same value: one rotation covers them all.",
            creds.len(),
            secrets.len(),
            if shared > 0 { format!(", {shared} copied into more than one place") } else { String::new() }
        ));
        out.push(String::new());
        out.push("| # | Severity | Where | Key | How | Length |".to_string());
        out.push("|---|----------|-------|-----|-----|--------|".to_string());
        for (repo, h) in secrets {
            let n = creds
                .iter()
                .position(|c| {
                    c.places
                        .iter()
                        .any(|p| p.0 == repo && p.1 == h.path && p.2 == h.line)
                })
                .map_or(0, |i| i + 1);
            out.push(format!(
                "| {n} | {} | {repo}:{}:{} | {} | {}{}{} | {} |",
                if h.high() { "HIGH" } else { "MEDIUM" },
                h.path,
                h.line,
                if h.key == "-" { "—" } else { &h.key },
                h.kind.describe(),
                h.evidence
                    .note()
                    .map(|n| format!("; {n}"))
                    .unwrap_or_default(),
                if h.commented { " (commented out)" } else { "" },
                h.len
            ));
        }
    }

    // Coverage: what could not be audited is part of the answer.
    let no_lockfile: Vec<&str> = scans
        .iter()
        .filter(|s| s.lockfiles.is_empty() && s.unsupported.is_empty() && s.infra_files == 0)
        .map(|s| s.path.as_str())
        .collect();
    let unsupported: Vec<String> = scans
        .iter()
        .flat_map(|s| s.unsupported.iter().map(move |f| format!("{}:{f}", s.path)))
        .collect();
    let declared: Vec<String> = scans
        .iter()
        .flat_map(|s| {
            s.declared_only
                .iter()
                .map(move |f| format!("{}:{f}", s.path))
        })
        .collect();
    let capped: Vec<&str> = scans
        .iter()
        .filter(|s| s.capped)
        .map(|s| s.path.as_str())
        .collect();
    let partial: Vec<&str> = scans
        .iter()
        .filter(|s| s.tree_partial)
        .map(|s| s.path.as_str())
        .collect();
    let internal: usize = scans.iter().map(|s| s.internal_skipped).sum();
    let unversioned: usize = scans.iter().map(|s| s.unversioned).sum();
    let infra_files: usize = scans.iter().map(|s| s.infra_files).sum();
    let internal_images: usize = scans.iter().map(|s| s.internal_images).sum();
    let mut notes: Vec<String> = Vec::new();
    if !no_lockfile.is_empty() {
        notes.push(format!(
            "- **No supported lockfile** ({}): {} — dependencies there are not pinned, so they cannot be audited.",
            no_lockfile.len(),
            no_lockfile.join(", ")
        ));
    }
    if !unsupported.is_empty() {
        notes.push(format!(
            "- **Not auditable against OSV** ({}): {} — no advisory feed for that ecosystem, or a binary lockfile (`bun install --save-text-lockfile` turns `bun.lockb` into one that can be read).",
            unsupported.len(),
            unsupported.join(", ")
        ));
    }
    if !declared.is_empty() {
        notes.push(format!(
            "- **Direct dependencies only** ({}): {} — a version catalog or build script declares direct dependencies; transitive ones need a `gradle.lockfile`.",
            declared.len(),
            declared.join(", ")
        ));
    }
    if !capped.is_empty() {
        notes.push(format!(
            "- **Lockfiles capped at {MAX_LOCKFILES_PER_REPO}** in: {} — audit those projects individually.",
            capped.join(", ")
        ));
    }
    if !partial.is_empty() {
        notes.push(format!(
            "- **Very large trees** ({}): {} — walked folder by folder; files deep inside the largest folders may not have been seen.",
            partial.len(),
            partial.join(", ")
        ));
    }
    if internal > 0 {
        notes.push(format!(
            "- {internal} internal or non-registry dependencies (GitLab-hosted, git or path sources) were kept out of the query and not audited."
        ));
    }
    if unversioned > 0 {
        notes.push(format!(
            "- {unversioned} dependencies are pinned to a branch, commit or range rather than a release, so they could not be matched."
        ));
    }
    if infra_files > 0 {
        notes.push(format!(
            "- {infra_files} infrastructure files read (Dockerfiles, compose/CI/Kubernetes YAML, Terraform) for image and platform versions; {internal_images} images from private registries were not checked — their bases are covered through their own Dockerfiles."
        ));
    }
    if scans.len() < total_repos {
        notes.push(format!(
            "- {} of {total_repos} repos were not scanned: beyond `max_projects` (the most recently active come first) or unreadable — see any warning above.",
            total_repos - scans.len()
        ));
    }
    if !notes.is_empty() {
        out.push(String::new());
        out.push("## Coverage".to_string());
        out.extend(notes);
    }
    out.push(String::new());
    out.push(
        "_Matched against OSV.dev (GitHub, RustSec, Go, PyPA and other advisory feeds; vendored WordPress components against WPVulnerability). Only exact pinned versions are checked; advisories for the same issue are merged; severity is the advisory's own rating, else its CVSS v3 base score. Go is read from `go.mod` (the selected build list), not `go.sum`. Images, Terraform-declared platforms and the GitLab instance are checked against endoflife.date support dates. npm roles come from reachability: a package reached only through build tools (webpack, babel, vite…) is build tooling even when declared under `dependencies`._"
            .to_string(),
    );
    out.join("\n")
}

pub(crate) fn render_vulnerability(v: &Value) -> String {
    let id = v["id"].as_str().unwrap_or("?");
    let aliases: Vec<&str> = v["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut out = vec![format!("# {id} — {}", osv_severity(v).label())];
    if !aliases.is_empty() {
        out.push(format!("**Aliases:** {}", aliases.join(", ")));
    }
    if let Some(s) = v["summary"].as_str() {
        out.push(format!("**Summary:** {s}"));
    }
    if let Some(p) = v["published"].as_str() {
        out.push(format!("**Published:** {}", p.get(..10).unwrap_or(p)));
    }
    out.push(String::new());
    out.push("| Ecosystem | Package | Fixed in |".to_string());
    out.push("|-----------|---------|----------|".to_string());
    for affected in v["affected"].as_array().into_iter().flatten().take(20) {
        let pkg = &affected["package"];
        let fixed: Vec<&str> = affected["ranges"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|r| r["events"].as_array().into_iter().flatten())
            .filter_map(|e| e["fixed"].as_str())
            .collect();
        out.push(format!(
            "| {} | {} | {} |",
            pkg["ecosystem"].as_str().unwrap_or("?"),
            pkg["name"].as_str().unwrap_or("?"),
            if fixed.is_empty() {
                "no fix yet".to_string()
            } else {
                fixed.join(", ")
            }
        ));
    }
    if let Some(d) = v["details"].as_str() {
        out.push(String::new());
        out.push(d.chars().take(1500).collect());
    }
    let refs: Vec<&str> = v["references"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["url"].as_str())
        .take(5)
        .collect();
    if !refs.is_empty() {
        out.push(String::new());
        out.push("**References:**".to_string());
        out.extend(refs.iter().map(|r| format!("- {r}")));
    }
    out.join("\n")
}
