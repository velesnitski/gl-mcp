use super::ListCommitsParams;

#[test]
fn ref_name_is_accepted_as_an_alias_for_branch() {
    // The failure this guards against: a caller passes `ref_name` (what
    // search_code, list_pipelines and the GitLab API all call it), serde drops
    // the unknown field, and the call silently falls back to the default branch —
    // returning a plausible wrong list with no error.
    let p: ListCommitsParams = serde_json::from_value(serde_json::json!({
        "project_id": "group/proj",
        "ref_name": "feat/x",
    }))
    .expect("ref_name must deserialize");
    assert_eq!(p.branch.as_deref(), Some("feat/x"));

    // The canonical name still works.
    let p: ListCommitsParams = serde_json::from_value(serde_json::json!({
        "project_id": "group/proj",
        "branch": "feat/y",
    }))
    .expect("branch must deserialize");
    assert_eq!(p.branch.as_deref(), Some("feat/y"));
}
