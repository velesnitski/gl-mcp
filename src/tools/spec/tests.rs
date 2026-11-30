use super::*;

#[test]
fn a_sweep_needs_at_least_one_target() {
    let err = require_targets(&[]).unwrap_err();
    assert!(err.is_user_error());
}

#[test]
fn test_normalize_path_strips_template_and_query() {
    assert_eq!(
        normalize_path("<span>{{api}}</span>/v3/user"),
        Some("/v3/user".to_string())
    );
    assert_eq!(
        normalize_path("{{api}}/v3/feedbacks?type=1"),
        Some("/v3/feedbacks".to_string())
    );
    assert_eq!(
        normalize_path("/app/foo/version  (remove and clean up)"),
        Some("/app/foo/version".to_string())
    );
    assert_eq!(
        normalize_path("token/refresh"),
        Some("token/refresh".to_string())
    );
}

#[test]
fn test_normalize_path_skips_urls_and_prose() {
    assert_eq!(normalize_path("https://example.com/policy"), None);
    assert_eq!(normalize_path("just some prose"), None);
}

#[test]
fn test_route_search_query_distinctiveness() {
    // multi-segment → last two
    assert_eq!(
        route_search_query("/user/nodes-pools/favorites"),
        Some("nodes-pools/favorites".to_string())
    );
    assert_eq!(route_search_query("/v3/user"), Some("v3/user".to_string()));
    // single distinctive segment (has a hyphen)
    assert_eq!(
        route_search_query("/nodes-list"),
        Some("nodes-list".to_string())
    );
    // single common word → too generic
    assert_eq!(route_search_query("/login"), None);
    assert_eq!(route_search_query("/register"), None);
}

#[test]
fn test_classify_matrix() {
    assert_eq!(
        classify(DocStatus::Deprecated, true, true),
        Verdict::CleanupDebt
    );
    assert_eq!(
        classify(DocStatus::Deprecated, true, false),
        Verdict::StaleDoc
    );
    assert_eq!(classify(DocStatus::Active, true, false), Verdict::Drift);
    assert_eq!(classify(DocStatus::Active, true, true), Verdict::InSync);
    assert_eq!(
        classify(DocStatus::Active, false, false),
        Verdict::NeedsReview
    );
}

#[test]
fn test_parse_spec_sections_and_status() {
    // Routes are only parsed under the ROUTES section; LINKS URLs are ignored.
    let spec = "\
| **META** | Version: 4.9.5 |
| **ROUTES** |  |
| Login | {{api}}/login |
| User | {{api}}/v3/user |
| Update | /app/foo/version (убрать и почистить компоненты) |
| **LINKS** |  |
| Policy | https://example.com/policy |";
    let parsed = parse_spec(spec);
    assert_eq!(parsed.version.as_deref(), Some("4.9.5"));
    // /login, /v3/user, /app/foo/version — policy URL excluded
    assert_eq!(parsed.routes.len(), 3);
    let update = parsed
        .routes
        .iter()
        .find(|r| r.path == "/app/foo/version")
        .unwrap();
    assert_eq!(update.status, DocStatus::Deprecated);
    let user = parsed.routes.iter().find(|r| r.path == "/v3/user").unwrap();
    assert_eq!(user.status, DocStatus::Active);
    // /login is active but too generic → no query
    let login = parsed.routes.iter().find(|r| r.path == "/login").unwrap();
    assert!(login.query.is_none());
}

#[test]
fn test_parse_spec_splits_multi_path_cell() {
    let spec = "\
| **ROUTES** |  |
| Feedback reasons | /feedbacks/reasons<br />/v3/feedbacks/reasons |";
    let parsed = parse_spec(spec);
    let paths: Vec<&str> = parsed.routes.iter().map(|r| r.path.as_str()).collect();
    assert!(paths.contains(&"/feedbacks/reasons"));
    assert!(paths.contains(&"/v3/feedbacks/reasons"));
}

#[test]
fn test_compare_versions() {
    assert_eq!(
        compare_versions(Some("4.9.5"), Some("4.9.5")),
        VersionVerdict::InSync
    );
    assert_eq!(
        compare_versions(Some("4.9.5"), Some("v5.0.0")),
        VersionVerdict::DocBehind
    );
    assert_eq!(
        compare_versions(Some("5.1.0"), Some("5.0.9")),
        VersionVerdict::DocAhead
    );
    assert_eq!(
        compare_versions(Some("4.9"), Some("4.9.0")),
        VersionVerdict::InSync
    );
    assert_eq!(
        compare_versions(None, Some("1.0.0")),
        VersionVerdict::Unknown
    );
}

#[test]
fn test_compare_versions_tag_prefix() {
    // Tags carry prefixes — the numeric run must still be found. (Regression:
    // a live run saw `release-4.9.10` come back Unknown.)
    assert_eq!(
        compare_versions(Some("4.9.5"), Some("release-4.9.10")),
        VersionVerdict::DocBehind
    );
    assert_eq!(
        compare_versions(Some("2.3.0"), Some("app-v2.3.0")),
        VersionVerdict::InSync
    );
    // 4.9.5 vs 4.9.10 must compare numerically, not lexically (5 < 10).
    assert_eq!(
        compare_versions(Some("4.9.10"), Some("4.9.5")),
        VersionVerdict::DocAhead
    );
}

#[test]
fn test_extract_secrets() {
    // Generic fakes — never real values.
    let spec = "\
key: AAAABBBBCCCCDDDDEEEEFFFFGGGGHHHHIIII0000=
id: 12345678-90ab-cdef-1234-567890abcdef
contact: svc-account@example.com
short: abc123";
    let secrets = extract_secrets(spec);
    let kinds: Vec<SecretKind> = secrets.iter().map(|s| s.kind).collect();
    assert!(kinds.contains(&SecretKind::Base64Secret));
    assert!(kinds.contains(&SecretKind::Uuid));
    assert!(kinds.contains(&SecretKind::Email));
    // "short: abc123" is below the base64 threshold → not a secret.
    assert_eq!(secrets.len(), 3);
}

#[test]
fn test_extract_secrets_ignores_route_paths() {
    // A long slash-delimited route path must NOT be mistaken for a base64
    // secret (regression: the base64 class includes '/'). Synthetic paths.
    let spec = "| Nodes | /api/v2/resource/group/segment/item |\n| Cfg | /aBcD1234eFgH5678iJkL/mNoP9012qRsT |";
    assert!(extract_secrets(spec).is_empty());
    // but a real key with padding is still caught
    let key = "key: AAAABBBBCCCCDDDDEEEEFFFFGGGGHHHH0000=";
    assert_eq!(extract_secrets(key).len(), 1);
    // and one containing a '+' (base64-distinctive) is caught
    let key2 = "tok: AAAABBBBCCCC+DDDDEEEEFFFFGGGGHHHHIIII";
    assert_eq!(extract_secrets(key2).len(), 1);
}

#[test]
fn test_map_path_discriminator() {
    // Same project+ref, different map_key → different snapshot files (so
    // shared-repo sweep targets don't clobber each other). Empty key keeps
    // the legacy unsuffixed name.
    let win = map_path("org/desktop", "main", "Windows");
    let mac = map_path("org/desktop", "main", "macOS");
    let bare = map_path("org/desktop", "main", "");
    assert_ne!(win, mac);
    assert!(
        win.to_string_lossy()
            .ends_with("org_desktop__main__Windows.json")
    );
    assert!(
        mac.to_string_lossy()
            .ends_with("org_desktop__main__macOS.json")
    );
    assert!(bare.to_string_lossy().ends_with("org_desktop__main.json"));
}

#[test]
fn test_render_sweep_html_smoke() {
    let mk = |path: &str, v: Verdict| RouteAudit {
        route: DocRoute {
            label: String::new(),
            path: path.to_string(),
            status: DocStatus::Active,
            query: None,
        },
        hits: Vec::new(),
        verdict: v,
    };
    let ios = AuditOutcome {
        project_id: "org/ios".into(),
        search_ref: "main".into(),
        web_url: "https://ex.com/org/ios".into(),
        doc_version: Some("4.9.5".into()),
        latest_tag: Some("release-4.9.10".into()),
        version_verdict: VersionVerdict::DocBehind,
        audits: vec![
            mk("/v3/feedbacks", Verdict::Drift),
            mk("/v3/user", Verdict::InSync),
        ],
        secrets: Vec::new(),
        undocumented: vec![("/v4/devices".into(), 91, "Net.swift".into())],
        harvest_mode: "file".into(),
        changes: None,
    };
    let teams = vec![
        ("iOS".to_string(), Some(ios)),
        ("Windows".to_string(), None),
    ];
    let html = render_sweep_html(&teams);
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("Cross-team spec-drift report"));
    // team table links to per-team anchor; failed team marked
    assert!(html.contains("href=\"#ios\""));
    assert!(html.contains("id=\"ios\""));
    assert!(html.contains("failed to audit"));
    // per-team detail has the undocumented endpoint with a blob link
    assert!(html.contains("/-/blob/main/Net.swift#L91"));
    assert!(html.contains("STALE"));
    assert!(html.ends_with("</html>"));
}

#[test]
fn test_render_sweep() {
    let rows = vec![
        SweepRow {
            label: "iOS".into(),
            error: None,
            version: "STALE (4.9.5<4.9.10)".into(),
            cleanup: 0,
            drift: 1,
            stale: 2,
            undoc: 19,
            approx: false, // precise (routes_file)
            secrets: 1,
            hardcoded: 0,
            in_sync: 6,
        },
        SweepRow {
            label: "Android".into(),
            error: None,
            version: "in-sync".into(),
            cleanup: 0,
            drift: 0,
            stale: 0,
            undoc: 5,
            approx: true, // search-harvested
            secrets: 0,
            hardcoded: 0,
            in_sync: 8,
        },
        SweepRow {
            label: "Windows".into(),
            error: Some("404 project not found".into()),
            version: String::new(),
            cleanup: 0,
            drift: 0,
            stale: 0,
            undoc: 0,
            approx: false,
            secrets: 0,
            hardcoded: 0,
            in_sync: 0,
        },
    ];
    let out = render_sweep(&rows, false);
    // table has all three platforms
    assert!(out.contains("| iOS | STALE (4.9.5<4.9.10) |"));
    assert!(out.contains("| Android | in-sync |"));
    assert!(out.contains("| Windows | failed: 404 project not found |"));
    // approximate reverse-drift marked with ~ and a legend; precise is bare
    assert!(out.contains("| 5~ |"));
    assert!(out.contains("| 19 |"));
    assert!(out.contains("`~` = reverse-drift search-harvested"));
    // iOS is flagged (stale + drift); Android (clean) is not
    assert!(out.contains("## Needs attention"));
    assert!(out.contains("**iOS**"));
    assert!(!out.contains("**Android**"));
    // totals exclude the failed platform (2 ok) and sum drift across them
    assert!(out.contains("Across 2 platforms"));
    assert!(out.contains("1 drift"));
    assert!(out.contains("1 platform(s) failed"));
    // summary_only drops the detail sections
    let summary = render_sweep(&rows, true);
    assert!(summary.contains("| iOS |"));
    assert!(!summary.contains("## Needs attention"));
    assert!(!summary.contains("## Totals"));
}

#[test]
fn test_render_html_smoke() {
    let route = |path: &str, label: &str, verdict: Verdict| RouteAudit {
        route: DocRoute {
            label: label.to_string(),
            path: path.to_string(),
            status: DocStatus::Active,
            query: None,
        },
        hits: Vec::new(),
        verdict,
    };
    let outcome = AuditOutcome {
        project_id: "my-org/app".to_string(),
        search_ref: "main".to_string(),
        web_url: "https://example.com/my-org/app".to_string(),
        doc_version: Some("4.9.5".to_string()),
        latest_tag: Some("release-4.9.10".to_string()),
        version_verdict: VersionVerdict::DocBehind,
        audits: vec![route("/v3/feedbacks", "Feedback", Verdict::Drift)],
        secrets: vec![SecretAudit {
            finding: SecretFinding {
                kind: SecretKind::Base64Secret,
                value: "AAAA0000".to_string(),
                masked: "AAAA…0000 (8 chars)".to_string(),
            },
            hardcoded_in: Vec::new(),
        }],
        undocumented: vec![("/v4/feedbacks".to_string(), 146, "Net.swift".to_string())],
        harvest_mode: "file".to_string(),
        changes: Some((
            "2026-06-15 00:00 UTC".to_string(),
            vec!["+ route `/x`".to_string()],
        )),
    };
    let html = render_html(&outcome);
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("Spec-drift audit — my-org/app"));
    assert!(html.contains("id=\"undocumented\""));
    assert!(html.contains("id=\"security\""));
    // masked secret present, raw value never rendered
    assert!(html.contains("AAAA…0000 (8 chars)"));
    assert!(!html.contains(">AAAA0000<"));
    // file link points at the blob with line anchor
    assert!(html.contains("/-/blob/main/Net.swift#L146"));
    assert!(html.ends_with("</html>"));
}

#[test]
fn test_diff_snapshots() {
    let prev = SpecSnapshot {
        version_verdict: "STALE".into(),
        routes: vec![
            RouteSnap {
                path: "/a".into(),
                verdict: "drift".into(),
            },
            RouteSnap {
                path: "/b".into(),
                verdict: "in-sync".into(),
            },
            RouteSnap {
                path: "/gone".into(),
                verdict: "in-sync".into(),
            },
        ],
        secrets: vec![SecretSnap {
            masked: "x…y".into(),
            kind: "uuid".into(),
            hardcoded: false,
        }],
        undocumented: vec!["/v4/old".into()],
        ..Default::default()
    };
    let new = SpecSnapshot {
        version_verdict: "in-sync".into(),
        routes: vec![
            RouteSnap {
                path: "/a".into(),
                verdict: "in-sync".into(),
            }, // drift fixed
            RouteSnap {
                path: "/b".into(),
                verdict: "in-sync".into(),
            }, // unchanged
            RouteSnap {
                path: "/new".into(),
                verdict: "drift".into(),
            }, // added
        ],
        secrets: vec![SecretSnap {
            masked: "x…y".into(),
            kind: "uuid".into(),
            hardcoded: true,
        }], // now hardcoded
        undocumented: vec!["/v4/shadow".into()], // /v4/old resolved, /v4/shadow new
        ..Default::default()
    };
    let d = diff_snapshots(&prev, &new);
    assert!(
        d.iter()
            .any(|l| l.contains("version verdict") && l.contains("in-sync"))
    );
    assert!(
        d.iter()
            .any(|l| l.contains("`/a`") && l.contains("drift → in-sync"))
    );
    assert!(d.iter().any(|l| l.contains("+ route `/new`")));
    assert!(d.iter().any(|l| l.contains("`/gone` removed")));
    assert!(
        d.iter()
            .any(|l| l.contains("secret") && l.contains("hardcoded false → true"))
    );
    assert!(
        d.iter()
            .any(|l| l.contains("+ undocumented endpoint `/v4/shadow`"))
    );
    assert!(d.iter().any(|l| l.contains("`/v4/old` resolved")));
    // unchanged /b must not appear
    assert!(!d.iter().any(|l| l.contains("`/b`")));
}

#[test]
fn test_harvest_path_literals() {
    // Swift-ish endpoint enum plus a non-route literal.
    let code = r#"
    case .getUserInfo:
        return "/v3/user"
    case .hotspots:
        return "/hotspots/\(identifier)"
    case .devices:
        return "/v4/user/devices"
    let asset = "/Users/dev/Library/thing.png"
    "#;
    let eps = harvest_path_literals(code);
    let paths: Vec<&str> = eps.iter().map(|(p, _)| p.as_str()).collect();
    assert!(paths.contains(&"/v3/user"));
    assert!(paths.contains(&"/hotspots")); // interpolation segment stripped
    assert!(paths.contains(&"/v4/user/devices"));
    // line numbers are 1-based and populated
    assert!(eps.iter().all(|(_, l)| *l > 0));
}

#[test]
fn test_is_code_file() {
    assert!(is_code_file("routes/api/withoutPrefix.php"));
    assert!(is_code_file("network/ApiConst.kt"));
    assert!(is_code_file("resources/url_info/urls.json"));
    assert!(!is_code_file("assets/logo.png"));
    assert!(!is_code_file("Gemfile.lock"));
    assert!(!is_code_file("app/release.apk"));
}

#[test]
fn test_harvest_multi_dedup_and_attribution() {
    let files = vec![
        (
            "routes/api.php".to_string(),
            "Route::get('/v3/user', f);\nRoute::post('/orders', f);".to_string(),
        ),
        (
            "routes/crm.php".to_string(),
            "Route::get('/v3/user', f);\nRoute::get('/crm/stats', f);".to_string(),
        ),
    ];
    let eps = harvest_multi(&files);
    let paths: Vec<&str> = eps.iter().map(|(p, _, _)| p.as_str()).collect();
    // union across files, /v3/user deduped (first file wins its attribution)
    assert!(paths.contains(&"/v3/user"));
    assert!(paths.contains(&"/orders"));
    assert!(paths.contains(&"/crm/stats"));
    assert_eq!(paths.iter().filter(|p| **p == "/v3/user").count(), 1);
    let user = eps.iter().find(|(p, _, _)| p == "/v3/user").unwrap();
    assert_eq!(user.2, "routes/api.php"); // first file wins
    let crm = eps.iter().find(|(p, _, _)| p == "/crm/stats").unwrap();
    assert_eq!(crm.2, "routes/crm.php"); // tagged with its own file
}

#[test]
fn test_harvest_single_quoted_routes() {
    // PHP/Laravel and Ruby style — single-quoted leading-slash literals.
    let code = "Route::get('/user/settings', [C::class, 'm']);\n  get '/v1/votes'\n";
    let paths: Vec<String> = harvest_path_literals(code)
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    assert!(paths.contains(&"/user/settings".to_string()));
    assert!(paths.contains(&"/v1/votes".to_string()));
}

#[test]
fn test_harvest_seeds_cover_both_quote_styles() {
    // Regression: search-harvest must seed single-quote forms too, or it
    // silently misses PHP/Ruby/Python repos (caught on a Laravel backend).
    assert!(HARVEST_SEEDS.iter().any(|s| s.contains('\'')));
    assert!(HARVEST_SEEDS.iter().any(|s| s.contains('"')));
}

#[test]
fn test_harvest_fragment_assembled_routes() {
    // The blind spot: paths split across concatenated literals, or with an
    // interpolated middle segment.
    let code = r#"
    let a = "/v3" + "/user"
    let b = base + "/orders"
    let c = "/users/\(id)/posts"
    let ct = "application/json"
    let bearer = "Bearer " + token
    "#;
    let paths: Vec<String> = harvest_path_literals(code)
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    // "/v3" + "/user" stitched into one endpoint, not split into /v3 and /user
    assert!(paths.contains(&"/v3/user".to_string()));
    assert!(!paths.contains(&"/v3".to_string()));
    // base + "/orders": base is a variable, the literal tail is still caught
    assert!(paths.contains(&"/orders".to_string()));
    // interpolated middle segment removed, double slash collapsed
    assert!(paths.contains(&"/users/posts".to_string()));
    // header values are not endpoints
    assert!(!paths.iter().any(|p| p.contains("application/json")));
    assert!(!paths.iter().any(|p| p.contains("Bearer")));
}

#[test]
fn test_path_key_matching() {
    // last-two-segments key tolerates prefix differences
    assert_eq!(path_key("/v3/user"), "v3/user");
    assert_eq!(
        path_key("/user/nodes-pools/favorites"),
        "nodes-pools/favorites"
    );
    assert_eq!(path_key("/login"), "login");
    // a code path and a doc path with the same tail match
    assert_eq!(path_key("/api/v3/user"), path_key("/v3/user"));
}

#[test]
fn test_normalize_code_path() {
    assert_eq!(
        normalize_code_path("/v3/user"),
        Some("/v3/user".to_string())
    );
    assert_eq!(
        normalize_code_path("/hotspots/\\(identifier)"),
        Some("/hotspots".to_string())
    );
    assert_eq!(
        normalize_code_path("/orders?currency=USD"),
        Some("/orders".to_string())
    );
    assert_eq!(
        normalize_code_path("/users/{id}"),
        Some("/users".to_string())
    );
    assert_eq!(normalize_code_path("notapath"), None);
}

#[test]
fn test_mask_secret_never_reveals_full_value() {
    let key = format!(
        "{}0000=",
        [
            "AAAA", "BBBB", "CCCC", "DDDD", "EEEE", "FFFF", "GGGG", "HHHH", "IIII"
        ]
        .concat()
    );
    let masked = mask_secret(SecretKind::Base64Secret, &key);
    assert!(!masked.contains("BBBBCCCC"));
    assert!(masked.contains("chars"));
    assert_eq!(
        mask_secret(SecretKind::Email, "svc@example.com"),
        "s***@example.com"
    );
    assert_eq!(
        mask_secret(SecretKind::Uuid, "12345678-90ab-cdef-1234-567890abcdef"),
        "12345678…"
    );
}

#[test]
fn snapshot_path_is_traversal_proof() {
    use std::path::PathBuf;
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let root = PathBuf::from(&home).join(".gl-mcp").join("spec_maps");

    // Hostile inputs across all three caller-controlled tokens must still
    // resolve to a flat file directly inside spec_maps/.
    let cases = [
        ("../../../etc/passwd", "..\\..\\windows", ".."),
        ("/etc/shadow", "~/.ssh/id_rsa", "a/b/c"),
        ("..", ".", ""),
        ("normal-project", "main", "ios"),
    ];
    for (proj, refn, key) in cases {
        let p = map_path(proj, refn, key);
        assert_eq!(
            p.parent(),
            Some(root.as_path()),
            "escaped spec_maps for {proj:?}"
        );
        let fname = p.file_name().unwrap().to_str().unwrap();
        assert!(
            !fname.contains('/') && !fname.contains('\\'),
            "separator in {fname:?}"
        );
        assert!(!fname.starts_with('.'), "dotfile/leading-dot in {fname:?}");
        assert!(fname.ends_with(".json"));
    }
}

#[test]
fn safe_component_allowlist() {
    assert_eq!(safe_component("../../etc"), "_.._etc");
    assert_eq!(safe_component(".."), "_");
    assert_eq!(safe_component("main"), "main");
    assert_eq!(safe_component("feature/x y"), "feature_x_y");
    assert_eq!(safe_component(""), "_");
}
