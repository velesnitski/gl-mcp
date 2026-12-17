//! WordPress plugins, themes and core committed into a repository (ADR 091).
//!
//! They are vendored as plain files, not lockfile entries, and OSV has no WordPress
//! feed, so they are found by path, versioned from their own headers and matched
//! against WPVulnerability (keyless, aggregates the CVE, Wordfence and Patchstack
//! records). Their findings join the OSV ones: one report, one diff.
//!
//! Only slugs and core versions are sent. A deployed site already publishes them in
//! every page (`/wp-content/plugins/<slug>/…`), so nothing new leaves the network.

use super::*;

/// Component files read per repository at most.
pub(crate) const MAX_WP_FILES_PER_REPO: usize = 120;
/// Header bytes read for a version: WordPress itself reads the first 8 KiB.
const HEADER_BYTES: usize = 8192;

/// The file that carries a component's version, and what kind it is. Any prefix
/// before `wp-content/` or `wp-includes/` is allowed (sites kept in a subdirectory).
pub(crate) fn wp_component(path: &str) -> Option<Ecosystem> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        [.., "wp-includes", "version.php"] => Some(Ecosystem::WordPressCore),
        [.., "wp-content", "plugins", slug, file] if *file == format!("{slug}.php") => {
            Some(Ecosystem::WordPressPlugin)
        }
        [.., "wp-content", "themes", _, "style.css"] => Some(Ecosystem::WordPressTheme),
        _ => None,
    }
}

/// Site roots ("" or "site/") seen in a tree, from any WordPress marker. The tree
/// walk is capped and a WordPress install is large, so the component folders are
/// listed directly from these roots rather than found in the walk.
pub(crate) fn wp_roots<'a>(paths: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    const MARKERS: [&str; 5] = [
        "wp-admin",
        "wp-content",
        "wp-includes",
        "wp-config.php",
        "wp-config-sample.php",
    ];
    paths
        .filter_map(|p| {
            let parts: Vec<&str> = p.split('/').collect();
            let i = parts.iter().position(|s| MARKERS.contains(s))?;
            Some(parts[..i].iter().map(|s| format!("{s}/")).collect())
        })
        .collect()
}

/// The component's name and version from its file: the folder slug and the
/// `Version:` header, or `wordpress` and `$wp_version` for core.
pub(crate) fn wp_dep(path: &str, eco: Ecosystem, text: &str) -> Option<Dep> {
    let head = text.get(..HEADER_BYTES.min(text.len())).unwrap_or(text);
    let (name, version) = if eco == Ecosystem::WordPressCore {
        let v = head
            .lines()
            .find_map(|l| l.trim().strip_prefix("$wp_version"))?
            .split(['\'', '"'])
            .nth(1)?;
        ("wordpress".to_string(), v)
    } else {
        let slug = path.rsplit('/').nth(1)?;
        let v = head.lines().find_map(|l| {
            let l = l.trim_start_matches([' ', '\t', '*', '#', '/']);
            l.strip_prefix("Version:").map(str::trim)
        })?;
        (slug.to_string(), v)
    };
    let version = version.split_whitespace().next()?.to_string();
    Some(Dep {
        ecosystem: eco,
        name,
        version,
    })
}

/// Whether `version` falls in an advisory's range. No bounds (core records, which are
/// per version already) means affected.
fn in_range(op: &Value, version: &str) -> bool {
    let check = |bound: &str, oper: &str| {
        let Some(b) = op[bound].as_str().filter(|b| !b.is_empty()) else {
            return true;
        };
        let ord = compare_versions(version, b);
        match op[oper].as_str().unwrap_or("") {
            "lt" => ord.is_lt(),
            "le" => ord.is_le(),
            "gt" => ord.is_gt(),
            "ge" => ord.is_ge(),
            _ => true,
        }
    };
    check("max_version", "max_operator") && check("min_version", "min_operator")
}

/// The advisories in one WPVulnerability answer that affect `version`.
pub(crate) fn wp_advisories(data: &Value, version: &str) -> Vec<Advisory> {
    data["vulnerability"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| in_range(&v["operator"], version))
        .map(|v| {
            let sources: Vec<&Value> = v["source"].as_array().into_iter().flatten().collect();
            let aliases: Vec<String> = sources
                .iter()
                .filter_map(|s| s["id"].as_str().map(str::to_string))
                .collect();
            let cve = aliases.iter().find(|a| a.starts_with("CVE-")).cloned();
            // CVE, else a named id (EUVD-…), else a short tag of the record: the
            // feed's own ids are long hashes no reader can use.
            let id = cve
                .clone()
                .or_else(|| {
                    aliases
                        .iter()
                        .find(|a| {
                            a.contains('-') && a.starts_with(|c: char| c.is_ascii_uppercase())
                        })
                        .cloned()
                })
                .unwrap_or_else(|| {
                    let u = v["uuid"].as_str().unwrap_or("?");
                    format!("WPV-{}", u.get(..8).unwrap_or(u))
                });
            let aliases: Vec<String> = aliases.into_iter().filter(|a| a.contains('-')).collect();
            // A titled source reads better than the range-only record name.
            let summary = sources
                .iter()
                .filter_map(|s| s["name"].as_str())
                .find(|n| !n.starts_with("CVE-"))
                .or_else(|| v["name"].as_str())
                .unwrap_or("")
                .chars()
                .take(120)
                .collect();
            let score = v["impact"]["cvss"]["score"]
                .as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);
            let op = &v["operator"];
            let fixed = match (op["max_operator"].as_str(), op["max_version"].as_str()) {
                (Some("lt"), Some(f)) if op["unfixed"].as_str() != Some("1") => vec![f.to_string()],
                _ => Vec::new(),
            };
            Advisory {
                id,
                cve,
                summary,
                severity: VulnSeverity::from_score(score),
                fixed,
                aliases,
            }
        })
        .collect()
}

pub(crate) struct WpVuln {
    http: reqwest::Client,
    base: String,
}

impl WpVuln {
    /// `WPVULN_API_URL` points at a mirror; default is the public API.
    pub(crate) fn from_env() -> Result<Self> {
        let base = std::env::var("WPVULN_API_URL")
            .unwrap_or_else(|_| "https://www.wpvulnerability.net".to_string());
        let http = crate::client::http_builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| Error::config(format!("WPVulnerability client: {e}")))?;
        Ok(Self {
            http,
            base: base.trim_end_matches('/').to_string(),
        })
    }

    /// Advisories affecting one component. Plugin and theme records cover every
    /// version and are filtered here; core is asked per version.
    pub(crate) async fn advisories(&self, dep: &Dep) -> Result<Vec<Advisory>> {
        let path = match dep.ecosystem {
            Ecosystem::WordPressPlugin => format!("plugin/{}", urlencoding::encode(&dep.name)),
            Ecosystem::WordPressTheme => format!("theme/{}", urlencoding::encode(&dep.name)),
            _ => format!("core/{}", urlencoding::encode(&dep.version)),
        };
        let resp = self
            .http
            .get(format!("{}/{path}/", self.base))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(Error::other(format!(
                "WPVulnerability lookup failed: HTTP {}",
                resp.status()
            )));
        }
        let body: Value = resp.json().await?;
        Ok(wp_advisories(&body["data"], &dep.version))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_components_by_path() {
        let p = Ecosystem::WordPressPlugin;
        assert_eq!(
            wp_component("wp-content/plugins/sample-cache/sample-cache.php"),
            Some(p)
        );
        assert_eq!(
            wp_component("site/wp-content/plugins/sample-cache/sample-cache.php"),
            Some(p)
        );
        assert_eq!(
            wp_component("wp-content/plugins/sample-cache/inc/other.php"),
            None
        );
        assert_eq!(
            wp_component("wp-content/plugins/sample-cache/other.php"),
            None
        );
        assert_eq!(
            wp_component("wp-content/themes/sample-theme/style.css"),
            Some(Ecosystem::WordPressTheme)
        );
        assert_eq!(
            wp_component("wp-includes/version.php"),
            Some(Ecosystem::WordPressCore)
        );
        assert_eq!(wp_component("vendor/sample/version.php"), None);
    }

    #[test]
    fn finds_site_roots_from_any_marker() {
        let paths = [
            "README.md",
            "wp-admin/about.php",
            "site/wp-config.php",
            "lib/wpx/a",
        ];
        let roots: Vec<String> = wp_roots(paths.into_iter()).into_iter().collect();
        assert_eq!(roots, vec!["".to_string(), "site/".to_string()]);
        assert!(wp_roots(["src/main.rs"].into_iter()).is_empty());
    }

    #[test]
    fn reads_versions_from_headers() {
        let plugin = "<?php\n/**\n * Plugin Name: Sample Cache\n * Version: 1.2.3.1\n */";
        let d = wp_dep(
            "wp-content/plugins/sample-cache/sample-cache.php",
            Ecosystem::WordPressPlugin,
            plugin,
        )
        .unwrap();
        assert_eq!(
            (d.name.as_str(), d.version.as_str()),
            ("sample-cache", "1.2.3.1")
        );
        let theme = "/*\nTheme Name: Sample\nVersion: 2.0\n*/";
        let d = wp_dep(
            "wp-content/themes/sample/style.css",
            Ecosystem::WordPressTheme,
            theme,
        )
        .unwrap();
        assert_eq!(d.version, "2.0");
        let core = "<?php\n$wp_version = '6.1.1';\n";
        let d = wp_dep("wp-includes/version.php", Ecosystem::WordPressCore, core).unwrap();
        assert_eq!(
            (d.name.as_str(), d.version.as_str()),
            ("wordpress", "6.1.1")
        );
        assert!(wp_dep("x/x.php", Ecosystem::WordPressPlugin, "<?php // no header").is_none());
    }

    fn record(max: &str, oper: &str, score: &str) -> Value {
        json!({"uuid": "u1", "name": "Sample [sample] < x",
            "operator": {"min_version": null, "min_operator": null,
                         "max_version": max, "max_operator": oper, "unfixed": "0"},
            "source": [{"id": "CVE-2000-0001", "name": "CVE-2000-0001"},
                       {"id": "abc", "name": "Sample < 2.0 - Remote Code Execution"}],
            "impact": {"cvss": {"score": score}}})
    }

    #[test]
    fn matches_ranges_and_maps_advisories() {
        let data =
            json!({"vulnerability": [record("2.0", "lt", "9.8"), record("1.0", "lt", "5.0")]});
        let a = wp_advisories(&data, "1.5");
        assert_eq!(a.len(), 1, "only the < 2.0 record applies to 1.5");
        assert_eq!(a[0].cve.as_deref(), Some("CVE-2000-0001"));
        assert_eq!(a[0].severity, VulnSeverity::Critical);
        assert_eq!(a[0].fixed, vec!["2.0".to_string()]);
        assert!(a[0].summary.contains("Remote Code Execution"));
        assert!(
            wp_advisories(&data, "2.0").is_empty(),
            "the fixed version is clean"
        );
        assert_eq!(
            wp_advisories(&json!({"vulnerability": null}), "1.0").len(),
            0
        );
        let le = json!({"vulnerability": [record("2.0", "le", "4.0")]});
        assert_eq!(wp_advisories(&le, "2.0")[0].fixed, Vec::<String>::new());
        // Core records carry no range: the per-version answer applies as is.
        let core = json!({"vulnerability": [{"operator": null, "source": []}]});
        assert_eq!(wp_advisories(&core, "6.1.1").len(), 1);
    }

    #[test]
    fn wordpress_is_not_sent_to_osv() {
        assert!(!Ecosystem::WordPressPlugin.in_osv());
        assert!(Ecosystem::Packagist.in_osv());
    }
}
