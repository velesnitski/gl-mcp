use super::{
    CredentialDelivery, RunnerFacts, RunnerRow, RunnerVerdict, pat_request_error,
    render_access_tokens, render_credential, render_runner_inventory, runner_facts, runner_lag,
    runner_verdict,
};

/// Key-shaped literals never live in the repo, not even fake ones — assembled here.
fn fake_secret() -> String {
    format!("{}{}", "glpat-", "NOTAREALTOKEN000000000")
}

#[test]
fn a_stored_credential_never_appears_in_the_response() {
    // The whole point of the Stored path: the value is not in scope for the
    // renderer, so the response cannot contain it however the text changes.
    let secret = fake_secret();
    let meta = vec!["**ID:** 42".to_string(), "**Scopes:** api".to_string()];
    let out = render_credential(
        "Project access token",
        "ci-push",
        "group/proj",
        &meta,
        &CredentialDelivery::Stored {
            key: "CI_PUSH_TOKEN",
            protected: false,
        },
    );
    assert!(
        !out.contains(&secret),
        "value leaked into a stored response: {out}"
    );
    assert!(
        !out.contains("glpat-"),
        "even the prefix must not appear: {out}"
    );
    assert!(
        out.contains("CI_PUSH_TOKEN"),
        "the variable key is the useful part: {out}"
    );
    assert!(out.contains("**ID:** 42"), "metadata must survive: {out}");
}

#[test]
fn a_revealed_credential_says_it_is_disclosed() {
    // The unsafe path stays available, but it must not look routine.
    let secret = fake_secret();
    let out = render_credential(
        "Deploy token",
        "reader",
        "group/proj",
        &[],
        &CredentialDelivery::Revealed { value: &secret },
    );
    assert!(out.contains(&secret));
    assert!(
        out.contains("disclosed"),
        "the reveal path must name the consequence: {out}"
    );
}

#[test]
fn runner_states_that_look_identical_are_told_apart() {
    let tagged = |t: &[&str], online: bool| RunnerFacts {
        online,
        tags: t.iter().map(|s| s.to_string()).collect(),
        run_untagged: Some(false),
    };
    let untagged_ok = RunnerFacts {
        online: true,
        tags: vec![],
        run_untagged: Some(true),
    };
    let docker = vec!["docker".to_string()];

    // Four situations GitLab renders as the same `pending (0s)`.
    assert_eq!(runner_verdict(&[], &docker), RunnerVerdict::NoRunners);
    assert_eq!(
        runner_verdict(&[tagged(&["docker"], false)], &docker),
        RunnerVerdict::AllOffline
    );
    assert_eq!(
        runner_verdict(&[tagged(&["arm64"], true)], &docker),
        RunnerVerdict::NoTagMatch
    );
    assert_eq!(
        runner_verdict(&[tagged(&["docker"], true)], &docker),
        RunnerVerdict::Eligible
    );

    // An untagged job needs a runner that accepts untagged work — a tagged-only
    // runner sitting online is not eligibility.
    assert_eq!(runner_verdict(&[untagged_ok], &[]), RunnerVerdict::Eligible);
    assert_eq!(
        runner_verdict(&[tagged(&["docker"], true)], &[]),
        RunnerVerdict::NoTagMatch
    );

    // Every tag must be present on one runner, not spread across two.
    let both = vec!["docker".to_string(), "arm64".to_string()];
    assert_eq!(
        runner_verdict(
            &[tagged(&["docker"], true), tagged(&["arm64"], true)],
            &both
        ),
        RunnerVerdict::NoTagMatch
    );
    assert_eq!(
        runner_verdict(&[tagged(&["docker", "arm64"], true)], &both),
        RunnerVerdict::Eligible
    );
}

#[test]
fn delivery_must_be_chosen_before_a_token_exists() {
    // Neither route chosen: refuse up front. Minting a credential nobody can read
    // leaves litter that has to be hunted down later.
    let err = pat_request_error(&["api"], 30, "", false).expect("must refuse");
    assert!(
        err.contains("choose how the credential is delivered"),
        "{err}"
    );
    assert!(err.contains("Nothing was created"), "{err}");

    // Either route on its own is enough.
    assert!(pat_request_error(&["api"], 30, "MY_KEY", false).is_none());
    assert!(pat_request_error(&["api"], 30, "", true).is_none());
}

#[test]
fn scope_and_level_are_validated_up_front() {
    assert!(
        pat_request_error(&[], 30, "K", false).is_some(),
        "empty scopes"
    );
    let err = pat_request_error(&["write_everything"], 30, "K", false).expect("bad scope");
    assert!(err.contains("Invalid scope"), "{err}");
    // write_repository is the whole reason this exists alongside deploy tokens.
    assert!(pat_request_error(&["write_repository"], 40, "K", false).is_none());
    assert!(
        pat_request_error(&["api"], 35, "K", false).is_some(),
        "35 is not a level"
    );
    assert!(
        pat_request_error(&["api"], 0, "K", false).is_some(),
        "0 is not a level"
    );
}

#[test]
fn variable_key_shape_is_checked_before_creation() {
    // GitLab rejects these keys, and finding out afterwards means the token
    // already exists with nowhere to put it.
    let err = pat_request_error(&["api"], 30, "my-key", false).expect("dash is invalid");
    assert!(err.contains("Nothing was created"), "{err}");
    assert!(pat_request_error(&["api"], 30, "MY KEY", false).is_some());
    assert!(pat_request_error(&["api"], 30, "CI_PUSH_TOKEN", false).is_none());
}

#[test]
fn access_tokens_sort_active_by_expiry_and_flag_the_imminent() {
    use serde_json::json;
    let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 10).unwrap();
    let tokens = vec![
        json!({"id": 1, "name": "old", "active": false, "revoked": true, "access_level": 30, "scopes": ["api"], "expires_at": "2026-01-01"}),
        json!({"id": 2, "name": "later", "active": true, "revoked": false, "access_level": 40, "scopes": ["read_api"], "expires_at": "2026-06-01", "last_used_at": "2026-01-09T08:00:00Z"}),
        json!({"id": 3, "name": "soon", "active": true, "revoked": false, "access_level": 30, "scopes": ["write_repository"], "expires_at": "2026-01-15"}),
        json!({"id": 4, "name": "lapsed", "active": false, "revoked": false, "access_level": 30, "scopes": [], "expires_at": "2026-01-05"}),
    ];
    let out = render_access_tokens("g/p", &tokens, today);
    assert!(out.contains("4 (2 active)"));
    let pos = |n: &str| out.find(&format!("| {n} |")).unwrap();
    assert!(pos("soon") < pos("later"), "active, soonest expiry first");
    assert!(
        pos("later") < pos("old") && pos("later") < pos("lapsed"),
        "inactive last"
    );
    assert!(
        out.contains("2026-01-15 ⚠️ 5d"),
        "expiry within 7 days flagged"
    );
    assert!(!out.contains("2026-06-01 ⚠️"));
    assert!(
        !out.contains("2026-01-05 ⚠️"),
        "an inactive token is not flagged as expiring"
    );
    assert!(out.contains("| revoked |") && out.contains("| expired |"));
    assert!(out.contains("Maintainer") && out.contains("| 2026-01-09 |"));
    assert_eq!(
        render_access_tokens("g/p", &[], today),
        "No access tokens on **g/p**."
    );
}

#[test]
fn runner_facts_read_tags_and_status_forms() {
    use serde_json::json;
    let f = runner_facts(&[
        json!({"status": "online", "tag_list": ["docker", "linux"], "run_untagged": false}),
        json!({"online": false, "tag_list": []}),
    ]);
    assert!(f[0].online && f[0].tags == ["docker", "linux"] && f[0].run_untagged == Some(false));
    assert!(
        !f[1].online && f[1].run_untagged.is_none(),
        "an absent run_untagged is unknown, never assumed true"
    );
    let paused = runner_facts(&[json!({"status": "online", "paused": true})]);
    assert!(!paused[0].online, "a paused runner takes no jobs");
}

#[test]
fn runner_inventory_orders_by_version_and_flags_unsupported_majors() {
    assert_eq!(runner_lag("19.2.4", "19.2.9"), "current");
    assert_eq!(runner_lag("19.0.1", "19.2.9"), "2 minor behind");
    assert_eq!(runner_lag("15.9.1", "19.2.9"), "⚠️ 4 major behind");
    assert_eq!(runner_lag("", "19.2.9"), "?");
    let row = |id, v: &str, state: &str| RunnerRow {
        id,
        version: v.into(),
        state: state.into(),
        kind: "instance_type".into(),
        ..Default::default()
    };
    let out = render_runner_inventory(
        "19.2.9",
        &[
            row(2, "19.2.4", "online"),
            row(1, "15.9.1", "online"),
            row(3, "18.11.3", "paused"),
        ],
        false,
        false,
    );
    assert!(out.starts_with(
        "**Runners: 3** (2 online) · instance GitLab 19.2.9 · ⚠️ 2 on an older major"
    ));
    let ids: Vec<&str> = out
        .lines()
        .filter(|l| l.starts_with("| ") && !l.starts_with("| ID"))
        .map(|l| l.split('|').nth(1).unwrap().trim())
        .collect();
    assert_eq!(ids, ["1", "3", "2"], "oldest version first");
    assert!(out.contains("| instance |") && out.contains("_untagged only_"));
}

#[test]
fn unreadable_runner_settings_are_unknown_not_a_match() {
    use serde_json::json;
    // The project runner list as GitLab returns it: no tag_list, no run_untagged.
    let listed =
        runner_facts(&[json!({"id": 2, "status": "online", "runner_type": "instance_type"})]);
    assert_eq!(runner_verdict(&listed, &[]), RunnerVerdict::Unknown);
    assert_eq!(
        runner_verdict(&listed, &["docker".to_string()]),
        RunnerVerdict::Unknown
    );
    // Once the runner's own record is merged in, the verdict is definite.
    let detailed = runner_facts(&[
        json!({"status": "online", "tag_list": ["docker", "dind"], "run_untagged": false}),
    ]);
    assert_eq!(runner_verdict(&detailed, &[]), RunnerVerdict::NoTagMatch);
    assert_eq!(
        runner_verdict(&detailed, &["docker".to_string()]),
        RunnerVerdict::Eligible
    );
}
