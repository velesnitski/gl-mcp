//! reports: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

pub async fn generate_project_report(
    client: &GitLabClient,
    project_id: &str,
    ref_name: &str,
    max_files: usize,
) -> Result<String> {
    let encoded = urlencoding::encode(project_id);

    // 1. Fetch project info
    let project: Value = client
        .get(&format!("/projects/{encoded}"), &[("statistics", "true")])
        .await?;

    let project_name = project["name"].as_str().unwrap_or(project_id);
    let project_desc = project["description"].as_str().unwrap_or("");
    let default_branch = project["default_branch"].as_str().unwrap_or("main");
    let ref_param = if ref_name.is_empty() {
        default_branch
    } else {
        ref_name
    };
    let repo_size = project["statistics"]["repository_size"]
        .as_u64()
        .unwrap_or(0);

    // 2. Fetch languages
    let langs: Value = client
        .get(&format!("/projects/{encoded}/languages"), &[])
        .await
        .unwrap_or(Value::Object(serde_json::Map::new()));

    // 3. Fetch recursive tree
    let entries: Vec<Value> = client
        .get_all_pages(
            &format!("/projects/{encoded}/repository/tree"),
            &[("recursive", "true"), ("ref", ref_param)],
            10,
        )
        .await?;

    // Categorize files
    let source_extensions: &[&str] = &[
        ".swift", ".kt", ".kts", ".java", ".go", ".rs", ".py", ".rb", ".php", ".ts", ".tsx", ".js",
        ".jsx", ".vue", ".c", ".cpp", ".h", ".m", ".mm", ".cs", ".sql", ".sh", ".bash", ".r",
        ".scala",
    ];
    let config_extensions: &[&str] = &[
        ".json",
        ".yaml",
        ".yml",
        ".toml",
        ".xml",
        ".plist",
        ".properties",
        ".env",
        ".ini",
        ".cfg",
        ".conf",
        ".gradle",
        ".tf",
        ".tfvars",
        ".hcl",
    ];
    let doc_extensions: &[&str] = &[
        ".md", ".txt", ".rst", ".adoc", ".html", ".css", ".scss", ".less",
    ];
    let binary_extensions: &[&str] = &[
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".ico",
        ".svg",
        ".bmp",
        ".tiff",
        ".woff",
        ".woff2",
        ".ttf",
        ".eot",
        ".otf",
        ".zip",
        ".tar",
        ".gz",
        ".rar",
        ".7z",
        ".pdf",
        ".doc",
        ".docx",
        ".xls",
        ".xlsx",
        ".mp3",
        ".mp4",
        ".wav",
        ".avi",
        ".mov",
        ".o",
        ".obj",
        ".exe",
        ".dll",
        ".class",
        ".jar",
        ".a",
        ".dylib",
        ".so",
        ".framework",
        ".dat",
        ".bin",
        ".db",
        ".sqlite",
    ];
    let binary_dirs: &[&str] = &[".xcframework/", ".framework/"];

    let mut source_files: Vec<String> = Vec::new();
    let mut _config_count = 0usize;
    let mut _doc_count = 0usize;
    let mut binary_files: Vec<String> = Vec::new();
    let mut _other_count = 0usize;

    for entry in &entries {
        if entry["type"].as_str() != Some("blob") {
            continue;
        }
        let path = entry["path"].as_str().unwrap_or("?");
        let is_binary_dir = binary_dirs.iter().any(|d| path.contains(d));
        let is_binary_ext = binary_extensions.iter().any(|ext| path.ends_with(ext));

        if is_binary_dir || is_binary_ext {
            binary_files.push(path.to_string());
        } else if source_extensions.iter().any(|ext| path.ends_with(ext)) {
            source_files.push(path.to_string());
        } else if config_extensions.iter().any(|ext| path.ends_with(ext)) {
            _config_count += 1;
        } else if doc_extensions.iter().any(|ext| path.ends_with(ext)) {
            _doc_count += 1;
        } else {
            _other_count += 1;
        }
    }

    let total_files = entries
        .iter()
        .filter(|e| e["type"].as_str() == Some("blob"))
        .count();

    // 4. Fetch contributors
    let contributors: Vec<Value> = client
        .get(
            &format!("/projects/{encoded}/repository/contributors"),
            &[("order_by", "commits"), ("sort", "desc")],
        )
        .await
        .or_default_logged();

    // 5. Fetch recent commits (last 14 days)
    let since_14d = (chrono::Utc::now() - chrono::Duration::days(14))
        .format("%Y-%m-%dT00:00:00Z")
        .to_string();
    let recent_commits: Vec<Value> = client
        .get_all_pages(
            &format!("/projects/{encoded}/repository/commits"),
            &[("since", since_14d.as_str()), ("ref_name", ref_param)],
            3,
        )
        .await
        .or_default_logged();

    // 5b. Validate commit messages (inline logic from validate_project_commits)
    let non_merge: Vec<&Value> = recent_commits
        .iter()
        .filter(|c| {
            let msg = c["message"].as_str().unwrap_or("");
            !msg.starts_with("Merge branch")
                && !msg.starts_with("Merge remote")
                && !msg.starts_with("Merge ")
        })
        .collect();

    let mut conventional_pass = 0u32;
    let mut ticket_pass = 0u32;
    let mut length_pass = 0u32;
    let mut failing_messages: Vec<(String, String, Vec<String>)> = Vec::new();

    for commit in &non_merge {
        let msg = commit["message"].as_str().unwrap_or("");
        let subject = msg.lines().next().unwrap_or("").trim();
        let short_sha = commit["short_id"].as_str().unwrap_or("???????");

        let report = validate_commit_message(msg);

        if report.has_conventional_prefix {
            conventional_pass += 1;
        }
        if report.has_ticket_ref {
            ticket_pass += 1;
        }
        if !report.is_too_long {
            length_pass += 1;
        }

        if !report.failures.is_empty() {
            failing_messages.push((short_sha.to_string(), subject.to_string(), report.failures));
        }
    }

    let commit_total = non_merge.len() as u32;

    // 6. Analyze source files (up to max_files)
    let skip_extensions: &[&str] = &[".lock", ".sum", ".map", ".min.js", ".min.css", ".pb.go"];
    let skip_dirs: &[&str] = &[
        "vendor/",
        "node_modules/",
        "dist/",
        "build/",
        ".xcframework/",
        ".framework/",
        "__generated__",
        "Pods/",
    ];

    let analyzable: Vec<&str> = source_files
        .iter()
        .filter(|p| {
            !skip_extensions.iter().any(|ext| p.ends_with(ext))
                && !skip_dirs.iter().any(|dir| p.contains(dir))
        })
        .map(|s| s.as_str())
        .take(max_files)
        .collect();

    let total_source = source_files.len();
    let mut all_metrics: Vec<FileMetricsPub> = Vec::new();

    for chunk in analyzable.chunks(10) {
        let futs: Vec<_> = chunk
            .iter()
            .map(|&path| {
                let client = client.clone();
                let encoded = urlencoding::encode(project_id).to_string();
                let encoded_path = urlencoding::encode(path).to_string();
                let ref_p = ref_param.to_string();
                let file_path = path.to_string();
                async move {
                    let result: std::result::Result<Value, _> = client
                        .get(
                            &format!("/projects/{encoded}/repository/files/{encoded_path}"),
                            &[("ref", ref_p.as_str())],
                        )
                        .await;
                    (file_path, result)
                }
            })
            .collect();

        let results = futures::future::join_all(futs).await;

        for (file_path, result) in results {
            let file_info = match result {
                Ok(v) => v,
                Err(_) => continue,
            };
            let Ok(content) = crate::tools::encoding::file_text(&file_info) else {
                continue;
            };
            let lang = detect_language(&file_path);
            let metrics = compute_file_metrics(&file_path, &content, lang);
            all_metrics.push(metrics);
        }
    }

    Ok(render_project_report(ProjectReportData {
        project_name,
        project_desc,
        ref_param,
        repo_size,
        langs,
        binary_files,
        total_files,
        contributors,
        recent_commits,
        conventional_pass,
        ticket_pass,
        length_pass,
        failing_messages,
        commit_total,
        total_source,
        all_metrics,
    }))
}
