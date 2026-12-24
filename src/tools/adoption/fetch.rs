//! adoption: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// The repository being scanned, on GitLab or GitHub: the client hides which
/// (ADR 096).
pub(super) struct Source<'a> {
    client: &'a GitLabClient,
    id: String,
}

impl Source<'_> {
    async fn list(&self, what: &str, params: &[(&str, &str)]) -> Vec<Value> {
        self.client
            .get(
                &format!("/projects/{}/{what}", urlencoding::encode(&self.id)),
                params,
            )
            .await
            .or_default_logged()
    }

    /// Directory entries (`name`, `type` tree/blob), at most `limit`. Empty on any
    /// error: a missing directory is normal.
    async fn tree(&self, path: &str, limit: usize) -> Vec<Value> {
        let per_page = limit.to_string();
        let mut q = vec![("per_page", per_page.as_str())];
        if !path.is_empty() {
            q.push(("path", path));
        }
        self.list("repository/tree", &q).await
    }

    /// File object with `size`, `content` and `encoding` on the default branch.
    async fn file(&self, path: &str, default_branch: &str) -> Option<Value> {
        let ref_name = if default_branch.is_empty() {
            "HEAD"
        } else {
            default_branch
        };
        self.client
            .get(
                &format!(
                    "/projects/{}/repository/files/{}",
                    urlencoding::encode(&self.id),
                    urlencoding::encode(path)
                ),
                &[("ref", ref_name)],
            )
            .await
            .ok()
    }

    /// Commits for GitLab-style query keys (`since`, `path`, `per_page`, `all`).
    async fn commits(&self, params: &[(&str, &str)]) -> Vec<Value> {
        self.list("repository/commits", params).await
    }

    /// Branches, most recently updated first where the host can sort.
    async fn branches(&self) -> Vec<Value> {
        self.list(
            "repository/branches",
            &[("per_page", "100"), ("sort", "updated_desc")],
        )
        .await
    }

    /// Merge/pull requests updated in the window.
    async fn mrs(&self, since: &str) -> Vec<Value> {
        let mut mrs = self
            .list(
                "merge_requests",
                &[
                    ("updated_after", since),
                    ("state", "all"),
                    ("per_page", "50"),
                ],
            )
            .await;
        if self.client.is_github() {
            // Only these are judged on review, and each costs a call.
            let judged = |m: &Value| {
                m["state"] == "merged"
                    && is_ai_mr_description(m["description"].as_str().unwrap_or(""))
            };
            crate::github::add_reviewers(self.client, &self.id, &mut mrs, judged)
                .await
                .or_default_logged();
        }
        mrs
    }
}

/// Count `.md` blobs in a directory. Returns 0 on any error (404 is normal).
pub(super) async fn count_md_files(src: &Source<'_>, path: &str, limit: usize) -> usize {
    src.tree(path, limit)
        .await
        .iter()
        .filter(|e| {
            e["type"].as_str() == Some("blob")
                && e["name"].as_str().is_some_and(|n| n.ends_with(".md"))
        })
        .count()
}

/// Count skills under `.claude/skills`. Supports both layouts: flat `<name>.md`
/// files and the directory format `<name>/SKILL.md` (each subdirectory = one skill).
pub(super) async fn count_skills(src: &Source<'_>) -> usize {
    src.tree(".claude/skills", 100)
        .await
        .iter()
        .filter(|e| match e["type"].as_str() {
            Some("blob") => e["name"].as_str().is_some_and(|n| n.ends_with(".md")),
            Some("tree") => true, // directory-format skill
            _ => false,
        })
        .count()
}

pub(super) async fn scan_repo(
    src: &Source<'_>,
    default_branch: &str,
    since: &str,
    author: Option<&str>,
) -> RepoMarkers {
    let mut m = RepoMarkers::default();

    // 1. Root tree
    let root = src.tree("", 100).await;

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
        let gh_tree = src.tree(".github", 100).await;
        if gh_tree
            .iter()
            .any(|e| e["name"].as_str() == Some("copilot-instructions.md"))
        {
            push_other(&mut m, "copilot");
        }
    }

    // 2. .claude directory contents
    if has_claude_dir {
        let claude_tree = src.tree(".claude", 100).await;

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
            m.agents_count = count_md_files(src, ".claude/agents", 100).await;
        }
        if has_skills {
            m.skills_count = count_skills(src).await;
        }
    }

    // 3. ADR practice — 404 is normal (no docs/adr dir), treated as 0
    if need_docs_check {
        m.adr_count = count_md_files(src, "docs/adr", 20).await;
    }

    // 4. CLAUDE.md size (quality check)
    if m.claude_md {
        let file = src.file("CLAUDE.md", default_branch).await;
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
        m.mcp_json_inline_secret = src
            .file(".mcp.json", default_branch)
            .await
            .and_then(|f| crate::tools::encoding::file_text(&f).ok())
            .is_some_and(|text| mcp_json_inline_secret(&text));
    }

    // 5. AI commit usage across ALL branches (one page is enough). Feature branches
    // carry trailers that squash-merge strips from the default branch.
    let commits = by_author(
        src.commits(&[("since", since), ("per_page", "100"), ("all", "true")])
            .await,
        author,
    );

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
        let default_commits = by_author(
            src.commits(&[("since", since), ("per_page", "100")]).await,
            author,
        );
        m.ai_commits_default = count_ai_commits(&default_commits);
    }

    // 6. Agent activity without attribution: recent commits touching .tasks / .claude.
    // Only queried for repos that have the marker — no extra calls for unmarked repos.
    if m.tasks_dir {
        m.tasks_recent_commits = count_path_commits(src, ".tasks", since).await;
    }
    if has_claude_dir {
        m.claude_recent_commits = count_path_commits(src, ".claude", since).await;
    }

    // 7. Branch radar: AI-named feature branches = in-flight work, even before any
    // config lands on the default branch. sort=updated_desc so recently active
    // branches land in the first page — alphabetical default buried real hits
    // below the per_page cutoff on branch-heavy repos.
    let branches = src.branches().await;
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
        let mrs = by_author(src.mrs(since).await, author);
        m.total_mr_count = mrs.len();
        m.ai_mr_count = mrs
            .iter()
            .filter(|mr| is_ai_mr_description(mr["description"].as_str().unwrap_or("")))
            .count();
        (m.ai_mr_merged, m.ai_mr_unreviewed) = unreviewed_ai_merges(&mrs);
    }

    // 9. ADR cadence — is the decision log alive or a one-time import?
    if m.adr_count > 0 {
        m.adr_recent_commits = count_path_commits(src, "docs/adr", since).await;
    }

    // 10. Config staleness — last commit ever touching CLAUDE.md (no since filter).
    if m.claude_md {
        let touches = src
            .commits(&[("path", "CLAUDE.md"), ("per_page", "1")])
            .await;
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
pub(super) async fn count_path_commits(src: &Source<'_>, path: &str, since: &str) -> usize {
    src.commits(&[("path", path), ("since", since), ("per_page", "20")])
        .await
        .len()
}

/// Scan a GitLab group: list projects, skip dormant repos, detect AI adoption
/// markers per repo (10× concurrent). Pure data — no formatting.
pub(crate) async fn scan_group(
    client: &GitLabClient,
    group_path: &str,
    days: u32,
    dormant_days: u32,
    author: Option<&str>,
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
            group: scan_label(group_path, author),
            days,
            dormant_days,
            active: Vec::new(),
            dormant: Vec::new(),
        });
    }

    let since = window_start(days);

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
        let is_dormant = is_dormant(p["last_activity_at"].as_str().unwrap_or(""), dormant_days);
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
                    let src = Source {
                        client: &client,
                        id: id.to_string(),
                    };
                    let markers = scan_repo(&src, &default_branch, &since, author).await;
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
        group: scan_label(group_path, author),
        days,
        dormant_days,
        active: results,
        dormant,
    })
}

/// Start of the scan window, `days` back, at midnight UTC.
pub(super) fn window_start(days: u32) -> String {
    (chrono::Utc::now() - chrono::Duration::days(days as i64))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string()
}

/// True when the last activity (RFC 3339) is older than `dormant_days`; unknown is active.
pub(super) fn is_dormant(last_activity: &str, dormant_days: u32) -> bool {
    let cutoff = chrono::Utc::now() - chrono::Duration::days(dormant_days as i64);
    chrono::DateTime::parse_from_rfc3339(last_activity).is_ok_and(|dt| dt < cutoff)
}

/// Report title: the scanned path, plus the author filter when one is set.
pub(super) fn scan_label(target: &str, author: Option<&str>) -> String {
    match author {
        Some(a) => format!("{target} (author: {a})"),
        None => target.to_string(),
    }
}

/// Keep commits or MRs by one person: a case-insensitive match on the author's
/// name, email or username. No filter keeps everything.
pub(crate) fn by_author(items: Vec<Value>, author: Option<&str>) -> Vec<Value> {
    let Some(who) = author.map(str::to_lowercase).filter(|w| !w.is_empty()) else {
        return items;
    };
    items
        .into_iter()
        .filter(|v| {
            [
                &v["author_name"],
                &v["author_email"],
                &v["author_username"],
                &v["author"]["username"],
                &v["author"]["name"],
            ]
            .iter()
            .filter_map(|f| f.as_str())
            .any(|f| f.to_lowercase().contains(&who))
        })
        .collect()
}

/// Scan one GitHub repository into the same `AdoptionScan` a GitLab project gives.
async fn scan_github(
    client: &GitLabClient,
    repo: &str,
    days: u32,
    dormant_days: u32,
    author: Option<&str>,
) -> Result<AdoptionScan> {
    let meta: Value = client
        .get(&format!("/projects/{}", urlencoding::encode(repo)), &[])
        .await?;
    let text = |key: &str| meta[key].as_str().unwrap_or("").to_string();
    let path = text("path_with_namespace");
    let web_url = text("web_url");
    let default_branch = text("default_branch");
    let pushed = text("last_activity_at");
    let last_activity: String = pushed.chars().take(10).collect();
    let mut scan = AdoptionScan {
        group: scan_label(&path, author),
        days,
        dormant_days,
        active: Vec::new(),
        dormant: Vec::new(),
    };
    if is_dormant(&pushed, dormant_days) {
        scan.dormant.push(DormantRepo {
            team: team_of(&path),
            path,
            last_activity,
            web_url,
        });
        return Ok(scan);
    }
    let src = Source {
        client,
        id: path.clone(),
    };
    let markers = scan_repo(&src, &default_branch, &window_start(days), author).await;
    scan.active.push(RepoResult {
        team: team_of(&path),
        path,
        last_activity,
        web_url,
        default_branch,
        markers,
    });
    Ok(scan)
}

/// One GitHub repository, or a GitLab group/project path.
async fn scan_target(
    client: &GitLabClient,
    target: &str,
    days: u32,
    dormant_days: u32,
    author: Option<&str>,
) -> Result<AdoptionScan> {
    if client.is_github() {
        scan_github(client, target, days, dormant_days, author).await
    } else {
        scan_group(client, target, days, dormant_days, author).await
    }
}

/// Scan a GitLab group or project, or a GitHub repository link, for AI-assisted
/// development adoption markers and return a per-team scorecard.
pub async fn get_ai_adoption(
    client: &GitLabClient,
    target: &str,
    days: u32,
    dormant_days: u32,
    summary_only: bool,
    author: Option<&str>,
) -> Result<String> {
    let scan = scan_target(client, target, days, dormant_days, author).await?;
    Ok(render_ai_adoption(summary_only, scan))
}

/// Generate a townhall-ready HTML AI adoption report for a GitLab group or
/// project, or a GitHub repository link: level funnel, per-team scorecard,
/// trajectories, in-flight pipeline, quality flags, and recommendations.
pub async fn generate_ai_adoption_report(
    client: &GitLabClient,
    target: &str,
    days: u32,
    dormant_days: u32,
    author: Option<&str>,
) -> Result<String> {
    let scan = scan_target(client, target, days, dormant_days, author).await?;
    Ok(render_ai_adoption_html(scan))
}
