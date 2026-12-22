//! dep_report: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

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
    h.push_str(&dormant_note(meta, &d.open, urgent_open));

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
                    repo_cell(meta, &i.repo),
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
                    repo_cell(meta, repo),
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
            repo_cell(meta, r.repo),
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
            repo_cell(meta, &i.repo),
            package_cell(i),
            esc(&advisories_text(&i.advisories, 4)),
            esc(&i.fix)
        ));
        }
        h.push_str("</table>");
    }
    h.push_str(&format!(
        r#"<p style="{MUTED};margin-top:20px">Matched against OSV.dev (GitHub, RustSec, Go, PyPA and other advisory feeds; vendored WordPress components against WPVulnerability). Advisories for one issue are merged; severity is the advisory's own rating, else its CVSS v3 score. "Fix" is the lowest version that resolves every advisory with a published fix — verify it against your changelog before upgrading. Generated by gl-mcp v{}.</p>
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
                repo_cell(meta, &i.repo),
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
                repo_cell(meta, &i.repo),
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
        let groups = meta
            .variables_unreadable
            .iter()
            .filter(|p| p.ends_with(super::super::security::GROUP_SUFFIX))
            .count();
        h.push_str(&format!(
            r#"<div style="{MUTED};margin-top:8px">CI/CD variables of {} repos and {} groups could not be read (the token needs Maintainer on a repo, Owner on a group): not checked.</div>"#,
            meta.variables_unreadable.len() - groups,
            groups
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

/// A repository name for the emails, marked when the repository is dormant
/// (no activity for over a year): still reported, flagged for archiving.
pub(crate) fn repo_cell(meta: &ReportMeta, repo: &str) -> String {
    let name = esc(&short_repo(repo, meta.group));
    match meta.dormant.get(repo) {
        Some(month) => format!(
            r#"{name} <span style="font-size:11px;color:#92400e;background-color:#fef3c7;border-radius:4px;padding:0 4px;white-space:nowrap">dormant · last change {}</span>"#,
            esc(month)
        ),
        None => name,
    }
}

/// One line on how much of the open urgent total sits in dormant repositories.
fn dormant_note(meta: &ReportMeta, open: &[Item], urgent_open: usize) -> String {
    let urgent: Vec<&Item> = open
        .iter()
        .filter(|i| is_urgent(i) && meta.dormant.contains_key(&i.repo))
        .collect();
    if urgent.is_empty() {
        return String::new();
    }
    let repos: BTreeSet<&str> = urgent.iter().map(|i| i.repo.as_str()).collect();
    format!(
        r#"<div style="margin-top:10px;padding:8px 10px;background-color:#fef3c7;border-radius:6px;font-size:13px">{} of the {urgent_open} open runtime critical/high are in {} repos with no activity for over a year (marked <b>dormant</b>). Archive the ones that are retired and they leave this report; any still deployed need the upgrade like the rest.</div>"#,
        urgent.len(),
        repos.len()
    )
}
