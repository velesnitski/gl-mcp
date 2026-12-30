//! dependencies: API calls (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

/// Raw contents of `files` at HEAD, fetched `FILE_CONCURRENCY` at a time, in order.
async fn fetch_raw(client: &GitLabClient, enc: &str, files: &[String]) -> Vec<Result<String>> {
    stream::iter(files.iter().cloned())
        .map(|f| async move {
            let path = format!(
                "/projects/{enc}/repository/files/{}/raw",
                urlencoding::encode(&f)
            );
            client.get_text(&path, &[("ref", "HEAD")]).await
        })
        .buffered(FILE_CONCURRENCY)
        .collect()
        .await
}

/// The repository tree. One recursive walk when it fits [`TREE_PAGES`]; past that
/// (a vendored install can be tens of thousands of files) the root, plus each
/// top-level folder walked on its own budget, skipping dependency and media folders,
/// so a large tree never hides a root lockfile (ADR 092). The flag is true when a
/// folder walk still hit its budget, or folders were left out.
async fn walk_tree(client: &GitLabClient, enc: &str) -> Result<(Vec<Value>, bool)> {
    let path = format!("/projects/{enc}/repository/tree");
    let first: Vec<Value> = match client
        .get_all_pages(
            &path,
            &[("recursive", "true"), ("per_page", "100")],
            TREE_PAGES,
        )
        .await
    {
        Ok(t) => t,
        // An empty project has no tree: nothing to audit, not a failed scan.
        Err(Error::GitLab { status, .. }) if status == reqwest::StatusCode::NOT_FOUND => {
            return Ok((Vec::new(), false));
        }
        Err(e) => return Err(e),
    };
    if first.len() < TREE_PAGES * 100 {
        return Ok((first, false));
    }
    let root: Vec<Value> = client
        .get_all_pages(&path, &[("per_page", "100")], 5)
        .await?;
    let dirs: Vec<String> = root
        .iter()
        .filter(|e| e["type"].as_str() == Some("tree"))
        .filter_map(|e| e["path"].as_str())
        .filter(|d| !SKIP_TOP_DIRS.contains(d))
        .map(str::to_string)
        .collect();
    let mut partial = dirs.len() > MAX_TOP_DIRS;
    let path_ref = &path;
    let subtrees: Vec<Result<Vec<Value>>> = stream::iter(dirs.into_iter().take(MAX_TOP_DIRS))
        .map(|d| async move {
            client
                .get_all_pages(
                    path_ref,
                    &[
                        ("recursive", "true"),
                        ("path", d.as_str()),
                        ("per_page", "100"),
                    ],
                    SUBTREE_PAGES,
                )
                .await
        })
        .buffered(FILE_CONCURRENCY)
        .collect()
        .await;
    let mut seen: BTreeSet<String> = first
        .iter()
        .filter_map(|e| e["path"].as_str().map(str::to_string))
        .collect();
    let mut out = first;
    for sub in subtrees {
        let sub = sub?;
        partial |= sub.len() >= SUBTREE_PAGES * 100;
        out.extend(sub.into_iter().filter(|e| {
            e["path"]
                .as_str()
                .is_some_and(|p| seen.insert(p.to_string()))
        }));
    }
    out.extend(root.into_iter().filter(|e| {
        e["path"]
            .as_str()
            .is_some_and(|p| seen.insert(p.to_string()))
    }));
    Ok((out, partial))
}

fn unmasked(vars: &[Value]) -> Vec<super::super::security::VarHit> {
    vars.iter()
        .filter_map(super::super::security::unmasked_secret)
        .collect()
}

pub(super) async fn scan_repo(
    client: &GitLabClient,
    path: &str,
    internal_host: &str,
) -> Result<RepoScan> {
    let enc = urlencoding::encode(path);
    let (tree, tree_partial) = walk_tree(client, &enc).await?;
    let blobs: Vec<String> = tree
        .iter()
        .filter(|e| e["type"].as_str() == Some("blob"))
        .filter_map(|e| e["path"].as_str().map(str::to_string))
        .collect();
    let mut scan = RepoScan {
        path: path.to_string(),
        tree_partial,
        ..Default::default()
    };
    if !client.is_github() {
        scan.variables = super::super::security::ci_variables(client, "projects", path)
            .await
            .ok()
            .map(|vars| unmasked(&vars));
    }
    let mut infra_files: Vec<(String, infra::InfraKind)> = blobs
        .iter()
        .filter_map(|b| infra::infra_kind(b).map(|k| (b.clone(), k)))
        .collect();
    infra_files.sort_by_key(|(p, _)| (p.matches('/').count(), p.clone()));
    if infra_files.len() > MAX_INFRA_FILES_PER_REPO {
        scan.infra_capped = true;
        infra_files.truncate(MAX_INFRA_FILES_PER_REPO);
    }
    let infra_paths: Vec<String> = infra_files.iter().map(|(p, _)| p.clone()).collect();
    let infra_texts = fetch_raw(client, &enc, &infra_paths).await;
    for ((file, kind), text) in infra_files.iter().zip(infra_texts) {
        let Ok(text) = text else { continue };
        scan.infra_files += 1;
        if super::super::ci_exposure::is_ci_file(file) {
            scan.ci_files += 1;
            scan.ci_exposure.extend(
                super::super::ci_exposure::find_secrets(file, &text)
                    .into_iter()
                    .filter(|h| h.not_reported().is_none()),
            );
        }
        let images = match kind {
            infra::InfraKind::Dockerfile => infra::dockerfile_images(&text),
            infra::InfraKind::Yaml => infra::yaml_images(&text),
            infra::InfraKind::Terraform => {
                scan.infra_refs.extend(
                    infra::terraform_versions(&text)
                        .into_iter()
                        .map(|r| (file.clone(), r)),
                );
                Vec::new()
            }
        };
        for image in images {
            match infra::parse_image(&image, internal_host) {
                infra::ImageRef::Versioned(refs) => scan
                    .infra_refs
                    .extend(refs.into_iter().map(|r| (file.clone(), r))),
                infra::ImageRef::Unpinned(i) => scan.unpinned_images.push((file.clone(), i)),
                infra::ImageRef::Internal => scan.internal_images += 1,
                infra::ImageRef::Unknown => {}
            }
        }
    }
    // CI files the infrastructure pass did not read (included files under ci/ or
    // .gitlab/, or a root file beyond its cap): read for secrets only.
    let read: BTreeSet<&str> = infra_files.iter().map(|(p, _)| p.as_str()).collect();
    let ci_only: Vec<String> = blobs
        .iter()
        .filter(|b| super::super::ci_exposure::is_ci_file(b) && !read.contains(b.as_str()))
        .take(MAX_CI_FILES_PER_REPO.saturating_sub(scan.ci_files))
        .cloned()
        .collect();
    let ci_texts = fetch_raw(client, &enc, &ci_only).await;
    for (file, text) in ci_only.iter().zip(ci_texts) {
        if let Ok(text) = text {
            scan.ci_files += 1;
            scan.ci_exposure.extend(
                super::super::ci_exposure::find_secrets(file, &text)
                    .into_iter()
                    .filter(|h| h.not_reported().is_none()),
            );
        }
    }
    let mut found = select_lockfiles(&blobs);
    if found.len() > MAX_LOCKFILES_PER_REPO {
        scan.capped = true;
        found.truncate(MAX_LOCKFILES_PER_REPO);
    }
    let lock_paths: Vec<String> = found
        .iter()
        .filter(|(_, k)| !matches!(k, LockKind::PodfileLock | LockKind::BunLockb))
        .map(|(f, _)| f.clone())
        .collect();
    let mut lock_texts = fetch_raw(client, &enc, &lock_paths).await.into_iter();
    for (file, kind) in found {
        if matches!(kind, LockKind::PodfileLock | LockKind::BunLockb) {
            scan.unsupported.push(file);
            continue;
        }
        // Same order as `lock_paths`; a failed download fails the scan, as before.
        let text = lock_texts
            .next()
            .unwrap_or_else(|| Err(Error::other("lockfile download missing")))?;
        let parsed = parse_lockfile(kind, &text, internal_host);
        // A build script that only references a catalog declares nothing itself.
        if kind == LockKind::GradleBuild && parsed.deps.is_empty() && parsed.unversioned == 0 {
            continue;
        }
        // npm roles by reachability; yarn and package-lock v1 keep their roots in the
        // package.json beside them.
        let roles = if matches!(
            kind,
            LockKind::PackageLock | LockKind::YarnLock | LockKind::PnpmLock | LockKind::BunLock
        ) {
            let needs_manifest = kind == LockKind::YarnLock
                || (kind == LockKind::PackageLock && !text.contains("\"packages\""));
            let manifest = if needs_manifest {
                let dir = file
                    .rsplit_once('/')
                    .map_or(String::new(), |(d, _)| format!("{d}/"));
                client
                    .get_text(
                        &format!(
                            "/projects/{enc}/repository/files/{}/raw",
                            urlencoding::encode(&format!("{dir}package.json"))
                        ),
                        &[("ref", "HEAD")],
                    )
                    .await
                    .ok()
            } else {
                None
            };
            npm_roles(kind, &text, manifest.as_deref())
        } else {
            None
        };
        if matches!(kind, LockKind::GradleCatalog | LockKind::GradleBuild) {
            scan.declared_only.push(file.clone());
        }
        scan.internal_skipped += parsed.internal_skipped;
        scan.unversioned += parsed.unversioned;
        scan.lockfiles.push((file.clone(), parsed.deps.len()));
        for (d, dev) in parsed.deps.into_iter().zip(parsed.dev) {
            let role = roles.as_ref().and_then(|r| r.get(&d.name).copied());
            scan.dep_lockfile.push(file.clone());
            scan.dep_dev.push(role.map_or(dev, |r| r == Role::Dev));
            scan.dep_build.push(role == Some(Role::Build));
            scan.deps.push(d);
        }
    }
    // Vendored WordPress components (ADR 091): versioned from their own headers.
    let mut candidates: BTreeSet<String> = blobs.iter().cloned().collect();
    let roots = wp_roots(tree.iter().filter_map(|e| e["path"].as_str()));
    for root in roots.iter().take(3) {
        candidates.insert(format!("{root}wp-includes/version.php"));
        for (dir, file) in [("plugins", None), ("themes", Some("style.css"))] {
            let dir = format!("{root}wp-content/{dir}");
            let Ok(entries) = client
                .get_all_pages::<Value>(
                    &format!("/projects/{enc}/repository/tree"),
                    &[("path", dir.as_str()), ("per_page", "100")],
                    3,
                )
                .await
            else {
                continue;
            };
            for e in entries
                .iter()
                .filter(|e| e["type"].as_str() == Some("tree"))
            {
                let Some(slug) = e["name"].as_str() else {
                    continue;
                };
                let file = file.map_or(format!("{slug}.php"), str::to_string);
                candidates.insert(format!("{dir}/{slug}/{file}"));
            }
        }
    }
    let mut wp: Vec<(String, Ecosystem)> = candidates
        .into_iter()
        .filter_map(|b| wp_component(&b).map(|e| (b, e)))
        .collect();
    if wp.len() > MAX_WP_FILES_PER_REPO {
        scan.capped = true;
        wp.truncate(MAX_WP_FILES_PER_REPO);
    }
    let wp_paths: Vec<String> = wp.iter().map(|(p, _)| p.clone()).collect();
    let wp_texts = fetch_raw(client, &enc, &wp_paths).await;
    let before = scan.deps.len();
    for ((file, eco), text) in wp.into_iter().zip(wp_texts) {
        if let Some(d) = text.ok().and_then(|t| wp_dep(&file, eco, &t)) {
            scan.dep_lockfile.push(file);
            scan.dep_dev.push(false);
            scan.dep_build.push(false);
            scan.deps.push(d);
        }
    }
    if scan.deps.len() > before {
        scan.lockfiles
            .push(("WordPress components".into(), scan.deps.len() - before));
    }
    Ok(scan)
}

/// The projects to audit. Shared by the dependency and CI security audits so both
/// accept the same group syntax.
pub(crate) struct Targets {
    pub paths: Vec<String>,
    /// Projects in scope before `max_projects`.
    pub total: usize,
    pub label: String,
    pub name: String,
    /// Path → date of the project's last activity (YYYY-MM-DD), where GitLab gave one.
    pub last_activity: BTreeMap<String, String>,
}

pub(crate) async fn resolve_targets(
    client: &GitLabClient,
    project_id: &str,
    group_path: &str,
    max_projects: usize,
) -> Result<Targets> {
    Ok(if !group_path.is_empty() {
        // Several groups may be given, comma-separated: one instance, one report.
        // `*` is every top-level group the token can see; `-name` excludes one.
        let spec = GroupSpec::parse(group_path);
        let groups: Vec<String> = if spec.all {
            let top: Vec<Value> = client
                .get_all_pages(
                    "/groups",
                    &[
                        ("top_level_only", "true"),
                        ("all_available", "true"),
                        ("order_by", "path"),
                    ],
                    10,
                )
                .await?;
            spec.select(
                top.iter()
                    .filter_map(|g| g["full_path"].as_str().map(str::to_string)),
            )
        } else {
            spec.select(std::iter::empty())
        };
        if groups.is_empty() {
            return Err(Error::user_input(format!(
                "no group to audit in `{group_path}`."
            )));
        }
        let mut projects: Vec<Value> = Vec::new();
        for g in &groups {
            let mut page: Vec<Value> = client
                .get_all_pages(
                    &format!("/groups/{}/projects", urlencoding::encode(g.as_str())),
                    &[
                        ("include_subgroups", "true"),
                        ("archived", "false"),
                        ("order_by", "last_activity_at"),
                        ("sort", "desc"),
                    ],
                    10,
                )
                .await?;
            projects.append(&mut page);
        }
        projects.sort_by(|a, b| {
            b["last_activity_at"]
                .as_str()
                .cmp(&a["last_activity_at"].as_str())
        });
        // `*` is everything: projects in personal namespaces belong to no group,
        // so they are added from the project list (ADR 092).
        if spec.all {
            let mut personal: Vec<Value> = client
                .get_all_pages(
                    "/projects",
                    &[("archived", "false"), ("order_by", "last_activity_at")],
                    20,
                )
                .await?;
            personal.retain(|p| {
                p["namespace"]["kind"].as_str() == Some("user")
                    && !spec.exclude.iter().any(|x| {
                        p["namespace"]["full_path"]
                            .as_str()
                            .is_some_and(|n| n.eq_ignore_ascii_case(x))
                    })
            });
            projects.append(&mut personal);
        }
        let mut seen = BTreeSet::new();
        projects.retain(|p| seen.insert(p["id"].as_u64()));
        let total = projects.len();
        let mut paths = Vec::new();
        let mut last_activity = BTreeMap::new();
        for p in projects.iter().take(max_projects) {
            let Some(path) = p["path_with_namespace"].as_str() else {
                continue;
            };
            if let Some(at) = p["last_activity_at"].as_str().and_then(|a| a.get(..10)) {
                last_activity.insert(path.to_string(), at.to_string());
            }
            paths.push(path.to_string());
        }
        let (label, name) = spec.label(&groups, &client.host());
        Targets {
            paths,
            total,
            label,
            name,
            last_activity,
        }
    } else if !project_id.is_empty() {
        Targets {
            paths: vec![project_id.to_string()],
            total: 1,
            label: format!("project `{project_id}`"),
            name: project_id.to_string(),
            last_activity: BTreeMap::new(),
        }
    } else {
        return Err(Error::user_input(
            "pass project_id (one repo) or group_path (a whole group).",
        ));
    })
}

pub(crate) async fn collect_audit(
    client: &GitLabClient,
    project_id: &str,
    group_path: &str,
    max_projects: usize,
) -> Result<Audit> {
    let Targets {
        paths: targets,
        total: total_repos,
        label: scope,
        name,
        last_activity,
    } = resolve_targets(client, project_id, group_path, max_projects).await?;

    let internal_host = client.host();
    let started = std::time::Instant::now();
    let mut fan = FanOut::default();
    let mut scans: Vec<RepoScan> = Vec::new();
    let internal_host = internal_host.as_str();
    // Unordered so one slow repository never holds back the rest (with ordered
    // `buffered`, finished scans keep their slots behind it); the index restores
    // target order, so the report is identical to a one-at-a-time scan.
    let mut results: Vec<(usize, Result<RepoScan>)> =
        stream::iter(targets.iter().cloned().enumerate())
            .map(|(i, p)| async move {
                let t = std::time::Instant::now();
                let r = scan_repo(client, &p, internal_host).await;
                tracing::debug!("repo {p} scanned in {:.1?}", t.elapsed());
                (i, r)
            })
            .buffer_unordered(REPO_CONCURRENCY)
            .collect()
            .await;
    results.sort_by_key(|(i, _)| *i);
    let results = results.into_iter().map(|(_, r)| r);
    scans.extend(results.into_iter().filter_map(|r| fan.take(r)));
    let warning = fan.finish("repository scans")?.unwrap_or_default();
    tracing::info!(
        "phase: {} repos scanned in {:.1?}",
        scans.len(),
        started.elapsed()
    );
    let started = std::time::Instant::now();

    // Each distinct dependency is queried once, however many repos pin it.
    let unique: Vec<Dep> = scans
        .iter()
        .flat_map(|s| s.deps.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    // WordPress components are not in OSV: they get no ids here and their own
    // advisories below (ADR 091).
    let osv_deps: Vec<Dep> = unique
        .iter()
        .filter(|d| d.ecosystem.in_osv())
        .cloned()
        .collect();
    let osv = Osv::from_env()?;
    let mut osv_ids = if osv_deps.is_empty() {
        Vec::new()
    } else {
        osv.query_batch(&osv_deps).await?
    }
    .into_iter();
    let ids_per_dep: Vec<Vec<String>> = unique
        .iter()
        .map(|d| {
            if d.ecosystem.in_osv() {
                osv_ids.next().unwrap_or_default()
            } else {
                Vec::new()
            }
        })
        .collect();
    let wp_deps: Vec<Dep> = unique
        .iter()
        .filter(|d| !d.ecosystem.in_osv())
        .cloned()
        .collect();
    let mut wp_found: BTreeMap<Dep, Vec<Advisory>> = BTreeMap::new();
    let mut wp_fan = FanOut::default();
    if !wp_deps.is_empty() {
        let wpv = WpVuln::from_env()?;
        let wpv = &wpv;
        let got: Vec<(Dep, Result<Vec<Advisory>>)> = stream::iter(wp_deps)
            .map(|d| async move {
                let r = wpv.advisories(&d).await;
                (d, r)
            })
            .buffer_unordered(ADVISORY_CONCURRENCY)
            .collect()
            .await;
        for (d, r) in got {
            if let Some(a) = wp_fan.take(r) {
                wp_found.insert(d, a);
            }
        }
    }
    let wp_warning = wp_fan
        .finish("WordPress advisory lookups")?
        .unwrap_or_default();
    tracing::info!(
        "phase: {} packages matched against OSV in {:.1?}",
        unique.len(),
        started.elapsed()
    );
    let started = std::time::Instant::now();

    let ids: Vec<&String> = ids_per_dep
        .iter()
        .flatten()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut records: BTreeMap<String, Value> = BTreeMap::new();
    let mut lookup = FanOut::default();
    let osv_ref = &osv;
    let owned_ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    let mut fetched: Vec<(usize, Result<Value>)> = stream::iter(owned_ids.into_iter().enumerate())
        .map(|(i, id)| async move { (i, osv_ref.vuln(&id).await) })
        .buffer_unordered(ADVISORY_CONCURRENCY)
        .collect()
        .await;
    fetched.sort_by_key(|(i, _)| *i);
    let fetched = fetched.into_iter().map(|(_, r)| r);
    for (id, r) in ids.iter().zip(fetched) {
        if let Some(v) = lookup.take(r) {
            records.insert((*id).clone(), v);
        }
    }
    let lookup_warning = lookup.finish("advisory lookups")?.unwrap_or_default();
    tracing::info!(
        "phase: {} advisories fetched in {:.1?}",
        records.len(),
        started.elapsed()
    );

    let mut findings: Vec<PackageFinding> = Vec::new();
    for (dep, ids) in unique.iter().zip(&ids_per_dep) {
        let mut advisories: Vec<Advisory> = ids
            .iter()
            .filter_map(|id| records.get(id))
            .map(|v| advisory_for(v, dep))
            .collect();
        advisories.extend(wp_found.remove(dep).unwrap_or_default());
        if advisories.is_empty() {
            continue;
        }
        let mut locations = BTreeSet::new();
        let mut runtime_repos = BTreeSet::new();
        let mut build_repos = BTreeSet::new();
        for s in &scans {
            for (((d, f), dev), build) in s
                .deps
                .iter()
                .zip(&s.dep_lockfile)
                .zip(&s.dep_dev)
                .zip(&s.dep_build)
            {
                if d == dep {
                    locations.insert(format!("{}:{f}", s.path));
                    if *build {
                        build_repos.insert(s.path.clone());
                    } else if !dev {
                        runtime_repos.insert(s.path.clone());
                    }
                }
            }
        }
        findings.push(PackageFinding {
            dep: dep.clone(),
            advisories: merge_advisories(advisories),
            locations: locations.into_iter().collect(),
            runtime: !runtime_repos.is_empty(),
            runtime_repos,
            build_repos,
        });
    }
    let (infra, infra_warning, platform) = collect_infra(client, &scans).await?;
    let group_scans =
        super::super::security::group_variables(client, scans.iter().map(|s| s.path.as_str()))
            .await
            .into_iter()
            .map(|(path, vars)| RepoScan {
                path,
                variables: vars.map(|v| unmasked(&v)),
                ..Default::default()
            })
            .collect();
    Ok(Audit {
        last_activity,
        scope,
        name,
        total_repos,
        unique_deps: unique.len(),
        scans,
        group_scans,
        findings,
        infra,
        platform,
        warnings: format!("{warning}{lookup_warning}{wp_warning}{infra_warning}"),
    })
}

/// End-of-life findings for what the scans declared, plus the platform itself: the
/// GitLab instance's version and, where the token may list them, its runners'.
/// endoflife.date being unreachable is a warning, not a failed audit: the package
/// findings stand on their own.
pub(super) async fn collect_infra(
    client: &GitLabClient,
    scans: &[RepoScan],
) -> Result<(Vec<infra::InfraFinding>, String, PlatformChecked)> {
    let mut platform = PlatformChecked::default();
    let today = chrono::Utc::now().date_naive();
    let eol = infra::EndOfLife::from_env()?;
    let mut products: BTreeSet<String> = scans
        .iter()
        .flat_map(|s| s.infra_refs.iter().map(|(_, r)| r.product.clone()))
        .collect();
    if !client.is_github() {
        products.insert("gitlab".into());
    }
    let products: Vec<String> = products.into_iter().collect();
    let mut cycles: BTreeMap<String, Vec<infra::Cycle>> = BTreeMap::new();
    let mut failed = 0;
    for chunk in products.chunks(8) {
        let got = join_all(chunk.iter().map(|p| eol.cycles(p))).await;
        for (p, r) in chunk.iter().zip(got) {
            match r {
                Ok(c) => {
                    cycles.insert(p.clone(), c);
                }
                Err(_) => failed += 1,
            }
        }
    }
    let mut warning = String::new();
    if failed > 0 {
        warning = format!(
            "*Warning: end-of-life data unavailable for {failed} of {} products (endoflife.date); infrastructure findings are incomplete.*\n\n",
            products.len()
        );
    }
    let mut out: Vec<infra::InfraFinding> = Vec::new();
    for s in scans {
        out.extend(infra::findings_for(
            &s.path,
            &s.infra_refs,
            &s.unpinned_images,
            &cycles,
            today,
        ));
    }

    // The platform: the GitLab instance this audit ran against.
    if client.is_github() {
        return Ok((out, warning, platform));
    }
    let host = client.host();
    if let (Ok(v), Some(gl)) = (
        client.get::<Value>("/version", &[]).await,
        cycles.get("gitlab"),
    ) {
        let version = v["version"]
            .as_str()
            .unwrap_or("")
            .split('-')
            .next()
            .unwrap_or("")
            .to_string();
        platform.instance = !version.is_empty();
        if let Some(verdict) = infra::verdict(gl, &version, today, Some("HIGH")) {
            out.push(infra::InfraFinding {
                repo: platform_repo(PLATFORM_INSTANCE, &host),
                files: Vec::new(),
                product: "gitlab".into(),
                version: version.clone(),
                what: format!("GitLab {version}"),
                verdict,
            });
        }
        // Runners: listing every runner needs an admin token; without one this is
        // skipped. Grouped per release line: one finding names every runner on it.
        if let Ok(runners) = client
            .get_all_pages::<Value>("/runners/all", &[("per_page", "100")], 3)
            .await
        {
            platform.runners = true;
            let ids: Vec<u64> = runners
                .iter()
                .filter_map(|r| r["id"].as_u64())
                .take(100)
                .collect();
            let paths: Vec<String> = ids.iter().map(|id| format!("/runners/{id}")).collect();
            let details = join_all(paths.iter().map(|p| client.get::<Value>(p, &[]))).await;
            let mut by_cycle: BTreeMap<String, (infra::Verdict, Vec<String>, BTreeSet<String>)> =
                BTreeMap::new();
            for d in details.into_iter().flatten() {
                let rv = d["version"].as_str().unwrap_or("").to_string();
                if rv.is_empty() || d["online"].as_bool() == Some(false) {
                    continue;
                }
                let Some(verdict) = infra::verdict(gl, &rv, today, None) else {
                    continue;
                };
                let cycle = infra::match_cycle(gl, &rv).map_or(rv.clone(), |c| c.cycle.clone());
                let name = d["description"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("unnamed")
                    .to_string();
                let entry = by_cycle
                    .entry(cycle)
                    .or_insert_with(|| (verdict, Vec::new(), BTreeSet::new()));
                entry.1.push(name);
                entry.2.insert(rv);
            }
            for (cycle, (verdict, names, versions)) in by_cycle {
                let shown: Vec<&str> = names.iter().take(4).map(String::as_str).collect();
                let more = if names.len() > 4 {
                    format!(" +{} more", names.len() - 4)
                } else {
                    String::new()
                };
                out.push(infra::InfraFinding {
                    repo: platform_repo(PLATFORM_RUNNERS, names.len()),
                    files: Vec::new(),
                    product: "gitlab-runner".into(),
                    version: cycle,
                    what: format!(
                        "{}{more} — {}",
                        shown.join(", "),
                        versions.into_iter().collect::<Vec<_>>().join(", ")
                    ),
                    verdict,
                });
            }
        }
    }
    let rank = |s: &str| {
        ["CRITICAL", "HIGH", "MEDIUM", "LOW"]
            .iter()
            .position(|x| *x == s)
            .unwrap_or(9)
    };
    out.sort_by(|a, b| {
        (rank(a.verdict.severity), &a.repo, &a.product).cmp(&(
            rank(b.verdict.severity),
            &b.repo,
            &b.product,
        ))
    });
    Ok((out, warning, platform))
}

/// Audit pinned dependencies across one project or a whole group.
pub async fn audit_dependencies(
    client: &GitLabClient,
    project_id: &str,
    group_path: &str,
    max_projects: usize,
    summary_only: bool,
    min_severity: Option<&str>,
) -> Result<String> {
    let min_severity = parse_min_severity(min_severity)?;
    let a = collect_audit(client, project_id, group_path, max_projects).await?;
    let report = if summary_only {
        render_dependency_summary(&a.scope, &a.scans, a.unique_deps, &a.findings)
    } else {
        render_dependency_audit(
            &a.scope,
            a.total_repos,
            &a.scans,
            a.unique_deps,
            a.findings,
            &a.infra,
            min_severity,
        )
    };
    Ok(format!("{}{report}", a.warnings))
}

/// Look up one advisory by id: CVE, GHSA, RUSTSEC, GO, PYSEC and other OSV ids.
pub async fn get_vulnerability(id: &str) -> Result<String> {
    let id = id.trim();
    if id.is_empty() {
        return Err(Error::user_input(
            "pass an advisory id, e.g. CVE-2024-3094 or GHSA-…",
        ));
    }
    let v = Osv::from_env()?.vuln(id).await?;
    Ok(render_vulnerability(&v))
}
