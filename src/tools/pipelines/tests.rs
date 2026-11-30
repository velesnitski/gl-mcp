use super::{
    error_signature, explain_refused_pipeline, failure_class, grep_lines, http_status, human_secs,
    is_automated_source, normalize_signature, pipeline_end_ts, redact_log, render_ci_lint,
    render_created_pipeline, render_lint, render_runner_check, render_schedules, render_variable,
    strip_ansi, valid_variable_key, wall_clock_secs,
};

#[test]
fn curl_style_error_codes_are_classified() {
    // The commonest real shape, and the one the first cut missed: curl reports
    // "returned error: <code>", where the context word is `error`.
    assert_eq!(
        http_status("curl: (22) The requested URL returned error: 422"),
        Some(422)
    );
    assert_eq!(http_status("error: 403"), Some(403));
    assert_eq!(
        failure_class(
            "",
            "script_failure",
            "curl: (22) The requested URL returned error: 422"
        ),
        "config"
    );
}

#[test]
fn pipeline_end_falls_back_to_updated_at_when_terminal() {
    // The list endpoint carries no `finished_at`; without a fallback every
    // aggregate median was empty and printed "n/a".
    let listed = serde_json::json!({
        "created_at": "2026-08-18T10:00:00Z",
        "updated_at": "2026-08-18T10:05:00Z",
    });
    assert_eq!(
        pipeline_end_ts(&listed, "success"),
        Some("2026-08-18T10:05:00Z")
    );
    assert_eq!(
        pipeline_end_ts(&listed, "failed"),
        Some("2026-08-18T10:05:00Z")
    );

    // Still running: `updated_at` is a heartbeat, not a completion — refuse it
    // rather than feeding elapsed-so-far into a duration median.
    assert_eq!(pipeline_end_ts(&listed, "running"), None);
    assert_eq!(pipeline_end_ts(&listed, "pending"), None);

    // A real `finished_at` always wins.
    let detailed = serde_json::json!({
        "created_at": "2026-08-18T10:00:00Z",
        "updated_at": "2026-08-18T10:09:00Z",
        "finished_at": "2026-08-18T10:04:00Z",
    });
    assert_eq!(
        pipeline_end_ts(&detailed, "success"),
        Some("2026-08-18T10:04:00Z")
    );
}

#[test]
fn redact_log_masks_key_material() {
    // PEM armour is assembled at runtime too, for the same reason as the token.
    let armour = |edge: &str| format!("-----{edge} {}{}-----", "PRIVATE ", "KEY");
    // Bodies are encoded at run time as well: no key- or cert-shaped blob in the tree.
    use base64::Engine as _;
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let (key_body, cert_body) = (
        b64(&"fixture key body ".repeat(4)),
        b64(&"fixture cert body ".repeat(4)),
    );
    let log = format!(
        "+ export 'ENVIRONMENT=prod'\n{}\n{key_body}\n{}\n{{\"SERVICE_CA_CRT\":\"{cert_body}\"}}\n",
        armour("BEGIN"),
        armour("END"),
    );
    // The token shape is assembled at runtime: a key-shaped literal must never
    // sit in the repo, not even a fake one — it trips secret scanners and
    // teaches the pattern by example.
    let fake_pat = format!("{}{}", "glpat-", "NOTAREALTOKEN000000000");
    let log = format!("{log}+ header 'PRIVATE-TOKEN: {fake_pat}'\n");
    let out = redact_log(&log);
    assert!(
        out.contains("<redacted PEM block>"),
        "PEM body must not survive"
    );
    assert!(!out.contains(&key_body[..24]), "key body leaked: {out}");
    assert!(!out.contains(&cert_body[..24]), "cert body leaked: {out}");
    assert!(!out.contains(&fake_pat), "PAT shape leaked: {out}");
    // Non-secret context is preserved — a redactor that eats the log is useless.
    assert!(
        out.contains("ENVIRONMENT=prod"),
        "benign values must survive: {out}"
    );
}

#[test]
fn redact_log_keeps_short_and_empty_values_visible() {
    // "The variable was never set" is the most common CI fault there is, and a
    // blanked-out empty token looks identical to a present one. This exact shape
    // was the root cause of a live 422.
    let log = "+ send --header 'infra_auth_token: ' --to deploy-endpoint";
    let out = redact_log(log);
    assert!(
        out.contains("infra_auth_token: "),
        "empty token must stay visible: {out}"
    );
    assert!(
        !out.contains("<redacted>"),
        "nothing here is a credential: {out}"
    );

    let short = redact_log("API_KEY=abc123");
    assert!(
        short.contains("abc123"),
        "6 chars is not a credential: {short}"
    );
}

#[test]
fn http_status_needs_context_not_a_bare_number() {
    // Status words, in the forms CI logs actually use.
    assert_eq!(
        http_status("Error: status code 401 from provider"),
        Some(401)
    );
    assert_eq!(http_status("HTTP 503 while calling the API"), Some(503));
    assert_eq!(http_status("request returned 422"), Some(422));
    assert_eq!(http_status("status-code=404"), Some(404));
    // Canonical reason phrase carries a code with no status word at all.
    assert_eq!(
        http_status("got 403 Forbidden from the registry"),
        Some(403)
    );
    // A bare number is not a status: durations and counts must not be read as one.
    assert_eq!(http_status("provisioning took 403 ms"), None);
    assert_eq!(http_status("wrote 5024 bytes"), None);
    // 2xx/3xx are not failures.
    assert_eq!(http_status("HTTP 200 OK"), None);
}

#[test]
fn classifies_by_http_status() {
    // Auth/permission/validation: retrying repeats the identical failure.
    assert_eq!(
        failure_class("", "script_failure", "HTTP 401 unauthorized"),
        "config"
    );
    assert_eq!(
        failure_class("", "script_failure", "status code 403"),
        "config"
    );
    assert_eq!(
        failure_class("", "script_failure", "response 422 unprocessable"),
        "config"
    );
    // Server-side and throttling: worth another attempt.
    assert_eq!(
        failure_class("", "script_failure", "HTTP 429 too many requests"),
        "transient"
    );
    assert_eq!(
        failure_class("", "script_failure", "status 503 service unavailable"),
        "transient"
    );
}

#[test]
fn numeric_codes_survive_signature_masking() {
    // Regression: signatures are normalized before classification, and
    // normalization masks digit runs — so a code tested against the signature
    // is already gone. It has to be read from the log.
    let sig = normalize_signature("Error: upstream call failed with a bad gateway response");
    assert!(
        !sig.contains("502"),
        "precondition: signature carries no code"
    );
    assert_eq!(
        failure_class(
            &sig,
            "script_failure",
            "server responded: HTTP 502 bad gateway\n"
        ),
        "transient"
    );
}

#[test]
fn state_drift_outranks_a_404_status() {
    // A delete that 404s has reached its desired end state — reconcile, don't
    // treat it as broken configuration.
    assert_eq!(
        failure_class(
            "",
            "script_failure",
            "Error deleting folder: status-code=404 not found"
        ),
        "state"
    );
}

#[test]
fn grep_lines_numbers_matches_and_keeps_the_last_ones() {
    let log = "start\nWARN one\nmiddle\nWARN two\nWARN three\ndone";
    let re = regex::RegexBuilder::new("warn")
        .case_insensitive(true)
        .build()
        .unwrap();

    let (total, hits) = grep_lines(log, &re, 10);
    assert_eq!(total, 3);
    // 1-indexed line numbers, so they line up with an editor.
    assert_eq!(
        hits,
        vec![(2, "WARN one"), (4, "WARN two"), (5, "WARN three")]
    );

    // Over the cap: keep the LAST matches — the decisive error is near the end.
    let (total, hits) = grep_lines(log, &re, 2);
    assert_eq!(total, 3, "total still reports everything found");
    assert_eq!(hits, vec![(4, "WARN two"), (5, "WARN three")]);

    // No match is not an error.
    let none = regex::Regex::new("nothing-here").unwrap();
    assert_eq!(grep_lines(log, &none, 5), (0, vec![]));
}

#[test]
fn strips_csi_color_and_erase_codes() {
    // Real GitLab-trace shape: color codes + erase-line + carriage return.
    let raw = "\u{1b}[0K\u{1b}[32;1m$ docker login\u{1b}[0;m\r\nError: unauthorized";
    assert_eq!(strip_ansi(raw), "$ docker login\nError: unauthorized");
}

#[test]
fn leaves_plain_text_untouched() {
    assert_eq!(strip_ansi("plain log line"), "plain log line");
    // A lone ESC drops only the following byte, not real content.
    assert_eq!(strip_ansi("a\u{1b}Xb"), "ab");
}

// ── Trigger-variable redaction (security-critical: default-deny) ──

#[test]
fn identifier_values_are_shown() {
    assert!(
        render_variable("ORG_UUID", "b1e2c3d4-0000-4a5b-8c9d-1234567890ab").contains("b1e2c3d4")
    );
    assert!(render_variable("NODE_TYPE", "gateway").contains("`gateway`"));
    assert!(render_variable("ENVIRONMENT", "prod").contains("`prod`"));
}

#[test]
fn secretish_keys_are_always_redacted() {
    // Every one of these is short and identifier-shaped, so only the
    // secret-ish check can save them.
    for key in [
        "VAULT_CLIENT_SECRET",
        "VAULT_CLIENT_ID", // half a credential pair — denied despite _ID
        "CI_JOB_TOKEN",
        "TF_VAR_api_key",
        "DB_PASSWORD",
        "PRIVATE_KEY",
        "SESSION_ID",
    ] {
        let out = render_variable(key, "abc123");
        assert!(out.contains("<redacted>"), "{key} leaked: {out}");
        assert!(!out.contains("abc123"), "{key} leaked its value: {out}");
    }
}

#[test]
fn unknown_or_odd_shaped_values_are_redacted() {
    // Not identifier-shaped → redacted even though the key looks harmless.
    assert!(render_variable("SOMETHING", "whatever").contains("<redacted>"));
    // Identifier-shaped key but a long/odd value → still redacted.
    let long = "x".repeat(200);
    assert!(render_variable("ORG_UUID", &long).contains("<redacted>"));
    assert!(render_variable("ORG_UUID", "has spaces and $ymbols").contains("<redacted>"));
}

// ── Failure triage ──

#[test]
fn terraform_config_error_is_extracted_and_not_retryable() {
    let log = "\
2026-01-01T00:00:00Z 01O Plan: 5 to add, 0 to change, 3 to destroy.
2026-01-01T00:00:00Z 01E │ Error: Missing required configuration
2026-01-01T00:00:00Z 01E │ The 'server_url' must be set (via EXAMPLE_SERVER_URL).
2026-01-01T00:00:00Z 00O ERROR: Job failed: exit code 1";
    let sig = error_signature(log).expect("signature");
    assert!(
        sig.starts_with("Error: Missing required configuration"),
        "got: {sig}"
    );
    // The generic trailer must not win over the specific cause.
    assert!(!sig.to_lowercase().contains("job failed"));
    assert_eq!(failure_class(&sig, "script_failure", ""), "config");
}

#[test]
fn generic_trailer_is_only_a_fallback() {
    let log = "some output\nERROR: Job failed: exit code 137";
    let sig = error_signature(log).expect("signature");
    assert!(sig.to_lowercase().contains("job failed"));
}

#[test]
fn transient_failures_are_classified_retryable() {
    assert_eq!(failure_class("", "runner_system_failure", ""), "transient");
    assert_eq!(
        failure_class("", "stuck_or_timeout_failure", ""),
        "transient"
    );
    assert_eq!(
        failure_class("Error: dial tcp: i/o timeout", "script_failure", ""),
        "transient"
    );
    assert_eq!(
        failure_class("Error: 429 too many requests", "script_failure", ""),
        "transient"
    );
}

#[test]
fn unrecognized_failures_are_not_advertised_as_retryable() {
    assert_eq!(
        failure_class("Error: something novel exploded", "script_failure", ""),
        "unknown"
    );
}

/// Volatile IDs collapse so repeated instances of one fault cluster together.
#[test]
fn signatures_cluster_across_runs() {
    let a =
        normalize_signature("Error: node 7f3a1b2c-0000-4111-8222-333344445555 failed after 1234ms");
    let b =
        normalize_signature("Error: node 9c8d7e6f-1111-4222-8333-444455556666 failed after 987ms");
    assert_eq!(a, b, "same fault should normalize identically");
}

/// Real clusters that landed in "unknown" on the first live run.
#[test]
fn real_world_config_errors_are_recognized() {
    for sig in [
        "Error: Missing Hypervisor API Endpoint",
        "Error: Reference to undeclared resource",
        "Error: ttl must be set to 1 when `proxied` is true",
        "Error: Not Found for url: https://example/api/v3/secrets/raw",
    ] {
        assert_eq!(
            failure_class(sig, "script_failure", ""),
            "config",
            "should be config: {sig}"
        );
    }
}

/// Both halves of a real state-drift loop: a create that collides with an
/// existing object, and a delete that finds nothing. Same "don't retry"
/// verdict as config, but a different fix — so they get their own class.
#[test]
fn state_drift_is_distinguished_from_config() {
    let create_collision = "Error: Error creating project secret folder\n\
        Unsuccessful response [POST /api/v1/folders] [status-code=400] \
        [message=\"Folder with name 'abc' already exists in path '/x/y'\"]";
    assert_eq!(
        failure_class(
            "Error: Error creating project secret folder",
            "script_failure",
            create_collision
        ),
        "state"
    );

    let delete_missing = "module.x.thing: Destroying... [id=1]\n\
        Error: Error deleting secret folder\n\
        Unsuccessful response [DELETE /api/v2/folders/1] [status-code=404] \
        [message=\"Folder with path '/x/y' not found\"]";
    assert_eq!(
        failure_class(
            "Error: Error deleting secret folder",
            "script_failure",
            delete_missing
        ),
        "state"
    );

    // A genuine config error must NOT be swept into the state bucket.
    assert_eq!(
        failure_class(
            "Error: Missing Hypervisor API Endpoint",
            "script_failure",
            "endpoint must be set"
        ),
        "config"
    );
}

#[test]
fn wall_clock_and_human_duration() {
    // The shape that motivated this: long elapsed time, seconds of work.
    let wall = wall_clock_secs("2026-05-27T10:28:57Z", "2026-05-27T12:06:16Z").unwrap();
    assert_eq!(human_secs(wall), "1h 37m");
    assert_eq!(human_secs(26.0), "26s");
    assert_eq!(human_secs(252.0), "4m 12s");
    // Unparseable or reversed timestamps yield nothing rather than a bogus number.
    assert!(wall_clock_secs("", "").is_none());
    assert!(wall_clock_secs("2026-05-27T12:00:00Z", "2026-05-27T10:00:00Z").is_none());
}

/// A message that is mostly digits must not be masked into oblivion —
/// the first live run produced a useless `error: …` cluster this way.
#[test]
fn numeric_heavy_messages_keep_their_text() {
    let sig = normalize_signature("error: 5432109876");
    assert_ne!(sig, "error: …", "masker ate the whole message");
    assert!(sig.contains("5432109876"), "got: {sig}");
    // A wordy message still masks its volatile parts.
    let wordy = normalize_signature("Error: node 12345678 unreachable after retry");
    assert!(
        wordy.contains('…') && wordy.contains("unreachable"),
        "got: {wordy}"
    );
}

#[test]
fn source_classification_splits_production_from_dev_ci() {
    for s in ["trigger", "api", "schedule", "web", "pipeline"] {
        assert!(is_automated_source(s), "{s} should count as automated");
    }
    for s in ["push", "merge_request_event"] {
        assert!(!is_automated_source(s), "{s} should count as dev CI");
    }
}

#[test]
fn schedules_that_cannot_run_are_called_out() {
    use serde_json::json;
    let out = render_schedules(
        "g/p",
        &[
            json!({"id": 1, "description": "nightly", "ref": "main", "cron": "0 3 * * *", "cron_timezone": "UTC",
               "next_run_at": "2026-01-02T03:00:00Z", "active": true, "owner": {"username": "ada", "state": "active"}}),
            json!({"id": 2, "description": "weekly", "ref": "main", "cron": "0 4 * * 1", "active": true,
               "owner": {"username": "bob", "state": "blocked"}}),
            json!({"id": 3, "description": "orphan", "ref": "main", "cron": "0 5 * * *", "active": true, "owner": null}),
            json!({"id": 4, "description": "off", "ref": "main", "cron": "0 6 * * *", "active": false, "owner": {"username": "ada"}}),
        ],
    );
    assert!(out.contains("| @ada | active |"));
    assert!(out.contains("⚠️ owner blocked — will not run"));
    assert!(out.contains("⚠️ no owner — will not run"));
    assert!(out.contains("| inactive |"));
    assert_eq!(
        render_schedules("g/p", &[]),
        "No pipeline schedules on **g/p**."
    );
}

#[test]
fn created_pipeline_never_echoes_variable_values() {
    use serde_json::json;
    let vars: std::collections::BTreeMap<String, String> =
        [("DEPLOY_ENV".to_string(), "s3cr3t-value".to_string())].into();
    let out = render_created_pipeline(
        "g/p",
        &json!({"id": 7, "ref": "main", "status": "created", "web_url": "https://gitlab.example.com/g/p/-/pipelines/7"}),
        &vars,
    );
    assert!(out.contains("#7") && out.contains("`DEPLOY_ENV`") && !out.contains("s3cr3t"));
    assert!(
        valid_variable_key("REPORT_1") && !valid_variable_key("A-B") && !valid_variable_key("")
    );
}

#[test]
fn refused_pipeline_says_rules_from_config_from_ref() {
    let rules = explain_refused_pipeline(
        "main",
        "Pipeline will not run for the selected trigger. The rules configuration prevented any jobs from being added to the pipeline.",
    );
    assert!(rules.contains("rules") && rules.contains("variable"));
    let cfg = explain_refused_pipeline(
        "main",
        "jobs:build:script config should be a string or a nested array of strings up to 10 levels deep",
    );
    assert!(cfg.contains("invalid"));
    let r = explain_refused_pipeline("nope", "Reference not found");
    assert!(r.contains("does not exist"));
    // GitLab 18 wording, as JSON: rules, not an invalid file, and no braces.
    let empty = explain_refused_pipeline(
        "main",
        r#"{"base":["The resulting pipeline would have been empty. Review the rules configuration for the relevant jobs."]}"#,
    );
    assert!(empty.contains("No job's `rules` matched") && !empty.contains("invalid"));
    assert!(!empty.contains("{\"base\""), "raw JSON leaked: {empty}");
}

#[test]
fn ci_lint_report_verdict_errors_and_quoting_hint() {
    use serde_json::json;
    let bad = json!({"valid": false, "errors": ["jobs:build:script config should be a string or a nested array of strings up to 10 levels deep"], "warnings": ["w"], "includes": []});
    let out = render_ci_lint("`feature`", &bad);
    assert!(out.starts_with("**CI Lint — `feature`:** ❌ 1 error(s)"));
    assert!(
        out.contains("- jobs:build:script")
            && out.contains("⚠️ w")
            && out.contains("quote the whole line")
    );
    let ok = render_ci_lint(
        "`main`",
        &json!({"valid": true, "errors": [], "warnings": [], "includes": [{}, {}]}),
    );
    assert_eq!(
        ok,
        "**CI Lint — `main`:** valid ✅\n_2 included file(s) resolved._"
    );
}

#[test]
fn lint_names_the_offending_keys_or_clears_the_file() {
    use serde_json::json;
    let bad = json!({"valid": false, "errors": ["jobs:build:script config should be a string or a nested array of strings up to 10 levels deep"], "warnings": []});
    let out = render_lint(Some(&bad));
    assert!(out.contains("1 error(s)") && out.contains("- jobs:build:script"));
    let ok = render_lint(Some(
        &json!({"valid": true, "errors": [], "warnings": ["w1"]}),
    ));
    assert!(ok.contains("not the cause") && ok.contains("⚠️ w1"));
    assert!(render_lint(None).contains("unavailable"));
}

#[test]
fn runner_check_tells_queued_from_unrunnable_and_unknown() {
    use serde_json::json;
    let pending = vec![("build", vec!["docker".to_string()]), ("lint", vec![])];
    let runners = vec![json!({"online": true, "tag_list": ["docker"], "run_untagged": false})];
    let out = render_runner_check(&pending, Some(&runners)).join("\n");
    assert!(out.contains("⏳ **build** (tags `docker`): an online runner matches"));
    assert!(out.contains("❌ **lint** (untagged): no online runner accepts"));
    // Nothing attached is a different verdict from "could not look".
    assert!(
        render_runner_check(&pending, Some(&[]))
            .join("\n")
            .contains("no runner is attached")
    );
    let unknown = render_runner_check(&pending, None).join("\n");
    assert!(unknown.contains("unavailable") && !unknown.contains("no runner is attached"));
}

#[test]
fn assignment_redaction_measures_the_unquoted_value_and_starts_at_eight() {
    // Seven characters stay visible, eight are redacted — quotes do not count.
    let seven = ["PASSWORD=\"", "abcdefg", "\""].concat();
    assert_eq!(
        redact_log(&seven),
        seven,
        "quoted seven-character value stays visible"
    );
    let eight = ["PASSWORD=", "abcdefgh"].concat();
    assert!(!redact_log(&eight).contains("abcdefgh"));
    let single = ["TOKEN='", "abcdefg", "'"].concat();
    assert_eq!(redact_log(&single), single);
}

#[test]
fn region_and_tier_values_are_shown_as_identifiers() {
    assert_eq!(
        render_variable("AWS_REGION", "eu-west-1"),
        "- `AWS_REGION` = `eu-west-1`"
    );
    assert_eq!(render_variable("TIER", "gold"), "- `TIER` = `gold`");
    assert_eq!(render_variable("DEPLOY_ID", "42"), "- `DEPLOY_ID` = `42`");
}
