use super::*;

const HOST: &str = "git.example.com";

#[test]
fn group_spec_named_star_and_exclusions() {
    let top = || {
        ["acme", "Sandbox", "tools", "acme"]
            .map(String::from)
            .into_iter()
    };
    // Named groups: as given, no expansion.
    let named = GroupSpec::parse("acme, tools");
    assert_eq!(named.select(top()), vec!["acme", "tools"]);
    assert_eq!(
        named.label(&named.select(top()), HOST),
        ("groups `acme`, `tools`".into(), "acme + 1 group".into())
    );
    let one = GroupSpec::parse("acme");
    assert_eq!(
        one.label(&one.select(top()), HOST),
        ("group `acme`".into(), "acme".into())
    );
    // `*` expands, dedupes, honours case-insensitive exclusions.
    let all = GroupSpec::parse("*, -sandbox");
    assert_eq!(all.select(top()), vec!["acme", "tools"]);
    // The label is stable whatever the instance holds: new groups are new
    // coverage, not a new baseline.
    let (label, name) = all.label(&["acme".into()], HOST);
    assert_eq!(label, "all top-level groups except `sandbox`");
    assert_eq!(name, HOST);
    assert_eq!(
        all.label(&["acme".into(), "x".into(), "y".into()], HOST).0,
        label
    );
    // Exclusions only: nothing selected (the caller refuses that).
    assert!(GroupSpec::parse("-acme").select(top()).is_empty());
}

fn names(p: &Parsed) -> Vec<String> {
    p.deps
        .iter()
        .map(|d| format!("{}@{}", d.name, d.version))
        .collect()
}

#[test]
fn lockfiles_are_recognised_by_name_and_vendored_trees_ignored() {
    assert_eq!(lockfile_kind("Cargo.lock"), Some(LockKind::CargoLock));
    assert_eq!(
        lockfile_kind("web/package-lock.json"),
        Some(LockKind::PackageLock)
    );
    assert_eq!(
        lockfile_kind("requirements-dev.txt"),
        Some(LockKind::Requirements)
    );
    assert_eq!(
        lockfile_kind("ios/Podfile.lock"),
        Some(LockKind::PodfileLock)
    );
    assert_eq!(lockfile_kind("web/bun.lock"), Some(LockKind::BunLock));
    assert_eq!(lockfile_kind("bun.lockb"), Some(LockKind::BunLockb));
    assert_eq!(lockfile_kind("web/node_modules/x/package-lock.json"), None);
    assert_eq!(lockfile_kind("vendor/foo/composer.lock"), None);
    assert_eq!(lockfile_kind("src/main.rs"), None);
}

#[test]
fn cargo_lock_keeps_registry_crates_and_skips_git_and_workspace_members() {
    let lock = r#"
[[package]]
name = "serde"
version = "1.0.200"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "internal-sdk"
version = "0.3.0"
source = "git+https://git.example.com/acme/sdk.git#abc"

[[package]]
name = "my-app"
version = "0.1.0"
"#;
    let p = parse_lockfile(LockKind::CargoLock, lock, HOST);
    assert_eq!(names(&p), vec!["serde@1.0.200"]);
    assert_eq!(
        p.internal_skipped, 1,
        "the git crate is internal; the workspace member is ours, not a dependency"
    );
    assert!(p.deps.iter().all(|d| d.ecosystem == Ecosystem::CratesIo));
}

#[test]
fn package_lock_v3_and_v1_skip_internal_and_linked_packages() {
    let v3 = serde_json::json!({"lockfileVersion": 3, "packages": {
        "": {"name": "app"},
        "node_modules/lodash": {"version": "4.17.20", "resolved": "https://registry.npmjs.org/lodash/-/lodash-4.17.20.tgz"},
        "node_modules/@scope/pkg": {"version": "1.2.3", "resolved": "https://registry.npmjs.org/@scope/pkg/-/pkg-1.2.3.tgz"},
        "node_modules/a/node_modules/minimist": {"version": "0.0.8"},
        "node_modules/internal": {"version": "1.0.0", "resolved": "https://git.example.com/api/v4/projects/1/packages/npm/internal.tgz"},
        "node_modules/local": {"link": true},
    }});
    let p = parse_lockfile(LockKind::PackageLock, &v3.to_string(), HOST);
    let mut got = names(&p);
    got.sort();
    assert_eq!(
        got,
        vec!["@scope/pkg@1.2.3", "lodash@4.17.20", "minimist@0.0.8"]
    );
    assert_eq!(p.internal_skipped, 1);

    let v1 = serde_json::json!({"lockfileVersion": 1, "dependencies": {
        "express": {"version": "4.17.1", "dependencies": {"qs": {"version": "6.7.0"}}},
        "own": {"version": "git+https://git.example.com/acme/own.git"},
    }});
    let p = parse_lockfile(LockKind::PackageLock, &v1.to_string(), HOST);
    let mut got = names(&p);
    got.sort();
    assert_eq!(got, vec!["express@4.17.1", "qs@6.7.0"]);
    assert_eq!(p.internal_skipped, 1);
}

#[test]
fn yarn_v1_and_berry_lockfiles_resolve_scoped_names() {
    let v1 = "# yarn lockfile v1\n\n\"@babel/core@^7.0.0\", \"@babel/core@^7.1.0\":\n  version \"7.24.0\"\n  resolved \"https://registry.yarnpkg.com/@babel/core/-/core-7.24.0.tgz\"\n\nleft-pad@^1.0.0:\n  version \"1.3.0\"\n\ninternal@^1.0.0:\n  version \"1.0.0\"\n  resolved \"https://git.example.com/acme/internal.tgz\"\n";
    let p = parse_lockfile(LockKind::YarnLock, v1, HOST);
    assert_eq!(names(&p), vec!["@babel/core@7.24.0", "left-pad@1.3.0"]);
    assert_eq!(p.internal_skipped, 1);
    let berry = "__metadata:\n  version: 6\n\n\"chalk@npm:^5.0.0\":\n  version: 5.3.0\n  resolution: \"chalk@npm:5.3.0\"\n\n\"app@workspace:.\":\n  version: 0.0.0-use.local\n";
    let p = parse_lockfile(LockKind::YarnLock, berry, HOST);
    assert_eq!(names(&p), vec!["chalk@5.3.0"]);
}

#[test]
fn bun_lock_sends_out_only_public_registry_packages() {
    let lock = r#"{
  "workspaces": { "": { "dependencies": { "react": "^18" }, }, },
  "packages": {
    "@app/lib": ["@app/lib@workspace:lib"],
    "forked": ["forked@github:acme/forked#abc", {}, "acme-forked-abc"],
    "tarball": ["tarball@https://example.org/t.tgz", {}],
    "private": ["private@1.0.0", "https://HOST/npm/", {}, "sha512-a"],
    "react": ["react@18.2.0", "", {}, "sha512-b"],
  },
}"#
    .replace("HOST", HOST);
    let p = parse_lockfile(LockKind::BunLock, &lock, HOST);
    assert_eq!(names(&p), vec!["react@18.2.0"]);
    assert_eq!(p.internal_skipped, 4);
}

#[test]
fn pnpm_keys_of_every_lockfile_version_parse() {
    let lock = "lockfileVersion: '9.0'\n\npackages:\n\n  '@types/node@20.11.0':\n    resolution: {integrity: x}\n\n  /react@18.2.0:\n    resolution: {integrity: x}\n\n  /lodash/4.17.21:\n    resolution: {integrity: x}\n\n  /react-dom@18.2.0(react@18.2.0):\n    resolution: {integrity: x}\n\nsnapshots:\n\n  ignored@1.0.0: {}\n";
    let p = parse_lockfile(LockKind::PnpmLock, lock, HOST);
    assert_eq!(
        names(&p),
        vec![
            "@types/node@20.11.0",
            "react@18.2.0",
            "lodash@4.17.21",
            "react-dom@18.2.0"
        ]
    );
}

#[test]
fn composer_lock_strips_v_skips_branches_and_internal_sources() {
    let lock = serde_json::json!({
        "packages": [
            {"name": "guzzlehttp/guzzle", "version": "7.4.0", "source": {"url": "https://github.com/guzzle/guzzle.git"}},
            {"name": "acme/billing", "version": "v2.0.0", "source": {"url": "https://git.example.com/acme/billing.git"}},
            {"name": "acme/wip", "version": "dev-main"},
            {"name": "laravel/framework", "version": "12.x-dev"},
            {"name": "league/flysystem", "version": "1.x-dev"},
        ],
        "packages-dev": [{"name": "phpunit/phpunit", "version": "v9.5.0"}]
    });
    let p = parse_lockfile(LockKind::ComposerLock, &lock.to_string(), HOST);
    assert_eq!(
        names(&p),
        vec!["guzzlehttp/guzzle@7.4.0", "phpunit/phpunit@9.5.0"]
    );
    assert_eq!(p.internal_skipped, 1);
    assert_eq!(p.unversioned, 3, "dev-main and both *.x-dev branch aliases");
}

#[test]
fn go_sum_dedupes_modules_and_keeps_internal_modules_out() {
    let sum = "golang.org/x/net v0.17.0 h1:abc=\ngolang.org/x/net v0.17.0/go.mod h1:def=\ngithub.com/old/lib v2.0.0+incompatible h1:x=\ngit.example.com/acme/sdk v1.0.0 h1:y=\ngit.example.com/acme/sdk v1.0.0/go.mod h1:z=\n";
    let p = parse_lockfile(LockKind::GoSum, sum, HOST);
    assert_eq!(
        names(&p),
        vec!["golang.org/x/net@0.17.0", "github.com/old/lib@2.0.0"]
    );
    assert_eq!(p.internal_skipped, 1, "one internal module, counted once");
}

#[test]
fn python_lockfiles_take_exact_pins_only() {
    let req = "requests==2.31.0\nflask>=2.0  # a range is not a version\nuvicorn[standard]==0.29.0 ; python_version > '3.8'\n-r base.txt\nown @ git+https://git.example.com/acme/own.git\n";
    let p = parse_lockfile(LockKind::Requirements, req, HOST);
    assert_eq!(names(&p), vec!["requests@2.31.0", "uvicorn@0.29.0"]);
    assert_eq!(p.internal_skipped, 1);
    let poetry = "[[package]]\nname = \"urllib3\"\nversion = \"1.26.5\"\n\n[[package]]\nname = \"own\"\nversion = \"0.1.0\"\n[package.source]\ntype = \"git\"\nurl = \"https://git.example.com/acme/own.git\"\n";
    let p = parse_lockfile(LockKind::PoetryLock, poetry, HOST);
    assert_eq!(names(&p), vec!["urllib3@1.26.5"]);
    let pipfile = serde_json::json!({"default": {"jinja2": {"version": "==3.1.2"}, "own": {"git": "https://x"}}, "develop": {"pytest": {"version": "==8.0.0"}}});
    let p = parse_lockfile(LockKind::PipfileLock, &pipfile.to_string(), HOST);
    assert_eq!(names(&p), vec!["jinja2@3.1.2", "pytest@8.0.0"]);
}

#[test]
fn gemfile_and_gradle_lockfiles_parse() {
    let gem = "GIT\n  remote: https://git.example.com/acme/gem.git\n  specs:\n    owngem (0.1.0)\n\nGEM\n  remote: https://rubygems.org/\n  specs:\n    rack (2.2.3)\n    nokogiri (1.15.0-arm64-darwin)\n      racc (~> 1.4)\n\nPLATFORMS\n  ruby\n";
    let p = parse_lockfile(LockKind::GemfileLock, gem, HOST);
    assert_eq!(names(&p), vec!["rack@2.2.3", "nokogiri@1.15.0"]);
    assert_eq!(p.internal_skipped, 1);
    let gradle = "# comment\ncom.fasterxml.jackson.core:jackson-databind:2.13.0=compileClasspath\nempty=annotationProcessor\n";
    let p = parse_lockfile(LockKind::GradleLockfile, gradle, HOST);
    assert_eq!(
        names(&p),
        vec!["com.fasterxml.jackson.core:jackson-databind@2.13.0"]
    );
    assert!(
        parse_lockfile(LockKind::CargoLock, "not toml [[[", HOST)
            .deps
            .is_empty(),
        "garbage yields nothing, no panic"
    );
}

#[test]
fn cvss_v3_base_scores_match_the_specification() {
    assert_eq!(
        cvss3_base_score("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"),
        Some(9.8)
    );
    assert_eq!(
        cvss3_base_score("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H"),
        Some(10.0)
    );
    assert_eq!(
        cvss3_base_score("CVSS:3.1/AV:N/AC:L/PR:N/UI:R/S:C/C:L/I:L/A:N"),
        Some(6.1)
    );
    assert_eq!(
        cvss3_base_score("CVSS:3.0/AV:L/AC:L/PR:L/UI:N/S:U/C:H/I:N/A:N"),
        Some(5.5)
    );
    assert_eq!(
        cvss3_base_score("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:N/I:N/A:N"),
        Some(0.0)
    );
    assert_eq!(
        cvss3_base_score("CVSS:4.0/AV:N"),
        None,
        "v4 vectors are not scored here"
    );
    assert_eq!(cvss3_base_score("garbage"), None);
}

fn vuln(id: &str, rating: Option<&str>, vector: Option<&str>, pkg: &str, fixed: &[&str]) -> Value {
    let events: Vec<Value> = std::iter::once(json!({"introduced": "0"}))
        .chain(fixed.iter().map(|f| json!({"fixed": f})))
        .collect();
    let mut v = json!({
        "id": id, "summary": "Prototype pollution in merge", "aliases": ["CVE-2020-8203"],
        "affected": [
            {"package": {"name": pkg, "ecosystem": "npm"}, "ranges": [{"type": "SEMVER", "events": events}]},
            {"package": {"name": "other", "ecosystem": "npm"}, "ranges": [{"type": "SEMVER", "events": [{"fixed": "9.9.9"}]}]},
        ],
    });
    if let Some(r) = rating {
        v["database_specific"] = json!({"severity": r});
    }
    if let Some(vec) = vector {
        v["severity"] = json!([{"type": "CVSS_V3", "score": vec}]);
    }
    v
}

#[test]
fn severity_prefers_the_advisory_rating_then_cvss() {
    assert_eq!(
        osv_severity(&vuln(
            "G",
            Some("MODERATE"),
            Some("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"),
            "x",
            &[]
        )),
        VulnSeverity::Medium
    );
    assert_eq!(
        osv_severity(&vuln(
            "R",
            None,
            Some("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"),
            "x",
            &[]
        )),
        VulnSeverity::Critical
    );
    assert_eq!(
        osv_severity(&vuln("U", None, None, "x", &[])),
        VulnSeverity::Unrated
    );
}

#[test]
fn advisories_keep_only_this_packages_fixed_versions_and_the_cve_alias() {
    let dep = Dep {
        ecosystem: Ecosystem::Npm,
        name: "lodash".into(),
        version: "4.17.15".into(),
    };
    let a = advisory_for(
        &vuln(
            "GHSA-p6mc-m468-83gw",
            Some("HIGH"),
            None,
            "lodash",
            &["4.17.19"],
        ),
        &dep,
    );
    assert_eq!(a.cve.as_deref(), Some("CVE-2020-8203"));
    assert_eq!(
        a.fixed,
        vec!["4.17.19".to_string()],
        "the other package's fix is not ours"
    );
    assert_eq!(a.severity, VulnSeverity::High);
}

fn scan(path: &str, lockfiles: &[(&str, usize)], deps: &[(&str, &str)]) -> RepoScan {
    RepoScan {
        path: path.into(),
        lockfiles: lockfiles.iter().map(|(f, n)| (f.to_string(), *n)).collect(),
        deps: deps
            .iter()
            .map(|(n, v)| Dep {
                ecosystem: Ecosystem::Npm,
                name: (*n).into(),
                version: (*v).into(),
            })
            .collect(),
        dep_lockfile: deps
            .iter()
            .map(|_| lockfiles.first().map_or(String::new(), |l| l.0.to_string()))
            .collect(),
        dep_dev: deps.iter().map(|_| false).collect(),
        dep_build: deps.iter().map(|_| false).collect(),
        ..Default::default()
    }
}

fn adv(id: &str, aliases: &[&str], severity: VulnSeverity, fixed: &[&str]) -> Advisory {
    Advisory {
        id: id.into(),
        cve: aliases
            .iter()
            .find(|a| a.starts_with("CVE-"))
            .map(|a| a.to_string()),
        summary: format!("issue {id}"),
        severity,
        fixed: fixed.iter().map(|f| f.to_string()).collect(),
        aliases: aliases.iter().map(|a| a.to_string()).collect(),
    }
}

fn package(
    name: &str,
    version: &str,
    advisories: Vec<Advisory>,
    locations: &[&str],
    runtime: bool,
) -> PackageFinding {
    PackageFinding {
        dep: Dep {
            ecosystem: Ecosystem::Npm,
            name: name.into(),
            version: version.into(),
        },
        advisories: merge_advisories(advisories),
        locations: locations.iter().map(|l| l.to_string()).collect(),
        runtime,
        build_repos: BTreeSet::new(),
        runtime_repos: if runtime {
            locations
                .iter()
                .map(|l| l.split_once(':').map_or(*l, |(r, _)| r).to_string())
                .collect()
        } else {
            BTreeSet::new()
        },
    }
}

fn sample_findings() -> Vec<PackageFinding> {
    vec![
        package(
            "lodash",
            "4.17.15",
            vec![
                adv(
                    "GHSA-p6mc-m468-83gw",
                    &["CVE-2020-8203"],
                    VulnSeverity::High,
                    &["4.17.19"],
                ),
                adv(
                    "GHSA-35jh-r3h4-6jhm",
                    &["CVE-2021-23337"],
                    VulnSeverity::High,
                    &["4.17.21"],
                ),
            ],
            &["acme/web:package-lock.json", "acme/admin:yarn.lock"],
            true,
        ),
        package(
            "minimist",
            "0.0.8",
            vec![adv(
                "GHSA-xvch-5gv4-984h",
                &["CVE-2021-44906"],
                VulnSeverity::Critical,
                &["0.2.4", "1.2.6"],
            )],
            &["acme/web:package-lock.json"],
            false,
        ),
        package(
            "semver",
            "5.7.1",
            vec![adv(
                "GHSA-c2qf-rxjj-qqgw",
                &["CVE-2022-25883"],
                VulnSeverity::Medium,
                &["5.7.2", "6.3.1", "7.5.2"],
            )],
            &["acme/web:package-lock.json"],
            true,
        ),
    ]
}

#[test]
fn golden_dependency_audit_report() {
    let mut no_lock = scan("acme/docs", &[], &[]);
    no_lock.internal_skipped = 3;
    let mut ios = scan("acme/ios", &[], &[]);
    ios.unsupported = vec!["Podfile.lock".into()];
    let mut android = scan("acme/android", &[("gradle/libs.versions.toml", 40)], &[]);
    android.declared_only = vec!["gradle/libs.versions.toml".into()];
    android.unversioned = 2;
    let scans = vec![
        scan(
            "acme/web",
            &[("package-lock.json", 120)],
            &[("lodash", "4.17.15"), ("minimist", "0.0.8")],
        ),
        scan("acme/admin", &[("yarn.lock", 80)], &[("lodash", "4.17.15")]),
        no_lock,
        ios,
        android,
    ];
    let v = |sev: &'static str, note: &str, fix: &str| infra::Verdict {
        severity: sev,
        note: note.into(),
        fix: fix.into(),
    };
    let infra = vec![
        infra::InfraFinding {
            repo: "acme/web".into(),
            files: vec!["Dockerfile".into(), "docker-compose.yml".into()],
            product: "nodejs".into(),
            version: "16".into(),
            what: "node:16-alpine".into(),
            verdict: v(
                "HIGH",
                "16 reached end of life on 2023-09-11: no security fixes since",
                "→ 22 (supported until 2027-04-30)",
            ),
        },
        infra::InfraFinding {
            repo: "GitLab instance (git.example.com)".into(),
            files: vec![],
            product: "gitlab".into(),
            version: "17.5.2".into(),
            what: "GitLab 17.5.2".into(),
            verdict: v(
                "HIGH",
                "behind the latest 17.5 patch release (17.5.5); patch releases carry security fixes",
                "→ 17.5.5",
            ),
        },
        infra::InfraFinding {
            repo: "acme/web".into(),
            files: vec![".gitlab-ci.yml".into()],
            product: "nginx".into(),
            version: "latest".into(),
            what: "nginx:latest".into(),
            verdict: v(
                "LOW",
                "unpinned: each build pulls whatever is newest, so what runs is unknown",
                "pin a supported version",
            ),
        },
    ];
    let out = render_dependency_audit(
        "group `acme`",
        7,
        &scans,
        180,
        sample_findings(),
        &infra,
        None,
    );
    assert!(out.contains("## Infrastructure: end of life"));
    assert!(out.contains("| HIGH | acme/web:Dockerfile +1 more | node:16-alpine (nodejs 16) |"));
    assert!(
        out.contains(
            "| HIGH | GitLab instance (git.example.com) | GitLab 17.5.2 (gitlab 17.5.2) |"
        )
    );
    crate::golden::assert_golden("render/dependency_audit.md", &out);
    assert!(out.contains("**3 vulnerable** (2 runtime, 0 build tooling, 1 dev-only)"));
    assert!(out.contains("CRITICAL 1 · HIGH 1 · MEDIUM 1"));
    assert!(
        out.find("minimist").unwrap() < out.find("lodash@").unwrap(),
        "most severe first"
    );
    assert!(out.contains("minimist@0.0.8 (npm) · dev"));
    assert!(
        out.contains("| 2 — CVE-2020-8203, CVE-2021-23337"),
        "one row, both advisories"
    );
    assert!(
        out.contains("→ 4.17.21 |"),
        "the version fixing every advisory"
    );
    assert!(
        out.contains("→ 0.2.4 (major upgrade) |"),
        "the nearest fixed line, not the newest; 0.x minor is breaking"
    );
    assert!(out.contains("acme/web:package-lock.json +1 more"));
    assert!(out.contains("No supported lockfile** (1): acme/docs"));
    assert!(out.contains("Not auditable against OSV** (1): acme/ios:Podfile.lock"));
    assert!(out.contains("Direct dependencies only** (1): acme/android:gradle/libs.versions.toml"));
    assert!(out.contains("3 internal or non-registry dependencies"));
    assert!(out.contains("2 dependencies are pinned to a branch, commit or range"));
    assert!(out.contains("2 of 7 repos were not scanned"));
}

#[test]
fn min_severity_filters_rows_but_not_totals() {
    let scans = vec![scan("acme/web", &[("package-lock.json", 3)], &[])];
    let out = render_dependency_audit(
        "project `acme/web`",
        1,
        &scans,
        3,
        sample_findings(),
        &[],
        Some(VulnSeverity::High),
    );
    assert!(out.contains("**3 vulnerable**"), "totals count everything");
    assert!(out.contains("_Showing 2 of 3 vulnerable packages (HIGH and above)._"));
    assert!(!out.contains("semver@"));
    // Headless --fail-on reads the roll-up, which min_severity never filters.
    assert_eq!(
        vulnerable_at_or_above(&out, VulnSeverity::Critical),
        Some(1)
    );
    assert_eq!(vulnerable_at_or_above(&out, VulnSeverity::High), Some(2));
    assert_eq!(vulnerable_at_or_above(&out, VulnSeverity::Low), Some(3));
    assert_eq!(
        vulnerable_at_or_above(
            &render_dependency_summary("p", &scans, 3, &sample_findings()),
            VulnSeverity::Low
        ),
        None,
        "the summary line is not a full report"
    );
    assert_eq!(
        parse_min_severity(Some(" High ")).unwrap(),
        Some(VulnSeverity::High)
    );
    assert_eq!(
        parse_min_severity(Some("moderate")).unwrap(),
        Some(VulnSeverity::Medium)
    );
    assert_eq!(parse_min_severity(None).unwrap(), None);
    assert_eq!(parse_min_severity(Some("all")).unwrap(), None);
    assert!(
        parse_min_severity(Some("severe")).is_err(),
        "a typo is not 'all'"
    );
}

#[test]
fn summary_puts_runtime_critical_and_high_first() {
    let scans = vec![scan("acme/web", &[("package-lock.json", 3)], &[])];
    let out = render_dependency_summary("group `acme`", &scans, 180, &sample_findings());
    assert_eq!(
        out,
        "group `acme`: 1 repos, 180 packages, 3 vulnerable (1 runtime CRITICAL/HIGH). Top: minimist@0.0.8 (CRITICAL, 1 adv.); lodash@4.17.15 (HIGH, 2 adv.); semver@5.7.1 (MEDIUM, 1 adv.)"
    );
    assert!(render_dependency_summary("p", &scans, 0, &[]).ends_with("Top: –"));
}

#[test]
fn nothing_auditable_is_never_reported_as_clean() {
    let out = render_dependency_audit(
        "project `p`",
        1,
        &[scan("p", &[], &[])],
        0,
        vec![],
        &[],
        None,
    );
    assert!(out.contains("not a clean bill of health"));
    assert!(!out.contains("No known vulnerabilities"));
    let clean = render_dependency_audit(
        "project `p`",
        1,
        &[scan("p", &[("Cargo.lock", 3)], &[("x", "1")])],
        3,
        vec![],
        &[],
        None,
    );
    assert!(clean.contains("No known vulnerabilities in the pinned versions."));
    for report in [&out, &clean] {
        assert_eq!(vulnerable_at_or_above(report, VulnSeverity::Low), Some(0));
    }
}

#[test]
fn duplicate_advisories_of_one_issue_merge() {
    let merged = merge_advisories(vec![
        adv(
            "GO-2023-1571",
            &["CVE-2022-41723", "GHSA-vvpx-j8f3-3w6h"],
            VulnSeverity::Unrated,
            &["0.7.0"],
        ),
        adv(
            "GHSA-vvpx-j8f3-3w6h",
            &["CVE-2022-41723"],
            VulnSeverity::High,
            &["0.7.0", "0.8.0"],
        ),
        adv("GHSA-other", &["CVE-2099-0001"], VulnSeverity::Low, &[]),
    ]);
    assert_eq!(merged.len(), 2, "linked by a shared alias");
    let m = &merged[0];
    assert_eq!(m.id, "GHSA-vvpx-j8f3-3w6h", "the rated record is the face");
    assert_eq!(m.severity, VulnSeverity::High, "highest rating wins");
    assert_eq!(m.cve.as_deref(), Some("CVE-2022-41723"));
    assert!(m.aliases.contains(&"GO-2023-1571".to_string()));
    assert!(!m.aliases.contains(&m.id), "the face is not its own alias");
    assert_eq!(
        m.fixed,
        vec!["0.7.0".to_string(), "0.8.0".to_string()],
        "union, no duplicates"
    );
    assert_eq!(merged[1].id, "GHSA-other");
}

#[test]
fn upgrade_target_is_the_lowest_version_fixing_everything() {
    let a = |fixed: &[&str]| adv("A", &[], VulnSeverity::High, fixed);
    let t = |cur: &str, advs: &[Advisory]| {
        let u = upgrade_target(cur, advs);
        (u.version.unwrap_or_default(), u.major, u.unfixed)
    };
    assert_eq!(
        t("1.2.0", &[a(&["1.2.5", "2.0.1"]), a(&["1.3.0"])]),
        ("1.3.0".into(), false, 0)
    );
    assert_eq!(t("1.2.0", &[a(&["2.0.0"])]), ("2.0.0".into(), true, 0));
    assert_eq!(
        t("0.3.1", &[a(&["0.4.0"])]),
        ("0.4.0".into(), true, 0),
        "0.x minor is breaking"
    );
    assert_eq!(t("0.3.1", &[a(&["0.3.9"])]), ("0.3.9".into(), false, 0));
    assert_eq!(
        t("1.2.0", &[a(&["1.3.0"]), a(&[])]),
        ("1.3.0".into(), false, 1),
        "an unfixed advisory doesn't hide the rest"
    );
    assert_eq!(
        t("2.0.0", &[a(&["1.9.9"])]),
        (String::new(), false, 1),
        "only older lines fixed"
    );
    assert_eq!(
        t("v1.2.0", &[a(&["v1.10.0"])]),
        ("v1.10.0".into(), false, 0)
    );
    assert_eq!(
        upgrade_target("1.2.0", &[a(&["1.3.0"]), a(&[])]).label(),
        "→ 1.3.0 (1 advisory has no fix yet)"
    );
    assert_eq!(
        upgrade_target("1.2.0", &[a(&["2.0.0"]), a(&[]), a(&[])]).label(),
        "→ 2.0.0 (major upgrade; 2 advisories have no fix yet)"
    );
    assert_eq!(upgrade_target("1.2.0", &[a(&[])]).label(), "no fix yet");
}

#[test]
fn versions_compare_numerically_with_prereleases_first() {
    use std::cmp::Ordering::*;
    assert_eq!(compare_versions("1.10.0", "1.9.9"), Greater);
    assert_eq!(compare_versions("1.0", "1.0.0"), Equal);
    assert_eq!(compare_versions("1.0.0-rc1", "1.0.0"), Less);
    assert_eq!(compare_versions("v2", "1.99"), Greater);
}

#[test]
fn go_mod_next_to_go_sum_wins() {
    let paths: Vec<String> = [
        "go.sum",
        "go.mod",
        "tools/go.sum",
        "web/package-lock.json",
        "vendor/x/go.mod",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let picked: Vec<String> = select_lockfiles(&paths)
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    assert_eq!(
        picked,
        vec!["go.mod", "tools/go.sum", "web/package-lock.json"]
    );
}

#[test]
fn go_mod_reads_requires_and_honours_replace() {
    let text = "module git.example.com/acme/svc\n\ngo 1.22\n\nrequire (\n\tgolang.org/x/net v0.7.0 // indirect\n\tgithub.com/pkg/old v1.0.0\n\tgit.example.com/acme/lib v0.3.0\n\tgithub.com/local/fork v1.0.0\n)\n\nrequire github.com/x/y v2.1.0+incompatible\n\nreplace github.com/pkg/old => github.com/pkg/new v1.2.0\nreplace github.com/local/fork => ../fork\n";
    let p = parse_lockfile(LockKind::GoMod, text, "git.example.com");
    let got: Vec<(String, String)> = p
        .deps
        .iter()
        .map(|d| (d.name.clone(), d.version.clone()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("golang.org/x/net".into(), "0.7.0".into()),
            ("github.com/pkg/new".into(), "1.2.0".into()),
            ("github.com/x/y".into(), "2.1.0".into()),
        ]
    );
    assert_eq!(
        p.internal_skipped, 2,
        "internal module and local replacement"
    );
}

#[test]
fn swift_package_resolved_v1_and_v2() {
    let v2 = json!({"pins": [
        {"identity": "alamofire", "location": "https://github.com/Alamofire/Alamofire.git", "state": {"version": "5.6.1", "revision": "abc"}},
        {"identity": "lib", "location": "https://git.example.com/acme/lib.git", "state": {"version": "1.0.0"}},
        {"identity": "edge", "location": "https://github.com/acme/edge", "state": {"branch": "main", "revision": "def"}},
        {"identity": "local", "location": "../local", "state": {"version": "1.0.0"}},
    ], "version": 2})
    .to_string();
    let p = parse_lockfile(LockKind::SwiftResolved, &v2, "git.example.com");
    assert_eq!(p.deps.len(), 1);
    assert_eq!(
        (p.deps[0].name.as_str(), p.deps[0].version.as_str()),
        ("github.com/Alamofire/Alamofire", "5.6.1")
    );
    assert_eq!(p.deps[0].ecosystem.osv_name(), "SwiftURL");
    assert_eq!((p.internal_skipped, p.unversioned), (2, 1));
    let v1 = json!({"object": {"pins": [{"package": "Kingfisher", "repositoryURL": "git@github.com:onevcat/Kingfisher.git", "state": {"version": "7.0.0"}}]}, "version": 1}).to_string();
    let p = parse_lockfile(LockKind::SwiftResolved, &v1, "git.example.com");
    assert_eq!(p.deps[0].name, "github.com/onevcat/Kingfisher");
}

#[test]
fn gradle_catalog_resolves_refs_and_skips_ranges() {
    let text = "[versions]\nokhttp = \"4.9.0\"\nkotlin = { strictly = \"1.9.0\" }\ndyn = \"1.+\"\n\n[libraries]\nokhttp = { module = \"com.squareup.okhttp3:okhttp\", version.ref = \"okhttp\" }\nstdlib = { group = \"org.jetbrains.kotlin\", name = \"kotlin-stdlib\", version.ref = \"kotlin\" }\ngson = \"com.google.code.gson:gson:2.8.5\"\nwild = { module = \"a.b:c\", version.ref = \"dyn\" }\nbom = { module = \"a.b:managed\" }\n";
    let p = parse_lockfile(LockKind::GradleCatalog, text, "");
    let mut got: Vec<String> = p
        .deps
        .iter()
        .map(|d| format!("{}@{}", d.name, d.version))
        .collect();
    got.sort();
    assert_eq!(
        got,
        vec![
            "com.google.code.gson:gson@2.8.5",
            "com.squareup.okhttp3:okhttp@4.9.0",
            "org.jetbrains.kotlin:kotlin-stdlib@1.9.0"
        ]
    );
    assert_eq!(
        p.unversioned, 2,
        "a dynamic range and a BOM-managed library"
    );
}

#[test]
fn dev_dependencies_are_flagged() {
    let lock = json!({"lockfileVersion": 3, "packages": {
        "": {"name": "app"},
        "node_modules/express": {"version": "4.18.0"},
        "node_modules/jest": {"version": "29.0.0", "dev": true},
    }})
    .to_string();
    let p = parse_lockfile(LockKind::PackageLock, &lock, "");
    let flags: Vec<(String, bool)> = p
        .deps
        .iter()
        .zip(&p.dev)
        .map(|(d, f)| (d.name.clone(), *f))
        .collect();
    assert!(flags.contains(&("express".into(), false)));
    assert!(flags.contains(&("jest".into(), true)));
    let composer = json!({"packages": [{"name": "laravel/framework", "version": "v5.6.40"}], "packages-dev": [{"name": "phpunit/phpunit", "version": "7.0.0"}]}).to_string();
    let p = parse_lockfile(LockKind::ComposerLock, &composer, "");
    assert_eq!(p.dev, vec![false, true]);
}

#[test]
fn npm_roles_need_roots_from_the_lockfile_or_its_package_json() {
    // package-lock v1 records no roots: the package.json beside it supplies them.
    let v1 = json!({"lockfileVersion": 1, "dependencies": {
        "webpack": {"version": "4.0.0", "requires": {"loader-utils": "^1"}},
        "loader-utils": {"version": "1.4.0"},
        "swiper": {"version": "6.5.0"},
    }})
    .to_string();
    assert!(
        npm_roles(LockKind::PackageLock, &v1, None).is_none(),
        "no roots: lockfile flags stand"
    );
    let pj = json!({"dependencies": {"webpack": "^4", "swiper": "^6"}}).to_string();
    let roles = npm_roles(LockKind::PackageLock, &v1, Some(&pj)).unwrap();
    assert_eq!(
        roles["swiper"],
        Role::Runtime,
        "bundled UI library ships to the browser"
    );
    assert_eq!(
        roles["loader-utils"],
        Role::Build,
        "only webpack reaches it"
    );
    assert!(npm_roles(LockKind::CargoLock, "", None).is_none());
}

#[test]
fn terraform_lock_providers_become_go_modules() {
    let lock = "# This file is maintained automatically by \"terraform init\".\nprovider \"registry.terraform.io/hashicorp/aws\" {\n  version     = \"5.31.0\"\n  constraints = \"~> 5.0\"\n  hashes = [\n    \"h1:abc=\",\n  ]\n}\n\nprovider \"registry.terraform.io/cloudflare/cloudflare\" {\n  version = \"4.20.0\"\n}\n\nprovider \"git.example.com/acme/internal\" {\n  version = \"1.0.0\"\n}\n";
    assert_eq!(
        lockfile_kind("infra/prod/.terraform.lock.hcl"),
        Some(LockKind::TerraformLock)
    );
    let p = parse_lockfile(LockKind::TerraformLock, lock, HOST);
    assert_eq!(
        names(&p),
        vec![
            "github.com/hashicorp/terraform-provider-aws@5.31.0",
            "github.com/cloudflare/terraform-provider-cloudflare@4.20.0"
        ]
    );
    assert!(p.deps.iter().all(|d| d.ecosystem == Ecosystem::Go));
    assert_eq!(
        p.internal_skipped, 1,
        "a provider from the internal registry stays in"
    );
}

#[test]
fn a_vulnerability_record_renders_aliases_fixes_and_references() {
    let mut v = vuln(
        "GHSA-p6mc-m468-83gw",
        Some("HIGH"),
        None,
        "lodash",
        &["4.17.19"],
    );
    v["published"] = json!("2020-07-15T19:15:00Z");
    v["references"] = json!([{"url": "https://github.com/advisories/GHSA-p6mc-m468-83gw"}]);
    let out = render_vulnerability(&v);
    assert!(out.starts_with("# GHSA-p6mc-m468-83gw — HIGH"));
    assert!(out.contains("**Aliases:** CVE-2020-8203"));
    assert!(out.contains("| npm | lodash | 4.17.19 |"));
    assert!(out.contains("**Published:** 2020-07-15"));
}
