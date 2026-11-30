//! spec: report rendering (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Render the cross-platform rollup. Pure — unit-tested without the network.
pub(super) fn render_sweep(rows: &[SweepRow], summary_only: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    out.push(format!(
        "# Cross-platform spec-drift sweep — {} platforms",
        rows.len()
    ));
    out.push(String::new());
    out.push(
        "| Platform | Version | Cleanup | Drift | Stale | Undoc | Secrets | In-sync |".to_string(),
    );
    out.push(
        "|----------|---------|---------|-------|-------|-------|---------|---------|".to_string(),
    );
    for r in rows {
        if let Some(e) = &r.error {
            out.push(format!("| {} | failed: {} | | | | | | |", r.label, e));
        } else {
            let undoc = if r.approx {
                format!("{}~", r.undoc)
            } else {
                r.undoc.to_string()
            };
            out.push(format!(
                "| {} | {} | {} | {} | {} | {} | {} ({} hc) | {} |",
                r.label,
                r.version,
                r.cleanup,
                r.drift,
                r.stale,
                undoc,
                r.secrets,
                r.hardcoded,
                r.in_sync
            ));
        }
    }
    if rows.iter().any(|r| r.error.is_none() && r.approx) {
        out.push(String::new());
        out.push("`~` = reverse-drift search-harvested (namespace-gated, lower bound); pass a `routes_file` per platform for a precise count.".to_string());
    }

    if summary_only {
        return out.join("\n");
    }

    // Needs-attention: platforms with actionable findings.
    let flagged: Vec<&SweepRow> = rows
        .iter()
        .filter(|r| {
            r.error.is_none()
                && (r.cleanup > 0
                    || r.drift > 0
                    || r.hardcoded > 0
                    || r.version.starts_with("STALE"))
        })
        .collect();
    if !flagged.is_empty() {
        out.push(String::new());
        out.push("## Needs attention".to_string());
        for r in flagged {
            let mut notes: Vec<String> = Vec::new();
            if r.version.starts_with("STALE") {
                notes.push(format!("version {}", r.version));
            }
            if r.cleanup > 0 {
                notes.push(format!("{} cleanup-debt", r.cleanup));
            }
            if r.drift > 0 {
                notes.push(format!("{} drift", r.drift));
            }
            if r.hardcoded > 0 {
                notes.push(format!("{} hardcoded secret(s)", r.hardcoded));
            }
            out.push(format!("- **{}**: {}", r.label, notes.join(", ")));
        }
    }

    // Totals across platforms that audited successfully.
    let ok: Vec<&SweepRow> = rows.iter().filter(|r| r.error.is_none()).collect();
    let sum = |f: fn(&SweepRow) -> usize| ok.iter().map(|r| f(r)).sum::<usize>();
    out.push(String::new());
    out.push("## Totals".to_string());
    out.push(format!(
        "Across {} platforms: {} cleanup-debt, {} drift, {} stale-doc, {} undocumented, {} secrets ({} hardcoded).",
        ok.len(),
        sum(|r| r.cleanup),
        sum(|r| r.drift),
        sum(|r| r.stale),
        sum(|r| r.undoc),
        sum(|r| r.secrets),
        sum(|r| r.hardcoded),
    ));
    let failed = rows.len() - ok.len();
    if failed > 0 {
        out.push(format!(
            "{failed} platform(s) failed to audit — see the table."
        ));
    }

    out.join("\n")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_report(
    project_id: &str,
    search_ref: &str,
    web_url: &str,
    doc_version: Option<&str>,
    latest_tag: Option<&str>,
    version_verdict: VersionVerdict,
    audits: &[RouteAudit],
    secrets: &[SecretAudit],
    undocumented: &[(String, u64, String)],
    harvest_mode: &str,
    changes: Option<&(String, Vec<String>)>,
    summary_only: bool,
) -> String {
    let count = |v: Verdict| audits.iter().filter(|a| a.verdict == v).count();
    let cleanup = count(Verdict::CleanupDebt);
    let drift = count(Verdict::Drift);
    let stale = count(Verdict::StaleDoc);
    let in_sync = count(Verdict::InSync);
    let review = count(Verdict::NeedsReview);
    let hardcoded = secrets
        .iter()
        .filter(|s| !s.hardcoded_in.is_empty())
        .count();

    if summary_only {
        let secrets_note = if secrets.is_empty() {
            String::new()
        } else {
            format!(
                "; {} secrets ({hardcoded} hardcoded in code)",
                secrets.len()
            )
        };
        let undoc_note = if undocumented.is_empty() {
            String::new()
        } else {
            format!("; {} undocumented", undocumented.len())
        };
        return format!(
            "{project_id}: version {}; {cleanup} cleanup-debt, {drift} drift, {stale} stale-doc, {in_sync} in-sync, {review} need-review (of {} routes){secrets_note}{undoc_note}.",
            match version_verdict {
                VersionVerdict::InSync => "in-sync",
                VersionVerdict::DocBehind => "STALE",
                VersionVerdict::DocAhead => "ahead",
                VersionVerdict::Unknown => "unknown",
            },
            audits.len(),
        );
    }

    let hit_link = |file: &str, line: u64| -> String {
        if web_url.is_empty() {
            format!("`{file}:{line}`")
        } else {
            format!("[`{file}:{line}`]({web_url}/-/blob/{search_ref}/{file}#L{line})")
        }
    };

    let mut out: Vec<String> = Vec::new();
    out.push(format!("# Spec-drift audit — {project_id}"));
    out.push(format!(
        "Ref `{search_ref}` · {} routes parsed from spec",
        audits.len()
    ));
    out.push(String::new());
    out.push("## Version".to_string());
    out.push(version_line(doc_version, latest_tag, version_verdict));

    // Changes since the previous audit (only when a prior snapshot existed).
    if let Some((since, lines)) = changes {
        out.push(String::new());
        out.push(format!("## Changes since last audit ({since})"));
        if lines.is_empty() {
            out.push("No changes.".to_string());
        } else {
            for l in lines {
                out.push(format!("- {l}"));
            }
        }
    }

    let section = |out: &mut Vec<String>, v: Verdict, title: &str, blurb: &str, show_hits: bool| {
        let rows: Vec<&RouteAudit> = audits.iter().filter(|a| a.verdict == v).collect();
        if rows.is_empty() {
            return;
        }
        out.push(String::new());
        out.push(format!("## {title} ({}) — {blurb}", rows.len()));
        for a in rows {
            let mut line = format!("- `{}`", a.route.path);
            if !a.route.label.is_empty() && a.route.label != a.route.path {
                let _ = write!(line, " ({})", a.route.label);
            }
            if show_hits && !a.hits.is_empty() {
                let links: Vec<String> = a.hits.iter().map(|(f, l)| hit_link(f, *l)).collect();
                let _ = write!(line, " → {}", links.join(", "));
            }
            out.push(line);
        }
    };

    section(
        &mut out,
        Verdict::CleanupDebt,
        "Cleanup debt",
        "spec flags for removal, still wired in code",
        true,
    );
    section(
        &mut out,
        Verdict::Drift,
        "Drift",
        "spec lists as active, missing from code",
        false,
    );
    section(
        &mut out,
        Verdict::StaleDoc,
        "Stale doc rows",
        "flagged for removal and already gone — safe to delete from the spec",
        false,
    );
    section(
        &mut out,
        Verdict::NeedsReview,
        "Needs review",
        "path too generic to match reliably — check by hand",
        false,
    );

    // Security: secrets pasted into the spec. Hardcoded-in-code first (worse).
    if !secrets.is_empty() {
        out.push(String::new());
        out.push(format!(
            "## Security ({}) — secrets in the spec doc",
            secrets.len()
        ));
        out.push(
            "Secret material in an org-readable doc. Rotate and restrict access; values below are masked."
                .to_string(),
        );
        let mut ordered: Vec<&SecretAudit> = secrets.iter().collect();
        ordered.sort_by_key(|s| s.hardcoded_in.is_empty()); // hardcoded (false) first
        for s in ordered {
            let kind = s.finding.kind.label();
            if s.hardcoded_in.is_empty() {
                out.push(format!(
                    "- `{}` [{kind}] — doc-only leak; rotate the secret and restrict the doc.",
                    s.finding.masked
                ));
            } else {
                let loc = s
                    .hardcoded_in
                    .iter()
                    .map(|(f, l)| hit_link(f, *l))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push(format!(
                    "- `{}` [{kind}] — **also hardcoded in code** at {loc}; rotate AND remove from code.",
                    s.finding.masked
                ));
            }
        }
    }

    // Reverse drift: endpoints in code that the spec never documented.
    if !undocumented.is_empty() {
        out.push(String::new());
        out.push(format!(
            "## Undocumented endpoints ({}) — in code, not in the spec",
            undocumented.len()
        ));
        if harvest_mode == "search" {
            out.push("Harvested by search within documented namespaces; pass `routes_file` (the file that defines the routes) for full coverage including new namespaces.".to_string());
        }
        for (path, line, file) in undocumented {
            out.push(format!("- `{path}` → {}", hit_link(file, *line)));
        }
    }

    out.push(String::new());
    out.push(format!("## In sync ({in_sync})"));
    let synced: Vec<&RouteAudit> = audits
        .iter()
        .filter(|a| a.verdict == Verdict::InSync)
        .collect();
    for a in synced {
        out.push(format!("- `{}`", a.route.path));
    }

    out.join("\n")
}

/// Render the audit as a clickable dark-theme HTML report (matches the AI-adoption
/// report house style: summary cards → anchors, GitLab file links, Export PDF).
pub(super) fn render_html(o: &AuditOutcome) -> String {
    use crate::tools::reports::{EXPORT_BUTTON, PRINT_CSS, htmlescape as esc};
    let date_str = chrono::Utc::now().format("%A, %d %B %Y").to_string();
    let version = env!("CARGO_PKG_VERSION");
    let pid = esc(&o.project_id);

    let blob = |file: &str, line: u64| -> String {
        if o.web_url.is_empty() {
            format!("<code>{}:{}</code>", esc(file), line)
        } else {
            format!(
                "<a href=\"{}/-/blob/{}/{}#L{}\"><code>{}:{}</code></a>",
                esc(&o.web_url),
                esc(&o.search_ref),
                esc(file),
                line,
                esc(file),
                line
            )
        }
    };

    let count = |v: Verdict| o.audits.iter().filter(|a| a.verdict == v).count();
    let cleanup = count(Verdict::CleanupDebt);
    let drift = count(Verdict::Drift);
    let stale = count(Verdict::StaleDoc);
    let in_sync = count(Verdict::InSync);
    let review = count(Verdict::NeedsReview);
    let hardcoded = o
        .secrets
        .iter()
        .filter(|s| !s.hardcoded_in.is_empty())
        .count();
    let by =
        |v: Verdict| -> Vec<&RouteAudit> { o.audits.iter().filter(|a| a.verdict == v).collect() };

    let (vclass, vword) = match o.version_verdict {
        VersionVerdict::InSync => ("g", "in sync"),
        VersionVerdict::DocBehind => ("r", "STALE"),
        VersionVerdict::DocAhead => ("y", "ahead"),
        VersionVerdict::Unknown => ("gr", "unknown"),
    };

    let mut h = String::new();
    h.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"UTF-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n");
    let _ = writeln!(h, "<title>Spec-drift audit — {pid} — {date_str}</title>");
    h.push_str("<style>\n");
    h.push_str(SPEC_STYLE);
    h.push_str(PRINT_CSS);
    h.push_str("\n@media print{a{border-bottom:none !important;color:inherit !important}}\n</style>\n</head>\n<body>\n");
    h.push_str(EXPORT_BUTTON);
    h.push_str(AUTO_OPEN_SCRIPT);

    let _ = writeln!(h, "<h1>Spec-drift audit — {pid}</h1>");
    let _ = writeln!(
        h,
        "<div class=\"sub\">Ref <code>{}</code> &middot; {} routes parsed from spec &middot; {date_str}</div>",
        esc(&o.search_ref),
        o.audits.len()
    );

    // Summary cards.
    h.push_str("<div class=\"grid\">\n");
    let _ = writeln!(
        h,
        "<div class=\"card\"><div class=\"card-t\">Version</div><div class=\"card-v {vclass}\"><a href=\"#version\">{vword}</a></div><div class=\"card-s\">spec vs latest tag</div></div>"
    );
    let card = |title: &str, n: usize, cls: &str, href: &str, sub: &str| -> String {
        format!(
            "<div class=\"card\"><div class=\"card-t\">{title}</div><div class=\"card-v {cls}\"><a href=\"{href}\">{n}</a></div><div class=\"card-s\">{sub}</div></div>\n"
        )
    };
    h.push_str(&card(
        "Cleanup debt",
        cleanup,
        if cleanup > 0 { "y" } else { "g" },
        "#cleanup",
        "flagged, still in code",
    ));
    h.push_str(&card(
        "Drift",
        drift,
        if drift > 0 { "y" } else { "g" },
        "#drift",
        "active, missing",
    ));
    h.push_str(&card("Stale doc", stale, "gr", "#stale", "flagged & gone"));
    h.push_str(&card(
        "Undocumented",
        o.undocumented.len(),
        if o.undocumented.is_empty() { "g" } else { "y" },
        "#undocumented",
        "in code, not in spec",
    ));
    h.push_str(&card(
        "Secrets",
        o.secrets.len(),
        if hardcoded > 0 {
            "r"
        } else if o.secrets.is_empty() {
            "g"
        } else {
            "y"
        },
        "#security",
        &format!("{hardcoded} hardcoded"),
    ));
    h.push_str("</div>\n");

    // Version.
    h.push_str("<h2 id=\"version\">Version</h2>\n");
    let vcls = if o.version_verdict == VersionVerdict::DocBehind {
        "risk"
    } else if o.version_verdict == VersionVerdict::InSync {
        "ok"
    } else {
        "warn"
    };
    let _ = writeln!(
        h,
        "<div class=\"issue {vcls}\"><b>spec <code>{}</code> &middot; latest tag <code>{}</code></b><div class=\"m\">{}</div></div>",
        esc(o.doc_version.as_deref().unwrap_or("?")),
        esc(o.latest_tag.as_deref().unwrap_or("none")),
        match o.version_verdict {
            VersionVerdict::InSync => "In sync.",
            VersionVerdict::DocBehind => "Spec is stale — refresh it to the shipped version.",
            VersionVerdict::DocAhead =>
                "Spec is ahead of the latest tag — unreleased, or tags lag.",
            VersionVerdict::Unknown => "Could not compare.",
        }
    );

    // Changes since last audit.
    if let Some((since, lines)) = &o.changes {
        let _ = writeln!(
            h,
            "<h2 id=\"changes\">Changes since last audit ({})</h2>",
            esc(since)
        );
        if lines.is_empty() {
            h.push_str("<div class=\"issue ok\"><div class=\"m\">No changes.</div></div>\n");
        } else {
            for l in lines {
                let _ = writeln!(
                    h,
                    "<div class=\"issue\"><div class=\"m\">{}</div></div>",
                    esc(l)
                );
            }
        }
    }

    // Route-drift sections.
    let route_section = |h: &mut String,
                         id: &str,
                         title: &str,
                         blurb: &str,
                         cls: &str,
                         rows: &[&RouteAudit],
                         show_hits: bool| {
        if rows.is_empty() {
            return;
        }
        let _ = writeln!(h, "<h2 id=\"{id}\">{title} ({})</h2>", rows.len());
        let _ = writeln!(h, "<p class=\"sub\">{blurb}</p>");
        for a in rows {
            let label = if !a.route.label.is_empty() && a.route.label != a.route.path {
                format!(" <span class=\"gr\">({})</span>", esc(&a.route.label))
            } else {
                String::new()
            };
            let hits = if show_hits && !a.hits.is_empty() {
                let links: Vec<String> = a.hits.iter().map(|(f, l)| blob(f, *l)).collect();
                format!("<div class=\"m\">{}</div>", links.join(", "))
            } else {
                String::new()
            };
            let _ = writeln!(
                h,
                "<div class=\"issue {cls}\"><b><code>{}</code></b>{label}{hits}</div>",
                esc(&a.route.path)
            );
        }
    };
    route_section(
        &mut h,
        "cleanup",
        "Cleanup debt",
        "Spec flags these for removal, but they're still wired in code.",
        "warn",
        &by(Verdict::CleanupDebt),
        true,
    );
    route_section(
        &mut h,
        "drift",
        "Drift",
        "Spec lists these as active, but they're missing from code.",
        "warn",
        &by(Verdict::Drift),
        false,
    );
    route_section(
        &mut h,
        "stale",
        "Stale doc rows",
        "Flagged for removal and already gone — safe to delete from the spec.",
        "ok",
        &by(Verdict::StaleDoc),
        false,
    );

    // Reverse drift.
    if !o.undocumented.is_empty() {
        let _ = writeln!(
            h,
            "<h2 id=\"undocumented\">Undocumented endpoints ({})</h2>",
            o.undocumented.len()
        );
        let blurb = if o.harvest_mode == "search" {
            "In code, not in the spec. Harvested by search within documented namespaces — pass a routes file for full coverage."
        } else {
            "In code, not in the spec — shadow surface that escaped the doc."
        };
        let _ = writeln!(h, "<p class=\"sub\">{blurb}</p>");
        h.push_str("<table>\n<tr><th>Endpoint</th><th>Location</th></tr>\n");
        for (path, line, file) in &o.undocumented {
            let _ = writeln!(
                h,
                "<tr><td><code>{}</code></td><td>{}</td></tr>",
                esc(path),
                blob(file, *line)
            );
        }
        h.push_str("</table>\n");
    }

    // Security.
    if !o.secrets.is_empty() {
        let _ = writeln!(h, "<h2 id=\"security\">Security ({})</h2>", o.secrets.len());
        h.push_str("<p class=\"sub\">Secret material in an org-readable doc. Rotate and restrict access; values are masked.</p>\n");
        let mut ordered: Vec<&SecretAudit> = o.secrets.iter().collect();
        ordered.sort_by_key(|s| s.hardcoded_in.is_empty());
        for s in ordered {
            let kind = s.finding.kind.label();
            if s.hardcoded_in.is_empty() {
                let _ = writeln!(
                    h,
                    "<div class=\"issue warn\"><b><code>{}</code> [{kind}]</b><div class=\"m\">Doc-only leak — rotate the secret and restrict the doc.</div></div>",
                    esc(&s.finding.masked)
                );
            } else {
                let loc = s
                    .hardcoded_in
                    .iter()
                    .map(|(f, l)| blob(f, *l))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(
                    h,
                    "<div class=\"issue risk\"><b><code>{}</code> [{kind}]</b><div class=\"m\">Also hardcoded in code at {loc} — rotate AND remove from code.</div></div>",
                    esc(&s.finding.masked)
                );
            }
        }
    }

    // Needs review.
    let review_rows = by(Verdict::NeedsReview);
    if !review_rows.is_empty() {
        let _ = writeln!(h, "<h2 id=\"review\">Needs review ({review})</h2>");
        h.push_str("<p class=\"sub\">Path too generic to match reliably — check by hand.</p>\n");
        for a in &review_rows {
            let _ = writeln!(
                h,
                "<div class=\"issue\"><b><code>{}</code></b> <span class=\"gr\">({})</span></div>",
                esc(&a.route.path),
                esc(&a.route.label)
            );
        }
    }

    // In sync (collapsible).
    let synced = by(Verdict::InSync);
    let _ = writeln!(
        h,
        "<details id=\"insync\"><summary>In sync ({in_sync})</summary>"
    );
    for a in &synced {
        let _ = writeln!(h, "<div><code>{}</code></div>", esc(&a.route.path));
    }
    h.push_str("</details>\n");

    let _ = write!(
        h,
        "\n<footer>gl-mcp v{version} &middot; {date_str}</footer>\n</body>\n</html>"
    );
    h
}

/// HTML head (dark theme + print CSS + export button + auto-open script),
/// shared by the spec-audit HTML reports. `title` is caller-escaped.
pub(super) fn html_head(title: &str) -> String {
    use crate::tools::reports::{EXPORT_BUTTON, PRINT_CSS};
    let mut h = String::new();
    h.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"UTF-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n");
    let _ = write!(h, "<title>{title}</title>\n<style>\n");
    h.push_str(SPEC_STYLE);
    h.push_str(PRINT_CSS);
    h.push_str("\n@media print{a{border-bottom:none !important;color:inherit !important}}\n</style>\n</head>\n<body>\n");
    h.push_str(EXPORT_BUTTON);
    h.push_str(AUTO_OPEN_SCRIPT);
    h
}

/// Cross-team HTML rollup: summary cards, a clickable team table, needs-attention,
/// and a collapsible per-team detail block (version, drift, stale, undocumented
/// with GitLab links, secrets). `None` outcome = that team failed to audit.
pub(super) fn render_sweep_html(teams: &[(String, Option<AuditOutcome>)]) -> String {
    use crate::tools::reports::htmlescape as esc;
    let date_str = chrono::Utc::now().format("%A, %d %B %Y").to_string();
    let version = env!("CARGO_PKG_VERSION");
    let count = |o: &AuditOutcome, v: Verdict| o.audits.iter().filter(|a| a.verdict == v).count();
    let hc = |o: &AuditOutcome| {
        o.secrets
            .iter()
            .filter(|s| !s.hardcoded_in.is_empty())
            .count()
    };
    let anchor_of = |label: &str| -> String {
        label
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect()
    };
    let vshort = |v: VersionVerdict| match v {
        VersionVerdict::DocBehind => "STALE",
        VersionVerdict::InSync => "in-sync",
        VersionVerdict::DocAhead => "ahead",
        VersionVerdict::Unknown => "unknown",
    };
    let blob = |web_url: &str, search_ref: &str, file: &str, line: u64| -> String {
        if web_url.is_empty() {
            format!("<code>{}:{}</code>", esc(file), line)
        } else {
            format!(
                "<a href=\"{}/-/blob/{}/{}#L{}\"><code>{}:{}</code></a>",
                esc(web_url),
                esc(search_ref),
                esc(file),
                line,
                esc(file),
                line
            )
        }
    };

    let oks: Vec<(&String, &AuditOutcome)> = teams
        .iter()
        .filter_map(|(l, o)| o.as_ref().map(|x| (l, x)))
        .collect();
    let tot_drift: usize = oks.iter().map(|(_, o)| count(o, Verdict::Drift)).sum();
    let tot_stale: usize = oks.iter().map(|(_, o)| count(o, Verdict::StaleDoc)).sum();
    let tot_undoc: usize = oks.iter().map(|(_, o)| o.undocumented.len()).sum();
    let tot_secrets: usize = oks.iter().map(|(_, o)| o.secrets.len()).sum();
    let tot_hc: usize = oks.iter().map(|(_, o)| hc(o)).sum();
    let stale_ver = oks
        .iter()
        .filter(|(_, o)| o.version_verdict == VersionVerdict::DocBehind)
        .count();

    let mut h = html_head(&format!("Cross-team spec-drift report — {date_str}"));
    let _ = write!(
        h,
        "<h1>Cross-team spec-drift report</h1>\n<div class=\"sub\">{} teams &middot; {date_str}</div>\n",
        teams.len()
    );

    // Summary cards.
    let card = |t: &str, v: String, cls: &str, sub: &str| {
        format!(
            "<div class=\"card\"><div class=\"card-t\">{t}</div><div class=\"card-v {cls}\">{v}</div><div class=\"card-s\">{sub}</div></div>\n"
        )
    };
    h.push_str("<div class=\"grid\">\n");
    h.push_str(&card("Teams", teams.len().to_string(), "b", "audited"));
    h.push_str(&card(
        "Stale versions",
        stale_ver.to_string(),
        if stale_ver > 0 { "r" } else { "g" },
        "spec behind tag",
    ));
    h.push_str(&card(
        "Drift",
        tot_drift.to_string(),
        if tot_drift > 0 { "y" } else { "g" },
        "active, missing",
    ));
    h.push_str(&card(
        "Stale doc",
        tot_stale.to_string(),
        "gr",
        "flagged & gone",
    ));
    h.push_str(&card(
        "Undocumented",
        tot_undoc.to_string(),
        if tot_undoc > 0 { "y" } else { "g" },
        "in code, not in spec",
    ));
    h.push_str(&card(
        "Secrets",
        tot_secrets.to_string(),
        if tot_hc > 0 {
            "r"
        } else if tot_secrets > 0 {
            "y"
        } else {
            "g"
        },
        &format!("{tot_hc} hardcoded"),
    ));
    h.push_str("</div>\n");

    // Cross-team table.
    h.push_str("<h2>By team</h2>\n<table>\n<tr><th>Team</th><th>Version</th><th>Cleanup</th><th>Drift</th><th>Stale</th><th>Undoc</th><th>Secrets</th><th>In-sync</th></tr>\n");
    let mut approx_seen = false;
    for (label, o) in teams {
        match o {
            None => {
                let _ = writeln!(
                    h,
                    "<tr><td><b>{}</b></td><td class=\"r\">failed to audit</td><td></td><td></td><td></td><td></td><td></td><td></td></tr>",
                    esc(label)
                );
            }
            Some(o) => {
                if o.harvest_mode == "search" {
                    approx_seen = true;
                }
                let undoc = if o.harvest_mode == "search" {
                    format!("{}~", o.undocumented.len())
                } else {
                    o.undocumented.len().to_string()
                };
                let vcls = match o.version_verdict {
                    VersionVerdict::DocBehind => "r",
                    VersionVerdict::InSync => "g",
                    VersionVerdict::DocAhead => "y",
                    VersionVerdict::Unknown => "gr",
                };
                let _ = writeln!(
                    h,
                    "<tr><td><b><a href=\"#{}\">{}</a></b></td><td class=\"{vcls}\">{}</td><td>{}</td><td>{}</td><td>{}</td><td>{undoc}</td><td>{} ({} hc)</td><td>{}</td></tr>",
                    anchor_of(label),
                    esc(label),
                    vshort(o.version_verdict),
                    count(o, Verdict::CleanupDebt),
                    count(o, Verdict::Drift),
                    count(o, Verdict::StaleDoc),
                    o.secrets.len(),
                    hc(o),
                    count(o, Verdict::InSync)
                );
            }
        }
    }
    h.push_str("</table>\n");
    if approx_seen {
        h.push_str("<p class=\"sub\"><code>~</code> = reverse-drift search-harvested (namespace-gated lower bound); pass a routes file per team for a precise count.</p>\n");
    }

    // Needs attention.
    let flagged: Vec<(&String, &AuditOutcome)> = oks
        .iter()
        .copied()
        .filter(|(_, o)| {
            count(o, Verdict::CleanupDebt) > 0
                || count(o, Verdict::Drift) > 0
                || o.version_verdict == VersionVerdict::DocBehind
                || hc(o) > 0
        })
        .collect();
    if !flagged.is_empty() {
        h.push_str("<h2>Needs attention</h2>\n");
        for (label, o) in flagged {
            let mut notes: Vec<String> = Vec::new();
            if o.version_verdict == VersionVerdict::DocBehind {
                notes.push("version stale".to_string());
            }
            let d = count(o, Verdict::Drift);
            if d > 0 {
                notes.push(format!("{d} drift"));
            }
            let c = count(o, Verdict::CleanupDebt);
            if c > 0 {
                notes.push(format!("{c} cleanup-debt"));
            }
            if hc(o) > 0 {
                notes.push(format!("{} hardcoded secret(s)", hc(o)));
            }
            let _ = writeln!(
                h,
                "<div class=\"issue warn\"><b><a href=\"#{}\">{}</a></b><div class=\"m\">{}</div></div>",
                anchor_of(label),
                esc(label),
                notes.join(", ")
            );
        }
    }

    // Per-team detail.
    for (label, o) in teams {
        let Some(o) = o else { continue };
        let _ = writeln!(
            h,
            "<details id=\"{}\"><summary>{} — {} routes, {} undocumented</summary>",
            anchor_of(label),
            esc(label),
            o.audits.len(),
            o.undocumented.len()
        );
        let _ = writeln!(
            h,
            "<div class=\"m\">Version: spec <code>{}</code> vs tag <code>{}</code> ({})</div>",
            esc(o.doc_version.as_deref().unwrap_or("?")),
            esc(o.latest_tag.as_deref().unwrap_or("none")),
            vshort(o.version_verdict)
        );
        let routes_of = |v: Verdict| -> String {
            o.audits
                .iter()
                .filter(|x| x.verdict == v)
                .map(|x| format!("<code>{}</code>", esc(&x.route.path)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let drift = routes_of(Verdict::Drift);
        if !drift.is_empty() {
            let _ = writeln!(
                h,
                "<div class=\"m\"><b>Drift (active, missing):</b> {drift}</div>"
            );
        }
        let stale = routes_of(Verdict::StaleDoc);
        if !stale.is_empty() {
            let _ = writeln!(h, "<div class=\"m\"><b>Stale doc rows:</b> {stale}</div>");
        }
        if !o.undocumented.is_empty() {
            let _ = writeln!(
                h,
                "<div class=\"m\"><b>Undocumented endpoints ({}):</b></div>",
                o.undocumented.len()
            );
            for (p, line, file) in o.undocumented.iter().take(15) {
                let _ = writeln!(
                    h,
                    "<div class=\"m\">&middot; <code>{}</code> &rarr; {}</div>",
                    esc(p),
                    blob(&o.web_url, &o.search_ref, file, *line)
                );
            }
            if o.undocumented.len() > 15 {
                let _ = writeln!(
                    h,
                    "<div class=\"m\">&hellip; and {} more</div>",
                    o.undocumented.len() - 15
                );
            }
        }
        if !o.secrets.is_empty() {
            let secs = o
                .secrets
                .iter()
                .map(|s| {
                    format!(
                        "<code>{}</code>{}",
                        esc(&s.finding.masked),
                        if s.hardcoded_in.is_empty() {
                            ""
                        } else {
                            " (hardcoded)"
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(
                h,
                "<div class=\"m\"><b>Secrets ({}):</b> {secs}</div>",
                o.secrets.len()
            );
        }
        h.push_str("</details>\n");
    }

    let _ = write!(
        h,
        "\n<footer>gl-mcp v{version} &middot; {date_str}</footer>\n</body>\n</html>"
    );
    h
}
