//! adoption: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Count `.md` blobs in a repository tree path. Returns 0 on any error (404 is normal).
pub(super) async fn count_md_files(
    client: &GitLabClient,
    project_id: u64,
    path: &str,
    per_page: &str,
) -> usize {
    let entries: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/tree"),
            &[("path", path), ("per_page", per_page)],
        )
        .await
        .or_default_logged();
    entries
        .iter()
        .filter(|e| {
            e["type"].as_str() == Some("blob")
                && e["name"].as_str().is_some_and(|n| n.ends_with(".md"))
        })
        .count()
}

/// Count skills under `.claude/skills`. Supports both layouts: flat `<name>.md`
/// files and the directory format `<name>/SKILL.md` (each subdirectory = one skill).
pub(super) async fn count_skills(client: &GitLabClient, project_id: u64) -> usize {
    let entries: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/tree"),
            &[("path", ".claude/skills"), ("per_page", "100")],
        )
        .await
        .or_default_logged();
    entries
        .iter()
        .filter(|e| match e["type"].as_str() {
            Some("blob") => e["name"].as_str().is_some_and(|n| n.ends_with(".md")),
            Some("tree") => true, // directory-format skill
            _ => false,
        })
        .count()
}

pub(super) async fn scan_repo(
    client: &GitLabClient,
    project_id: u64,
    default_branch: &str,
    since: &str,
) -> RepoMarkers {
    let mut m = RepoMarkers::default();

    // 1. Root tree
    let root: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/tree"),
            &[("per_page", "100")],
        )
        .await
        .or_default_logged();

    let mut has_claude_dir = false;
    let mut need_docs_check = false;
    let mut need_github_check = false;

    for entry in &root {
        let name = entry["name"].as_str().unwrap_or("");
        let is_tree = entry["type"].as_str() == Some("tree");
        match (name, is_tree) {
            ("CLAUDE.md", false) => m.claude_md = true,
            ("AGENTS.md", false) => m.agents_md = true,
            (".claude", true) => has_claude_dir = true,
            (".mcp.json", false) => m.mcp_json = true,
            (".cursorrules", false) | (".cursor", true) => m.cursor = true,
            // Tool-agnostic: non-Claude assistants leave their own configs. Detect
            // them so a Copilot-/Aider-/Windsurf-only repo isn't scored "no AI".
            (".windsurfrules", false) | (".windsurf", true) => push_other(&mut m, "windsurf"),
            (".aider.conf.yml", false) | (".aiderignore", false) => push_other(&mut m, "aider"),
            (".continue", true) => push_other(&mut m, "continue"),
            (".clinerules", false) => push_other(&mut m, "cline"),
            (".junie", true) => push_other(&mut m, "junie"), // JetBrains agent
            ("GEMINI.md", false) | (".gemini", true) => push_other(&mut m, "gemini"),
            (".kilocode", true) => push_other(&mut m, "kilo code"),
            (".roo", true) | (".roomodes", false) => push_other(&mut m, "roo code"),
            ("opencode.json", false) | (".opencode", true) => push_other(&mut m, "opencode"),
            (".openhands", true) => push_other(&mut m, "openhands"),
            // Committed agent-memory infra (persistent across sessions): a code
            // graph, a Cline memory-bank, or Serena's store.
            (".codebase-memory", true) | ("memory-bank", true) | (".serena", true) => {
                m.codebase_memory = true
            }
            ("llms.txt", false) | ("llms-full.txt", false) => m.llms_txt = true,
            // Hook-driven automation living in a root hooks dir under a few names.
            ("githooks", true) | (".githooks", true) => m.hooks = true,
            (".github", true) => need_github_check = true,
            (".tasks", true) => m.tasks_dir = true,
            ("docs", true) => need_docs_check = true,
            _ => {}
        }
    }

    // Copilot's instructions live nested under `.github/`; one cheap tree read,
    // only when a `.github/` dir exists.
    if need_github_check {
        let gh_tree: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/tree"),
                &[("path", ".github"), ("per_page", "100")],
            )
            .await
            .or_default_logged();
        if gh_tree
            .iter()
            .any(|e| e["name"].as_str() == Some("copilot-instructions.md"))
        {
            push_other(&mut m, "copilot");
        }
    }

    // 2. .claude directory contents
    if has_claude_dir {
        let claude_tree: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/tree"),
                &[("path", ".claude"), ("per_page", "100")],
            )
            .await
            .or_default_logged();

        let mut has_agents = false;
        let mut has_skills = false;
        for entry in &claude_tree {
            let name = entry["name"].as_str().unwrap_or("");
            let is_tree = entry["type"].as_str() == Some("tree");
            match (name, is_tree) {
                ("agents", true) => has_agents = true,
                ("skills", true) => has_skills = true,
                ("commands", true) => m.commands = true,
                ("hooks", true) => m.hooks = true,
                ("output-styles", true) => m.output_styles = true,
                ("plugins", true) => m.plugins = true,
                ("settings.json", false) => m.shared_settings = true,
                _ => {}
            }
        }

        if has_agents {
            m.agents_count = count_md_files(client, project_id, ".claude/agents", "100").await;
        }
        if has_skills {
            m.skills_count = count_skills(client, project_id).await;
        }
    }

    // 3. ADR practice — 404 is normal (no docs/adr dir), treated as 0
    if need_docs_check {
        m.adr_count = count_md_files(client, project_id, "docs/adr", "20").await;
    }

    // 4. CLAUDE.md size (quality check)
    if m.claude_md {
        let ref_name = if default_branch.is_empty() {
            "HEAD"
        } else {
            default_branch
        };
        let file: Option<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/files/CLAUDE.md"),
                &[("ref", ref_name)],
            )
            .await
            .ok();
        m.claude_md_size = file.as_ref().and_then(|f| f["size"].as_u64()).unwrap_or(0);
        // The response already carries the content: count lines at no extra request.
        m.claude_md_lines = file
            .as_ref()
            .and_then(|f| crate::tools::encoding::file_text(f).ok())
            .map(|t| t.lines().count())
            .unwrap_or(0);
    }

    // 4b. Committed MCP config: a literal credential there is a published secret.
    if m.mcp_json {
        let ref_name = if default_branch.is_empty() {
            "HEAD"
        } else {
            default_branch
        };
        let raw = client
            .get_text(
                &format!("/projects/{project_id}/repository/files/.mcp.json/raw"),
                &[("ref", ref_name)],
            )
            .await;
        m.mcp_json_inline_secret = raw.is_ok_and(|text| mcp_json_inline_secret(&text));
    }

    // 5. AI commit usage across ALL branches (one page is enough). Feature branches
    // carry trailers that squash-merge strips from the default branch.
    let commits: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/commits"),
            &[("since", since), ("per_page", "100"), ("all", "true")],
        )
        .await
        .or_default_logged();

    m.total_commits = commits.len();
    m.ai_commits = count_ai_commits(&commits);
    for (cost, output, cache_read) in commits
        .iter()
        .filter_map(|c| parse_ai_spend(c["message"].as_str().unwrap_or("")))
    {
        m.ai_spend_commits += 1;
        m.ai_spend_cost += cost;
        m.ai_spend_output += output;
        m.ai_spend_cache_read += cache_read;
    }
    let (ai_set, all_set) = collect_author_sets(&commits);
    m.ai_author_set = ai_set;
    m.all_author_set = all_set;
    if m.ai_commits > 0 {
        let (authors, tools, sample) = ai_usage_details(&commits);
        m.ai_authors = authors;
        m.ai_tools = tools;
        m.ai_sample = sample;
    }

    // 5b. Default-branch-only recount — detects squash-hidden usage. Only worth a
    // call when all-branch trailers exist at all.
    if m.ai_commits > 0 {
        let default_commits: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/commits"),
                &[("since", since), ("per_page", "100")],
            )
            .await
            .or_default_logged();
        m.ai_commits_default = count_ai_commits(&default_commits);
    }

    // 6. Agent activity without attribution: recent commits touching .tasks / .claude.
    // Only queried for repos that have the marker — no extra calls for unmarked repos.
    if m.tasks_dir {
        m.tasks_recent_commits = count_path_commits(client, project_id, ".tasks", since).await;
    }
    if has_claude_dir {
        m.claude_recent_commits = count_path_commits(client, project_id, ".claude", since).await;
    }

    // 7. Branch radar: AI-named feature branches = in-flight work, even before any
    // config lands on the default branch. sort=updated_desc so recently active
    // branches land in the first page — alphabetical default buried real hits
    // below the per_page cutoff on branch-heavy repos.
    let branches: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/branches"),
            &[("per_page", "100"), ("sort", "updated_desc")],
        )
        .await
        .or_default_logged();
    m.branch_hits = branches
        .iter()
        .filter_map(|b| b["name"].as_str())
        .filter(|n| is_ai_branch(n))
        .take(3)
        .map(String::from)
        .collect();

    // 8. MR description scan — the most reliable usage signal: GitLab squash drops
    // commit trailers, but MR descriptions survive. Only for repos with any signal.
    if m.has_any_marker() || !m.branch_hits.is_empty() {
        let mrs: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/merge_requests"),
                &[
                    ("updated_after", since),
                    ("state", "all"),
                    ("per_page", "50"),
                ],
            )
            .await
            .or_default_logged();
        m.total_mr_count = mrs.len();
        m.ai_mr_count = mrs
            .iter()
            .filter(|mr| is_ai_mr_description(mr["description"].as_str().unwrap_or("")))
            .count();
        (m.ai_mr_merged, m.ai_mr_unreviewed) = unreviewed_ai_merges(&mrs);
    }

    // 9. ADR cadence — is the decision log alive or a one-time import?
    if m.adr_count > 0 {
        m.adr_recent_commits = count_path_commits(client, project_id, "docs/adr", since).await;
    }

    // 10. Config staleness — last commit ever touching CLAUDE.md (no since filter).
    if m.claude_md {
        let touches: Vec<Value> = client
            .get(
                &format!("/projects/{project_id}/repository/commits"),
                &[("path", "CLAUDE.md"), ("per_page", "1")],
            )
            .await
            .or_default_logged();
        m.claude_md_last_touch = touches
            .first()
            .and_then(|c| c["created_at"].as_str())
            .map(String::from);
        // Stale = last touch predates the scan window AND >= 30 commits in the window
        // (window count is only a lower bound on commits since the touch, hence "30+").
        let touched_before_window = m
            .claude_md_last_touch
            .as_deref()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .zip(chrono::DateTime::parse_from_rfc3339(since).ok())
            .map(|(touch, start)| touch < start)
            .unwrap_or(false);
        m.claude_md_stale = touched_before_window && m.total_commits >= 30;
    }

    m
}

/// Count commits touching `path` since the window start. Returns 0 on any error.
pub(super) async fn count_path_commits(
    client: &GitLabClient,
    project_id: u64,
    path: &str,
    since: &str,
) -> usize {
    let commits: Vec<Value> = client
        .get(
            &format!("/projects/{project_id}/repository/commits"),
            &[("path", path), ("since", since), ("per_page", "20")],
        )
        .await
        .or_default_logged();
    commits.len()
}

/// Scan a GitLab group: list projects, skip dormant repos, detect AI adoption
/// markers per repo (10× concurrent). Pure data — no formatting.
pub(crate) async fn scan_group(
    client: &GitLabClient,
    group_path: &str,
    days: u32,
    dormant_days: u32,
) -> Result<AdoptionScan> {
    let encoded = urlencoding::encode(group_path);

    // Step 1: list group projects (max 3 pages = 300 repos).
    //
    // If that yields nothing, the path may be a SINGLE PROJECT rather than a
    // group — "how is this one repo doing?" is the most common real question, and
    // without this it could not be answered by the tool at all. Resolving the path
    // as a project and scanning the one-element list makes every downstream step
    // (markers, commits, benchmark) work unchanged. The original error is
    // preserved if the path is neither a group nor a project.
    let group_listing = client
        .get_all_pages(
            &format!("/groups/{encoded}/projects"),
            &[
                ("include_subgroups", "true"),
                ("archived", "false"),
                ("order_by", "last_activity_at"),
                ("sort", "desc"),
            ],
            3,
        )
        .await;

    let projects: Vec<Value> = match group_listing {
        Ok(p) if !p.is_empty() => p,
        other => match client
            .get::<Value>(&format!("/projects/{encoded}"), &[])
            .await
        {
            Ok(p) if p["id"].as_u64().is_some() => vec![p],
            _ => other?,
        },
    };

    if projects.is_empty() {
        return Ok(AdoptionScan {
            group: group_path.to_string(),
            days,
            dormant_days,
            active: Vec::new(),
            dormant: Vec::new(),
        });
    }

    let dormant_cutoff = chrono::Utc::now() - chrono::Duration::days(dormant_days as i64);
    let since = (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();

    // Extract metadata, skip dormant repos (saves ~5 API calls per repo)
    struct ProjectMeta {
        id: u64,
        path: String,
        default_branch: String,
        last_activity: String,
        web_url: String,
    }

    let mut active: Vec<ProjectMeta> = Vec::new();
    let mut dormant: Vec<DormantRepo> = Vec::new();

    for p in &projects {
        let id = match p["id"].as_u64() {
            Some(id) => id,
            None => continue,
        };
        let path = p["path_with_namespace"].as_str().unwrap_or("?").to_string();
        let last_activity = p["last_activity_at"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
        let is_dormant = last_activity.map(|dt| dt < dormant_cutoff).unwrap_or(false);
        let last_activity_date: String = p["last_activity_at"]
            .as_str()
            .map(|s| s.chars().take(10).collect())
            .unwrap_or_default();
        let web_url = p["web_url"].as_str().unwrap_or("").to_string();
        if is_dormant {
            dormant.push(DormantRepo {
                team: team_of(&path),
                path,
                last_activity: last_activity_date,
                web_url,
            });
            continue;
        }
        active.push(ProjectMeta {
            id,
            path,
            default_branch: p["default_branch"].as_str().unwrap_or("main").to_string(),
            last_activity: last_activity_date,
            web_url,
        });
    }

    // Step 2: per-repo marker detection, batched 10× concurrent
    let mut results: Vec<RepoResult> = Vec::new();
    for chunk in active.chunks(10) {
        let futs: Vec<_> = chunk
            .iter()
            .map(|meta| {
                let client = client.clone();
                let id = meta.id;
                let path = meta.path.clone();
                let default_branch = meta.default_branch.clone();
                let last_activity = meta.last_activity.clone();
                let web_url = meta.web_url.clone();
                let since = since.clone();
                async move {
                    let markers = scan_repo(&client, id, &default_branch, &since).await;
                    RepoResult {
                        team: team_of(&path),
                        path,
                        last_activity,
                        web_url,
                        default_branch,
                        markers,
                    }
                }
            })
            .collect();
        results.extend(join_all(futs).await);
    }

    Ok(AdoptionScan {
        group: group_path.to_string(),
        days,
        dormant_days,
        active: results,
        dormant,
    })
}

/// Scan a GitLab group for AI-assisted development adoption markers and
/// return a per-team scorecard.
pub async fn get_ai_adoption(
    client: &GitLabClient,
    group_path: &str,
    days: u32,
    dormant_days: u32,
    summary_only: bool,
) -> Result<String> {
    let scan = scan_group(client, group_path, days, dormant_days).await?;
    Ok(render_ai_adoption(summary_only, scan))
}

/// Generate a townhall-ready HTML AI adoption report for a GitLab group:
/// level funnel, per-team scorecard, trajectories, in-flight pipeline,
/// quality flags, and recommendations. Dark theme, print/PDF-friendly.
pub async fn generate_ai_adoption_report(
    client: &GitLabClient,
    group_path: &str,
    days: u32,
    dormant_days: u32,
) -> Result<String> {
    let scan = scan_group(client, group_path, days, dormant_days).await?;
    Ok(render_ai_adoption_html(scan))
}
