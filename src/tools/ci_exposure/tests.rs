use super::*;

// Credential-shaped test values are assembled at run time: a key-shaped
// literal in the repository trips secret scanners and teaches the pattern.
fn word(n: usize) -> String {
    "s3".repeat(n).chars().take(n).collect()
}

#[test]
fn literal_assignments_are_found_references_are_not() {
    let pw = word(19);
    let ci = format!(
        "variables:\n  DEPLOY_PASSWORD: \"{pw}\"\n  STORE_TOKEN: $STORE_TOKEN\n  REGISTRY_USERNAME: deploy-bot\n\
         build:\n  cache:\n    key: deps-v1\n  script:\n    - export SIGNING_SECRET={pw}\n    - echo ${{API_KEY}}\n\
         # OLD_STORE_PASSWORD: {pw}\n"
    );
    let hits = find_secrets(".gitlab-ci.yml", &ci);
    let keys: Vec<(&str, usize, bool)> = hits
        .iter()
        .map(|h| (h.key.as_str(), h.line, h.commented))
        .collect();
    assert_eq!(
        keys,
        vec![
            ("DEPLOY_PASSWORD", 2, false),
            ("SIGNING_SECRET", 9, false),
            ("OLD_STORE_PASSWORD", 11, true)
        ]
    );
    assert!(
        hits.iter().all(|h| h.len == 19),
        "length is reported, the value is not"
    );
    let debug = format!("{hits:?}");
    assert!(!debug.contains(&pw), "no value is kept anywhere in a hit");
}

#[test]
fn secret_store_references_and_cut_placeholders_are_not_secrets() {
    for v in [
        "mailer_password:latest",
        "api-key:3",
        "projects/p1/secrets/db/versions/2",
        "arn:aws:secretsmanager:eu-west-1:1:secret:x",
        "vault:secret/data/ci#token",
        "op://ci/deploy/password",
        "<your",
    ] {
        assert!(harmless_reason(v).is_some(), "{v} is not a secret");
    }
    assert_eq!(
        harmless_reason("name:latest"),
        Some("reference to a secret store")
    );
    for v in [
        "ci-bot@example.com",
        "10.0.0.5:6379",
        "redis.internal.example.com",
        "https://hooks.example.com/status",
        "https://auth.example.com/oauth/token",
    ] {
        assert!(harmless_reason(v).is_some(), "{v} is an address");
    }
    let hook = format!("https://hooks.example.com/services/T0/B0/{}", word(24));
    let bot = format!("https://api.example.org/bot123456:{}/send", word(30));
    for v in [
        hook,
        bot,
        format!("https://ci:{}@git.example.com", word(12)),
        format!("https://x.example.com/a?token={}", word(12)),
    ] {
        assert!(
            harmless_reason(&v).is_none(),
            "{v}: a URL carrying a credential still counts"
        );
    }
    let real = word(16);
    for v in [
        format!("admin:{real}"),
        format!("perm:{real}"),
        real.clone(),
    ] {
        assert!(
            harmless_reason(&v).is_none(),
            "a credential must still count"
        );
    }
    let ci = "deploy:\n  script:\n    - gcloud run deploy app --set-secrets MAILER_PASSWORD=mailer_password:latest,MONITOR_API_KEY=monitor_api_key:latest\n";
    assert!(find_secrets(".gitlab-ci.yml", ci).is_empty());
}

#[test]
fn build_secret_mounts_are_references() {
    let ci = "build:\n  script:\n    - docker buildx build --secret id=npm_token,env=NPM_TOKEN --secret id=cfg,src=/run/cfg -t app .\n";
    assert!(
        find_secrets(".gitlab-ci.yml", ci).is_empty(),
        "a mount names where the secret comes from"
    );
    assert_eq!(
        harmless_reason("id=registry_auth,env=CI_JOB_TOKEN"),
        Some("build secret mount (reads the value at build time)")
    );
    let real = format!("--secret {}", word(18));
    assert_eq!(
        find_secrets(".gitlab-ci.yml", &format!("  - tool push {real}\n")).len(),
        1,
        "a literal after --secret still counts"
    );
}

#[test]
fn the_jobs_connection_to_its_service_database_is_not_a_live_secret() {
    let (test_pw, real_pw) = (word(9), "z8".repeat(8));
    let ci = format!(
        "test:\n  variables:\n    MYSQL_ROOT_PASSWORD: {test_pw}\n    DB_PASSWORD: {test_pw}\n    MAIL_PASSWORD: {real_pw}\n"
    );
    let hits = find_secrets(".gitlab-ci.yml", &ci);
    let got: Vec<(&str, bool)> = hits.iter().map(|h| (h.key.as_str(), h.high())).collect();
    assert_eq!(
        got,
        vec![
            ("MYSQL_ROOT_PASSWORD", false),
            ("DB_PASSWORD", false),
            ("MAIL_PASSWORD", true)
        ]
    );
}

#[test]
fn the_value_says_whether_a_finding_is_real() {
    // Shapes assembled at run time: no credential-shaped literal in the tree.
    let quad = |s: &str| [s, s, s, s].join("-");
    assert_eq!(
        evidence("STORE_PASSWORD", &quad("abcd")),
        Evidence::Format("an Apple app-specific password")
    );
    assert_eq!(
        evidence("TRACKER_TOKEN", &format!("perm:{}", word(30))),
        Evidence::Format("a YouTrack permanent token")
    );
    let mixed: String = (0..30u32)
        .map(|i| char::from_digit((i * 7 + 3) % 36, 36).unwrap())
        .collect();
    assert_eq!(evidence("API_TOKEN", &mixed), Evidence::Random);
    assert_eq!(
        evidence("API_TOKEN", &"k3Q9zP".repeat(5)),
        Evidence::Unclear,
        "a repeated block is not random"
    );
    for v in [
        "2345678", "98765", "777", "zzzzzz", "welcome", "Guest", "4096",
    ] {
        assert_eq!(evidence("TOOL_PASSWORD", v), Evidence::Trivial, "{v}");
    }
    assert_eq!(
        evidence("DEPLOY_TOKEN", "deploy_token"),
        Evidence::Trivial,
        "named after its key"
    );
    assert_eq!(
        evidence("DB_PASSWORD", "Summer-River-42"),
        Evidence::Unclear
    );
    let ci = format!(
        "variables:\n  TOOL_PASSWORD: \"3456789\"\n  STORE_PASSWORD: '{}'\n",
        quad("wxyz")
    );
    let hits = find_secrets(".gitlab-ci.yml", &ci);
    let got: Vec<(&str, bool)> = hits.iter().map(|h| (h.key.as_str(), h.high())).collect();
    assert_eq!(
        got,
        vec![("TOOL_PASSWORD", false), ("STORE_PASSWORD", true)],
        "trivial is MEDIUM, a known format stays HIGH"
    );
}

#[test]
fn an_access_key_id_is_listed_but_not_a_live_secret() {
    let (id, secret) = (format!("{}{}", "AKIA", "Q7".repeat(8)), word(40));
    let ci = format!(
        "variables:\n  S3_ACCESS_KEY: {}\n  S3_SECRET_KEY: {secret}\n  - echo {id}\n",
        "m1n10".repeat(4)
    );
    let hits = find_secrets(".gitlab-ci.yml", &ci);
    let got: Vec<(usize, SecretKind, bool)> =
        hits.iter().map(|h| (h.line, h.kind, h.high())).collect();
    assert_eq!(
        got,
        vec![
            (2, SecretKind::Identifier, false),
            (3, SecretKind::Assignment, true),
            (4, SecretKind::Identifier, false)
        ]
    );
    assert!(
        identifier_key("AWS_ACCESS_KEY_ID")
            && identifier_key("STRIPE_PUBLISHABLE_KEY")
            && identifier_key("OAUTH_CLIENT_ID")
    );
    assert!(
        !identifier_key("AWS_SECRET_ACCESS_KEY")
            && !identifier_key("DEPLOY_PRIVATE_KEY")
            && !identifier_key("API_KEY")
    );
}

#[test]
fn one_value_copied_into_several_files_is_one_credential() {
    let (a, b) = (word(19), "q7".repeat(9));
    let one = find_secrets(
        ".gitlab-ci.yml",
        &format!("variables:\n  STORE_PASSWORD: {a}\n  WEBHOOK_TOKEN: {b}\n"),
    );
    let two = find_secrets(
        "ci/release.yml",
        &format!("  - export UPLOAD_PASSWORD={a}\n# STORE_PASSWORD: {a}\n"),
    );
    let creds = credentials(
        one.iter()
            .map(|h| ("acme/desktop", h))
            .chain(two.iter().map(|h| ("acme/netkit", h))),
    );
    assert_eq!(creds.len(), 2, "two distinct values");
    assert_eq!(creds[0].keys, vec!["STORE_PASSWORD", "UPLOAD_PASSWORD"]);
    assert_eq!(creds[0].places.len(), 3, "copied three times, rotated once");
    assert!(creds[0].live && creds[1].live);
    assert_eq!(creds[1].keys, vec!["WEBHOOK_TOKEN"]);
    assert!(
        !format!("{creds:?}").contains(&a),
        "grouping keeps no value either"
    );
}

#[test]
fn headers_flags_urls_and_known_formats() {
    let tok = word(24);
    let ci = format!(
        "  - curl -H \"PRIVATE-TOKEN: {tok}\" https://gitlab.example.com/api/v4/projects\n\
         \x20 - curl -H \"Authorization: Bearer $CI_JOB_TOKEN\" https://example.com\n\
         \x20 - tool upload --password {tok} --user ci\n\
         \x20 - git clone https://ci:{tok}@git.example.com/g/p.git\n\
         \x20 - echo {}{}\n",
        "glpat-",
        word(20)
    );
    let hits = find_secrets("ci/deploy.yml", &ci);
    let got: Vec<(usize, SecretKind)> = hits.iter().map(|h| (h.line, h.kind)).collect();
    assert_eq!(
        got,
        vec![
            (1, SecretKind::Header),
            (3, SecretKind::Flag),
            (4, SecretKind::UrlCredential),
            (5, SecretKind::KnownFormat("a GitLab access token")),
        ],
        "Bearer $CI_JOB_TOKEN on line 2 is a reference, not a secret"
    );
}

#[test]
fn placeholders_flags_and_paths_are_not_secrets() {
    let dollar = format!("  DEPLOY_PASSWORD: \"{}$9{}\"\n", word(4), word(4));
    assert_eq!(
        find_secrets(".gitlab-ci.yml", &dollar).len(),
        1,
        "a $ inside a literal is not a reference"
    );
    for v in [
        "\"\"",
        "'***'",
        "xxxx",
        "<your-token>",
        "changeme",
        "true",
        "/run/secrets/token",
        "|",
        "{{ .Token }}",
    ] {
        let hits = find_secrets(".gitlab-ci.yml", &format!("  DEPLOY_TOKEN: {v}\n"));
        assert!(hits.is_empty(), "{v} flagged");
    }
    assert!(
        !secret_key("SECRET_DETECTION_DISABLED") && !secret_key("TOKEN_TTL") && !secret_key("key")
    );
    assert!(secret_key("registry.password") && secret_key("SIGNING_PASSWORD"));
}

#[test]
fn shapes_seen_in_real_pipelines_are_judged_right() {
    let tok = word(30);
    let ci = [
        r#"  - echo "CLOUD_SECRET_ACCESS_KEY=\"${CLOUD_KEY}\"" > .env"#.to_string(),
        r#"  - echo "Missing token: set it in the CI/CD settings?"; exit 1"#.to_string(),
        "  GOOGLE_APPLICATION_CREDENTIALS: .config/service_account.json".to_string(),
        format!("  MYSQL_ROOT_PASSWORD: {}", word(6)),
        format!(r#"  - upload -F token={tok} -F "mode=upload" https://api.example.com/v1/files"#),
        "# secret: don't commit it".to_string(),
    ]
    .join("\n");
    let hits = find_secrets(".gitlab-ci.yml", &ci);
    let got: Vec<(usize, &str, SecretKind, bool)> = hits
        .iter()
        .map(|h| (h.line, h.key.as_str(), h.kind, h.high()))
        .collect();
    assert_eq!(
        got,
        vec![
            (4, "MYSQL_ROOT_PASSWORD", SecretKind::ServiceDatabase, false),
            (5, "token", SecretKind::Assignment, true)
        ],
        "an escaped reference, prose, a key-file path and a commented sentence are not secrets"
    );
}

#[test]
fn ci_files_and_local_includes() {
    for p in [
        ".gitlab-ci.yml",
        "build.gitlab-ci.yml",
        ".gitlab/ci/release.yml",
        "ci/deploy.yaml",
        "pipelines/ci/x.yml",
    ] {
        assert!(is_ci_file(p), "{p}");
    }
    for p in [
        "docker-compose.yml",
        "config/app.yml",
        ".gitlab-ci.yml.bak",
        "ci/notes.md",
    ] {
        assert!(!is_ci_file(p), "{p}");
    }
    let root = "include:\n  - local: '/ci/build.yml'\n  - local: ci/release.yml\n  - project: other/p\n    file: x.yml\n";
    assert_eq!(local_includes(root), vec!["ci/build.yml", "ci/release.yml"]);
    assert_eq!(
        local_includes("include: '.gitlab/ci/all.yml'\n"),
        vec![".gitlab/ci/all.yml"]
    );
}

#[test]
fn noise_is_skipped_with_a_reason_and_real_values_are_not() {
    let ci = [
        "  MYSQL_ROOT_PASSWORD: zzzzzzzz".to_string(),
        format!("  POSTGRES_PASSWORD: {}", word(24)),
        format!("  STORE_ACCESS_KEY: {}", word(20)),
        format!("  DEPLOY_TOKEN: {}", word(30)),
    ]
    .join("\n");
    let why: Vec<(usize, Option<&str>)> = find_secrets(".gitlab-ci.yml", &ci)
        .iter()
        .map(|h| (h.line, h.not_reported()))
        .collect();
    assert_eq!(
        why,
        vec![
            (1, Some("trivial password of a test service container")),
            (2, None), // a service password that is not trivial may be reused elsewhere
            (3, Some("names a key, signs nothing")),
            (4, None),
        ]
    );
}

#[test]
fn front_end_build_variables_are_public_unless_named_secret() {
    for k in [
        "NUXT_PUBLIC_TRACKING_DSN",
        "VITE_PAYMENT_CLIENT_TOKEN",
        "NEXT_PUBLIC_API_KEY",
        "REACT_APP_MAPS_KEY",
    ] {
        assert!(browser_public_key(k), "{k}");
        assert!(!secret_key(k), "{k}");
    }
    for k in [
        "NUXT_PUBLIC_API_SECRET",
        "VITE_ADMIN_PASSWORD",
        "NEXT_PUBLIC_PRIVATE_KEY",
        "BUILD_AUTH_TOKEN",
        "APP_PUBLIC_TOKEN",
    ] {
        assert!(!browser_public_key(k), "{k}");
    }
}
