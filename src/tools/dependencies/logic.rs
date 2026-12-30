//! dependencies: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Which lockfile a path is, by file name. Vendored trees are ignored: their
/// lockfiles describe someone else's project.
pub(crate) fn lockfile_kind(path: &str) -> Option<LockKind> {
    if path.split('/').any(|seg| {
        matches!(
            seg,
            "node_modules" | "vendor" | ".git" | "third_party" | "fixtures" | "testdata"
        )
    }) {
        return None;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    Some(match name {
        "Cargo.lock" => LockKind::CargoLock,
        "package-lock.json" | "npm-shrinkwrap.json" => LockKind::PackageLock,
        "yarn.lock" => LockKind::YarnLock,
        "pnpm-lock.yaml" => LockKind::PnpmLock,
        "bun.lock" => LockKind::BunLock,
        "bun.lockb" => LockKind::BunLockb,
        "composer.lock" => LockKind::ComposerLock,
        "go.sum" => LockKind::GoSum,
        "go.mod" => LockKind::GoMod,
        "Package.resolved" => LockKind::SwiftResolved,
        "libs.versions.toml" => LockKind::GradleCatalog,
        "poetry.lock" => LockKind::PoetryLock,
        "uv.lock" => LockKind::UvLock,
        "build.gradle" | "build.gradle.kts" => LockKind::GradleBuild,
        "Pipfile.lock" => LockKind::PipfileLock,
        "Gemfile.lock" => LockKind::GemfileLock,
        "gradle.lockfile" => LockKind::GradleLockfile,
        "Podfile.lock" => LockKind::PodfileLock,
        ".terraform.lock.hcl" => LockKind::TerraformLock,
        n if n.starts_with("requirements") && n.ends_with(".txt") => LockKind::Requirements,
        _ => return None,
    })
}

/// True when a resolved URL or source string points somewhere private: the GitLab
/// host, a git checkout, or a local path.
pub(super) fn is_internal_source(source: &str, internal_host: &str) -> bool {
    let s = source.trim();
    !s.is_empty()
        && ((!internal_host.is_empty() && s.contains(internal_host))
            || s.starts_with("git+")
            || s.starts_with("git:")
            || s.starts_with("file:")
            || s.starts_with("link:")
            || s.starts_with("path+")
            || s.ends_with(".git"))
}

/// Parse a lockfile into auditable dependencies. Never fails: an unreadable file
/// yields nothing, and the report counts it as a lockfile with no packages.
pub(crate) fn parse_lockfile(kind: LockKind, text: &str, internal_host: &str) -> Parsed {
    let mut p = Parsed::default();
    match kind {
        LockKind::CargoLock | LockKind::PoetryLock | LockKind::UvLock => {
            let eco = if kind == LockKind::CargoLock {
                Ecosystem::CratesIo
            } else {
                Ecosystem::PyPI
            };
            let Ok(doc) = text.parse::<toml::Table>() else {
                return p;
            };
            for pkg in doc
                .get("package")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                let get = |k: &str| pkg.get(k).and_then(|v| v.as_str()).unwrap_or("");
                let source = get("source");
                // Cargo: workspace members have no source; only registry crates are public.
                if kind == LockKind::CargoLock && !source.starts_with("registry+") {
                    if !source.is_empty() {
                        p.internal_skipped += 1;
                    }
                    continue;
                }
                // uv: only registry packages are public; the project itself and its
                // workspace members are `virtual`/`editable`, git or path sources.
                if kind == LockKind::UvLock {
                    let registry = pkg
                        .get("source")
                        .and_then(|s| s.get("registry"))
                        .and_then(|u| u.as_str())
                        .unwrap_or("");
                    if registry.is_empty() || is_internal_source(registry, internal_host) {
                        p.internal_skipped += 1;
                        continue;
                    }
                }
                if kind == LockKind::PoetryLock {
                    let src_url = pkg
                        .get("source")
                        .and_then(|s| s.get("url"))
                        .and_then(|u| u.as_str())
                        .unwrap_or("");
                    if is_internal_source(src_url, internal_host) {
                        p.internal_skipped += 1;
                        continue;
                    }
                }
                p.push_dev(eco, get("name"), get("version"), get("category") == "dev");
            }
        }
        LockKind::PackageLock => {
            let Ok(doc) = serde_json::from_str::<Value>(text) else {
                return p;
            };
            if let Some(packages) = doc["packages"].as_object() {
                // lockfileVersion 2/3: "node_modules/<name>" keys; "" is the root.
                for (path, info) in packages {
                    let Some(idx) = path.rfind("node_modules/") else {
                        continue;
                    };
                    if info["link"].as_bool() == Some(true) {
                        continue;
                    }
                    if is_internal_source(info["resolved"].as_str().unwrap_or(""), internal_host) {
                        p.internal_skipped += 1;
                        continue;
                    }
                    let name = info["name"]
                        .as_str()
                        .unwrap_or(&path[idx + "node_modules/".len()..]);
                    let dev = info["dev"].as_bool() == Some(true)
                        || info["devOptional"].as_bool() == Some(true);
                    p.push_dev(
                        Ecosystem::Npm,
                        name,
                        info["version"].as_str().unwrap_or(""),
                        dev,
                    );
                }
            } else {
                // lockfileVersion 1: nested "dependencies".
                fn walk(deps: &Value, host: &str, p: &mut Parsed) {
                    for (name, info) in deps.as_object().into_iter().flatten() {
                        let version = info["version"].as_str().unwrap_or("");
                        if is_internal_source(info["resolved"].as_str().unwrap_or(version), host) {
                            p.internal_skipped += 1;
                        } else {
                            p.push_dev(
                                Ecosystem::Npm,
                                name,
                                version,
                                info["dev"].as_bool() == Some(true),
                            );
                        }
                        walk(&info["dependencies"], host, p);
                    }
                }
                walk(&doc["dependencies"], internal_host, &mut p);
            }
        }
        LockKind::YarnLock => {
            // v1: `"name@range", name@range:` then `  version "x"` / `  resolved "url"`;
            // berry: `version: x` / `resolution: "…"`. `resolved` follows `version`, so
            // each entry is decided only when its block ends — deciding at `version`
            // would send an internal package's name out before seeing where it lives.
            struct Entry {
                name: String,
                version: Option<String>,
                internal: bool,
            }
            let finish = |e: Option<Entry>, p: &mut Parsed| {
                if let Some(Entry {
                    name,
                    version: Some(v),
                    internal,
                }) = e
                {
                    if internal {
                        p.internal_skipped += 1;
                    } else {
                        p.push(Ecosystem::Npm, &name, &v);
                    }
                }
            };
            let mut current: Option<Entry> = None;
            for line in text.lines() {
                if !line.starts_with(' ')
                    && line.trim_end().ends_with(':')
                    && !line.starts_with('#')
                {
                    finish(current.take(), &mut p);
                    let first = line
                        .trim_end_matches(':')
                        .split(',')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .trim_matches('"');
                    // The name ends at the first '@' after a possible scope '@'.
                    let at = first
                        .get(1..)
                        .and_then(|rest| rest.find('@'))
                        .map(|i| i + 1);
                    current = at.map(|i| Entry {
                        name: first[..i].to_string(),
                        version: None,
                        internal: first.contains("@workspace:")
                            || first.contains("@link:")
                            || first.contains("@file:"),
                    });
                } else if let Some(e) = current.as_mut() {
                    let t = line.trim();
                    if let Some(rest) = t
                        .strip_prefix("resolved ")
                        .or_else(|| t.strip_prefix("resolution: "))
                    {
                        if is_internal_source(rest.trim_matches('"'), internal_host) {
                            e.internal = true;
                        }
                    } else if let Some(v) = t
                        .strip_prefix("version ")
                        .or_else(|| t.strip_prefix("version: "))
                    {
                        e.version = Some(v.trim_matches('"').to_string());
                    }
                }
            }
            finish(current.take(), &mut p);
        }
        LockKind::PnpmLock => {
            // Package keys under `packages:` — `/name@1.2.3:`, `/name/1.2.3:` (v5) or
            // `name@1.2.3:` (v9); scoped names keep their leading '@'. Peer suffixes
            // in parentheses are dropped.
            let mut in_packages = false;
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue; // blank lines separate entries; they don't end the section
                }
                if !line.starts_with(' ') {
                    in_packages = line.trim_end() == "packages:";
                    continue;
                }
                if !in_packages || line.starts_with("    ") {
                    continue;
                }
                let key = line
                    .trim()
                    .trim_end_matches(':')
                    .trim_matches('\'')
                    .trim_matches('"');
                let key = key.split('(').next().unwrap_or(key).trim_start_matches('/');
                let split = key
                    .get(1..)
                    .and_then(|rest| rest.rfind(['@', '/']))
                    .map(|i| i + 1);
                if let Some(i) = split {
                    let (name, version) = (&key[..i], &key[i + 1..]);
                    if version.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                        p.push(Ecosystem::Npm, name, version);
                    }
                }
            }
        }
        LockKind::BunLock => {
            let Some(doc) = bun_lock::parse(text) else {
                return p;
            };
            for pkg in bun_lock::packages(&doc) {
                // Workspaces, git checkouts, tarballs and paths have no version number.
                if !pkg.version.starts_with(|c: char| c.is_ascii_digit())
                    || is_internal_source(pkg.registry, internal_host)
                {
                    p.internal_skipped += 1;
                    continue;
                }
                p.push(Ecosystem::Npm, pkg.name, pkg.version);
            }
        }
        LockKind::ComposerLock => {
            let Ok(doc) = serde_json::from_str::<Value>(text) else {
                return p;
            };
            for section in ["packages", "packages-dev"] {
                for pkg in doc[section].as_array().into_iter().flatten() {
                    let src = pkg["source"]["url"]
                        .as_str()
                        .or_else(|| pkg["dist"]["url"].as_str())
                        .unwrap_or("");
                    if !internal_host.is_empty() && src.contains(internal_host) {
                        p.internal_skipped += 1;
                        continue;
                    }
                    let version = pkg["version"].as_str().unwrap_or("");
                    // Branches, not releases: `dev-main`, and branch aliases like `12.x-dev`.
                    // OSV would match the branch name as if it were a version.
                    if version.starts_with("dev-") || version.ends_with("-dev") {
                        p.unversioned += 1;
                        continue;
                    }
                    p.push_dev(
                        Ecosystem::Packagist,
                        pkg["name"].as_str().unwrap_or(""),
                        version.trim_start_matches('v'),
                        section == "packages-dev",
                    );
                }
            }
        }
        LockKind::GoSum => {
            let mut seen = BTreeSet::new();
            for line in text.lines() {
                let mut parts = line.split_whitespace();
                let (Some(module), Some(version)) = (parts.next(), parts.next()) else {
                    continue;
                };
                let version = version
                    .trim_end_matches("/go.mod")
                    .trim_end_matches("+incompatible");
                if !internal_host.is_empty() && module.starts_with(internal_host) {
                    p.internal_skipped +=
                        usize::from(seen.insert((module.to_string(), String::new())));
                    continue;
                }
                if seen.insert((module.to_string(), version.to_string())) {
                    p.push(Ecosystem::Go, module, version.trim_start_matches('v'));
                }
            }
        }
        LockKind::PipfileLock => {
            let Ok(doc) = serde_json::from_str::<Value>(text) else {
                return p;
            };
            for section in ["default", "develop"] {
                for (name, info) in doc[section].as_object().into_iter().flatten() {
                    if let Some(v) = info["version"].as_str().and_then(|v| v.strip_prefix("==")) {
                        p.push_dev(Ecosystem::PyPI, name, v, section == "develop");
                    } else if info.get("git").is_some() || info.get("path").is_some() {
                        p.internal_skipped += 1;
                    }
                }
            }
        }
        LockKind::Requirements => {
            for line in text.lines() {
                let l = line.split('#').next().unwrap_or("").trim();
                if l.is_empty() || l.starts_with('-') {
                    continue;
                }
                if is_internal_source(l, internal_host) || l.contains(" @ ") {
                    p.internal_skipped += 1;
                    continue;
                }
                // Only exact pins can be matched; ranges are not a version.
                if let Some((name, version)) = l.split_once("==") {
                    let name = name.split('[').next().unwrap_or(name);
                    let version = version.split([';', ' ', ',']).next().unwrap_or(version);
                    p.push(Ecosystem::PyPI, name, version);
                }
            }
        }
        LockKind::GemfileLock => {
            // `GEM` → `  specs:` → `    name (1.2.3)` (four spaces; deeper lines are
            // requirements, not resolved gems). GIT/PATH sections are internal.
            let mut section = "";
            let mut in_specs = false;
            for line in text.lines() {
                if !line.starts_with(' ') {
                    section = line.trim();
                    in_specs = false;
                    continue;
                }
                if line.trim() == "specs:" {
                    in_specs = true;
                    continue;
                }
                if !in_specs || !line.starts_with("    ") || line.starts_with("     ") {
                    continue;
                }
                let t = line.trim();
                if let Some((name, rest)) = t.split_once(" (") {
                    let version = rest.trim_end_matches(')').split('-').next().unwrap_or("");
                    if section == "GEM" {
                        p.push(Ecosystem::RubyGems, name, version);
                    } else {
                        p.internal_skipped += 1;
                    }
                }
            }
        }
        LockKind::GradleLockfile => {
            for line in text.lines() {
                let l = line.trim();
                if l.starts_with('#') || l.starts_with("empty=") {
                    continue;
                }
                let coords = l.split('=').next().unwrap_or("");
                let parts: Vec<&str> = coords.split(':').collect();
                if parts.len() == 3 {
                    p.push(
                        Ecosystem::Maven,
                        &format!("{}:{}", parts[0], parts[1]),
                        parts[2],
                    );
                }
            }
        }
        LockKind::GoMod => {
            // `require x vY` lines and `require ( … )` blocks. `replace` directives
            // win: a replacement with a version is audited instead of the original,
            // one pointing at a local path is internal.
            let mut required: Vec<(String, String)> = Vec::new();
            let mut replaced: BTreeMap<String, Option<(String, String)>> = BTreeMap::new();
            let mut block = "";
            for raw in text.lines() {
                let line = raw.split("//").next().unwrap_or("").trim();
                if line.is_empty() {
                    continue;
                }
                if line == ")" {
                    block = "";
                    continue;
                }
                let (directive, rest) = match line.split_once(char::is_whitespace) {
                    Some((d, r)) if matches!(d, "require" | "replace" | "exclude" | "retract") => {
                        (d, r.trim())
                    }
                    _ if !block.is_empty() => (block, line),
                    _ => continue,
                };
                if rest == "(" {
                    block = directive;
                    continue;
                }
                match directive {
                    "require" => {
                        let mut it = rest.split_whitespace();
                        if let (Some(m), Some(v)) = (it.next(), it.next()) {
                            required.push((m.to_string(), v.to_string()));
                        }
                    }
                    "replace" => {
                        if let Some((from, to)) = rest.split_once("=>") {
                            let from = from.split_whitespace().next().unwrap_or("").to_string();
                            let mut t = to.split_whitespace();
                            let target = match (t.next(), t.next()) {
                                (Some(m), Some(v))
                                    if !m.starts_with('.') && !m.starts_with('/') =>
                                {
                                    Some((m.to_string(), v.to_string()))
                                }
                                _ => None,
                            };
                            replaced.insert(from, target);
                        }
                    }
                    _ => {}
                }
            }
            for (module, version) in required {
                let (module, version) = match replaced.get(&module) {
                    Some(Some((m, v))) => (m.clone(), v.clone()),
                    Some(None) => {
                        p.internal_skipped += 1;
                        continue;
                    }
                    None => (module, version),
                };
                if !internal_host.is_empty() && module.starts_with(internal_host) {
                    p.internal_skipped += 1;
                    continue;
                }
                let v = version.trim_end_matches("+incompatible");
                p.push(Ecosystem::Go, &module, v.trim_start_matches('v'));
            }
        }
        LockKind::SwiftResolved => {
            // v1: object.pins[].{repositoryURL, state.version}; v2/v3: pins[].{location,
            // state.version}. OSV keys Swift packages by URL without scheme or ".git".
            let Ok(doc) = serde_json::from_str::<Value>(text) else {
                return p;
            };
            let pins = doc["pins"]
                .as_array()
                .or_else(|| doc["object"]["pins"].as_array());
            for pin in pins.into_iter().flatten() {
                let url = pin["location"]
                    .as_str()
                    .or_else(|| pin["repositoryURL"].as_str())
                    .unwrap_or("");
                let remote = url.starts_with("https://")
                    || url.starts_with("http://")
                    || url.starts_with("git@");
                if !remote || (!internal_host.is_empty() && url.contains(internal_host)) {
                    p.internal_skipped += 1;
                    continue;
                }
                let Some(version) = pin["state"]["version"].as_str() else {
                    p.unversioned += 1; // pinned to a branch or revision
                    continue;
                };
                let name = url
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_start_matches("git@")
                    .replacen(':', "/", usize::from(url.starts_with("git@")))
                    .trim_end_matches('/')
                    .trim_end_matches(".git")
                    .to_string();
                p.push(Ecosystem::SwiftURL, &name, version);
            }
        }
        LockKind::GradleCatalog => {
            let Ok(doc) = text.parse::<toml::Table>() else {
                return p;
            };
            let version_of = |v: &toml::Value| -> Option<String> {
                match v {
                    toml::Value::String(s) => Some(s.clone()),
                    toml::Value::Table(t) => ["strictly", "require", "prefer"]
                        .iter()
                        .find_map(|k| t.get(*k).and_then(|x| x.as_str()).map(str::to_string)),
                    _ => None,
                }
            };
            let versions = doc.get("versions").and_then(|v| v.as_table());
            for lib in doc
                .get("libraries")
                .and_then(|v| v.as_table())
                .into_iter()
                .flat_map(|t| t.values())
            {
                let (coords, version) = match lib {
                    toml::Value::String(s) => {
                        match s.rsplitn(2, ':').collect::<Vec<_>>().as_slice() {
                            [v, ga] if ga.contains(':') => (ga.to_string(), Some(v.to_string())),
                            _ => continue,
                        }
                    }
                    toml::Value::Table(t) => {
                        let coords = match (
                            t.get("module").and_then(|m| m.as_str()),
                            t.get("group").and_then(|g| g.as_str()),
                            t.get("name").and_then(|n| n.as_str()),
                        ) {
                            (Some(m), _, _) => m.to_string(),
                            (None, Some(g), Some(n)) => format!("{g}:{n}"),
                            _ => continue,
                        };
                        let version = match t.get("version") {
                            Some(toml::Value::Table(vt)) if vt.contains_key("ref") => vt
                                .get("ref")
                                .and_then(|r| r.as_str())
                                .and_then(|r| versions.and_then(|vs| vs.get(r)))
                                .and_then(version_of),
                            Some(v) => version_of(v),
                            None => None,
                        };
                        (coords, version)
                    }
                    _ => continue,
                };
                match version {
                    // Only exact versions can be matched; ranges and dynamic versions can't.
                    Some(v) if !v.contains(['+', '[', '(', ',']) && !v.is_empty() => {
                        p.push(Ecosystem::Maven, &coords, &v)
                    }
                    _ => p.unversioned += 1,
                }
            }
        }
        LockKind::PodfileLock | LockKind::BunLockb => {}
        LockKind::GradleBuild => super::build_files::gradle_build(text, &mut p),
        LockKind::TerraformLock => {
            // provider "registry.terraform.io/<ns>/<name>" { version = "x" … }. A
            // provider is the Go module github.com/<ns>/terraform-provider-<name>,
            // which is how its advisories are published.
            let mut current: Option<String> = None;
            for line in text.lines() {
                let t = line.trim();
                if let Some(rest) = t.strip_prefix("provider \"") {
                    let source = rest.split('"').next().unwrap_or("");
                    let parts: Vec<&str> = source.split('/').collect();
                    current = match parts.as_slice() {
                        [host, _, _]
                            if !internal_host.is_empty() && host.contains(internal_host) =>
                        {
                            p.internal_skipped += 1;
                            None
                        }
                        [_, ns, name] => Some(format!("github.com/{ns}/terraform-provider-{name}")),
                        _ => None,
                    };
                } else if let (Some(module), Some(v)) =
                    (current.as_ref(), t.strip_prefix("version"))
                    && let Some(ver) = v
                        .trim_start()
                        .strip_prefix('=')
                        .map(|x| x.trim().trim_matches('"'))
                {
                    p.push(Ecosystem::Go, module, ver);
                    current = None;
                }
            }
        }
    }
    p
}

/// CVSS v3.x base score from a vector string, per the FIRST specification.
/// `None` for anything that is not a complete v3 vector.
pub(crate) fn cvss3_base_score(vector: &str) -> Option<f64> {
    let mut m: BTreeMap<&str, &str> = BTreeMap::new();
    let mut parts = vector.split('/');
    if !parts.next()?.starts_with("CVSS:3") {
        return None;
    }
    for part in parts {
        let (k, v) = part.split_once(':')?;
        m.insert(k, v);
    }
    let scope_changed = *m.get("S")? == "C";
    let av = match *m.get("AV")? {
        "N" => 0.85,
        "A" => 0.62,
        "L" => 0.55,
        "P" => 0.2,
        _ => return None,
    };
    let ac = match *m.get("AC")? {
        "L" => 0.77,
        "H" => 0.44,
        _ => return None,
    };
    let pr = match (*m.get("PR")?, scope_changed) {
        ("N", _) => 0.85,
        ("L", false) => 0.62,
        ("L", true) => 0.68,
        ("H", false) => 0.27,
        ("H", true) => 0.5,
        _ => return None,
    };
    let ui = match *m.get("UI")? {
        "N" => 0.85,
        "R" => 0.62,
        _ => return None,
    };
    let cia = |k: &str| match m.get(k).copied() {
        Some("H") => Some(0.56),
        Some("L") => Some(0.22),
        Some("N") => Some(0.0),
        _ => None,
    };
    let (c, i, a) = (cia("C")?, cia("I")?, cia("A")?);
    let iss = 1.0 - (1.0 - c) * (1.0 - i) * (1.0 - a);
    let impact = if scope_changed {
        7.52 * (iss - 0.029) - 3.25 * (iss - 0.02f64).powi(15)
    } else {
        6.42 * iss
    };
    if impact <= 0.0 {
        return Some(0.0);
    }
    let exploitability = 8.22 * av * ac * pr * ui;
    let raw = if scope_changed {
        (1.08 * (impact + exploitability)).min(10.0)
    } else {
        (impact + exploitability).min(10.0)
    };
    // CVSS "round up" to one decimal.
    Some((raw * 10.0).ceil() / 10.0)
}

/// Severity of an OSV record: the advisory's own rating when it has one (GitHub
/// advisories carry LOW/MODERATE/HIGH/CRITICAL), else the CVSS v3 base score.
pub(crate) fn osv_severity(vuln: &Value) -> VulnSeverity {
    let rated = vuln["database_specific"]["severity"]
        .as_str()
        .or_else(|| vuln["affected"][0]["database_specific"]["severity"].as_str());
    match rated.map(str::to_ascii_uppercase).as_deref() {
        Some("CRITICAL") => return VulnSeverity::Critical,
        Some("HIGH") => return VulnSeverity::High,
        Some("MODERATE" | "MEDIUM") => return VulnSeverity::Medium,
        Some("LOW") => return VulnSeverity::Low,
        _ => {}
    }
    vuln["severity"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["score"].as_str())
        .filter_map(cvss3_base_score)
        .fold(None, |best: Option<f64>, s| {
            Some(best.map_or(s, |b| b.max(s)))
        })
        .map_or(VulnSeverity::Unrated, VulnSeverity::from_score)
}

pub(crate) fn advisory_for(vuln: &Value, dep: &Dep) -> Advisory {
    let id = vuln["id"].as_str().unwrap_or("?").to_string();
    let cve = vuln["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|a| a.starts_with("CVE-"))
        .map(str::to_string)
        .or_else(|| id.starts_with("CVE-").then(|| id.clone()));
    let summary = vuln["summary"]
        .as_str()
        .or_else(|| vuln["details"].as_str())
        .unwrap_or("")
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(120)
        .collect();
    let mut fixed: Vec<String> = Vec::new();
    for affected in vuln["affected"].as_array().into_iter().flatten() {
        let pkg = &affected["package"];
        if pkg["name"].as_str() != Some(dep.name.as_str()) {
            continue;
        }
        for range in affected["ranges"].as_array().into_iter().flatten() {
            for event in range["events"].as_array().into_iter().flatten() {
                if let Some(f) = event["fixed"].as_str()
                    && !fixed.iter().any(|x| x == f)
                {
                    fixed.push(f.to_string());
                }
            }
        }
    }
    let aliases = vuln["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    Advisory {
        id,
        cve,
        summary,
        severity: osv_severity(vuln),
        fixed,
        aliases,
    }
}

/// Lockfiles worth reading, in the order to read them. A `go.sum` next to a `go.mod`
/// is dropped: it keeps checksums for every version ever seen in the module graph,
/// so auditing it reports versions the build does not use.
pub(crate) fn select_lockfiles(paths: &[String]) -> Vec<(String, LockKind)> {
    let mut found: Vec<(String, LockKind)> = paths
        .iter()
        .filter_map(|p| lockfile_kind(p).map(|k| (p.clone(), k)))
        .collect();
    let dir = |p: &str| p.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    let mod_dirs: BTreeSet<String> = found
        .iter()
        .filter(|(_, k)| *k == LockKind::GoMod)
        .map(|(p, _)| dir(p))
        .collect();
    found.retain(|(p, k)| *k != LockKind::GoSum || !mod_dirs.contains(&dir(p)));
    // Build scripts last: when the per-repository cap bites, real lockfiles stay.
    found.sort_by_key(|(p, k)| {
        (
            *k == LockKind::GradleBuild,
            p.matches('/').count(),
            p.clone(),
        )
    });
    found
}

/// Runtime / build / dev per npm package name, from the lockfile graph and, where the
/// lockfile doesn't record its roots, the package.json beside it.
pub(crate) fn npm_roles(
    kind: LockKind,
    lock: &str,
    package_json: Option<&str>,
) -> Option<BTreeMap<String, Role>> {
    let graph = match kind {
        LockKind::PackageLock => npm_roles::graph_package_lock(lock)?,
        LockKind::YarnLock => npm_roles::graph_yarn_lock(lock),
        LockKind::PnpmLock => npm_roles::graph_pnpm_lock(lock),
        LockKind::BunLock => bun_lock::graph(&bun_lock::parse(lock)?),
        _ => return None,
    };
    let manifest_roots = package_json.and_then(npm_roles::roots_from_package_json);
    npm_roles::classify(&graph, manifest_roots.as_ref())
}

pub(crate) fn platform_repo(kind: &str, detail: impl std::fmt::Display) -> String {
    format!("{kind} ({detail})")
}

/// The platform kind a repository name stands for, if it is a pseudo-repository.
pub(crate) fn platform_kind(repo: &str) -> Option<&'static str> {
    [PLATFORM_INSTANCE, PLATFORM_RUNNERS].into_iter().find(|k| {
        repo.strip_prefix(k)
            .is_some_and(|rest| rest.starts_with(" ("))
    })
}

/// The `min_severity` parameter. Unknown values are a caller mistake, not "all".
pub(crate) fn parse_min_severity(raw: Option<&str>) -> Result<Option<VulnSeverity>> {
    match raw.map(|r| r.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("all") => Ok(None),
        Some("critical") => Ok(Some(VulnSeverity::Critical)),
        Some("high") => Ok(Some(VulnSeverity::High)),
        Some("medium") | Some("moderate") => Ok(Some(VulnSeverity::Medium)),
        Some("low") => Ok(Some(VulnSeverity::Low)),
        Some(other) => Err(Error::user_input(format!(
            "min_severity '{other}' is not one of critical, high, medium, low."
        ))),
    }
}

/// The upgrade for a package: for each advisory the lowest fixed version above the
/// current one (release lines below it don't help), then the highest of those.
/// Advisories without such a fix are counted rather than blocking the rest.
pub(crate) fn upgrade_target(current: &str, advisories: &[Advisory]) -> UpgradeTarget {
    let mut target: Option<String> = None;
    let mut unfixed = 0;
    for a in advisories {
        let fix = a
            .fixed
            .iter()
            .filter(|f| compare_versions(f, current) == std::cmp::Ordering::Greater)
            .min_by(|x, y| compare_versions(x, y));
        match fix {
            None => unfixed += 1,
            Some(fix) => {
                if target
                    .as_ref()
                    .is_none_or(|t| compare_versions(fix, t) == std::cmp::Ordering::Greater)
                {
                    target = Some(fix.clone());
                }
            }
        }
    }
    let major_of = |v: &str| {
        // 0.x: the minor is the breaking component.
        match version_numbers(v).as_slice() {
            [0, minor, ..] => (0, *minor),
            [m, ..] => (*m, 0),
            [] => (0, 0),
        }
    };
    let major = target
        .as_deref()
        .is_some_and(|t| major_of(t) != major_of(current));
    UpgradeTarget {
        version: target,
        major,
        unfixed,
    }
}

/// Leading numeric components of a version ("v1.2.3-rc1" → [1, 2, 3]).
pub(super) fn version_numbers(v: &str) -> Vec<u64> {
    v.trim_start_matches(['v', 'V'])
        .split(['.', '-', '+'])
        .map_while(|p| p.parse::<u64>().ok())
        .collect()
}

/// Ecosystem-agnostic version ordering: numeric components first, then the rest as
/// text. Right for the semver-like versions every supported ecosystem uses.
pub(crate) fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let (na, nb) = (version_numbers(a), version_numbers(b));
    for i in 0..na.len().max(nb.len()) {
        let (x, y) = (
            na.get(i).copied().unwrap_or(0),
            nb.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x.cmp(&y);
        }
    }
    // Same numbers: a release sorts after its pre-releases ("1.0.0" > "1.0.0-rc1").
    let pre = |v: &str| v.contains('-');
    match (pre(a), pre(b)) {
        (false, true) => std::cmp::Ordering::Greater,
        (true, false) => std::cmp::Ordering::Less,
        (true, true) => a.cmp(b),
        (false, false) => std::cmp::Ordering::Equal,
    }
}

/// Merge advisories that describe the same issue — the GitHub record and the Go or
/// RustSec record of one CVE share an alias — keeping the highest rating and the
/// union of fixed versions.
pub(crate) fn merge_advisories(advisories: Vec<Advisory>) -> Vec<Advisory> {
    let mut merged: Vec<Advisory> = Vec::new();
    for a in advisories {
        let keys: BTreeSet<&str> = a
            .aliases
            .iter()
            .map(String::as_str)
            .chain([a.id.as_str()])
            .collect();
        let existing = merged.iter_mut().find(|m| {
            m.aliases
                .iter()
                .map(String::as_str)
                .chain([m.id.as_str()])
                .any(|k| keys.contains(k))
        });
        match existing {
            Some(m) => {
                // Prefer the rated, GitHub-style record as the face of the merged entry.
                if a.severity < m.severity
                    || (m.severity == VulnSeverity::Unrated && a.id.starts_with("GHSA-"))
                {
                    let previous = std::mem::replace(&mut m.id, a.id.clone());
                    m.aliases.push(previous);
                    let face = m.id.clone();
                    m.aliases.retain(|x| *x != face);
                    m.summary = a.summary.clone();
                    m.severity = m.severity.min(a.severity);
                }
                for alias in a.aliases.iter().chain([&a.id]) {
                    if !m.aliases.contains(alias) && *alias != m.id {
                        m.aliases.push(alias.clone());
                    }
                }
                if m.cve.is_none() {
                    m.cve = a.cve.clone();
                }
                for f in a.fixed {
                    if !m.fixed.contains(&f) {
                        m.fixed.push(f);
                    }
                }
            }
            None => merged.push(a),
        }
    }
    merged.sort_by(|a, b| (a.severity, &a.id).cmp(&(b.severity, &b.id)));
    merged
}

pub(super) fn order_findings(findings: &mut [PackageFinding]) {
    findings.sort_by(|a, b| {
        (
            a.severity(),
            !a.runtime,
            std::cmp::Reverse(a.advisories.len()),
            &a.dep,
        )
            .cmp(&(
                b.severity(),
                !b.runtime,
                std::cmp::Reverse(b.advisories.len()),
                &b.dep,
            ))
    });
}
