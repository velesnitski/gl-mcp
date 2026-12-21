//! gl-mcp — GitLab MCP server.
//!
//! Usage:
//!   gl-mcp                              # stdio transport (default)
//!   gl-mcp --transport http --port 8000 # HTTP/SSE transport for n8n, etc. (loopback;
//!                                       # --host 0.0.0.0 needs GL_MCP_HTTP_TOKEN)
//!   gl-mcp --adoption-report GROUP|GITHUB_URL [--days N] [--gl-instance NAME] > report.html
//!                                       # one-shot: print the AI-adoption HTML
//!                                       # report to stdout and exit. Same engine
//!                                       # as the generate_ai_adoption_report MCP
//!                                       # tool — built for cron/CI consumers.
//!   gl-mcp tools [--json]               # headless (ADR 076): list the tools
//!   gl-mcp run <tool> [key=value ...] [--args JSON|-] [--json] [--timeout 5m] [--fail-on SEV]
//!                                       # headless: call one tool, print the result,
//!                                       # exit 0 ok / 1 tool error / 2 usage error /
//!                                       # 3 audit_dependencies findings ≥ SEV (ADR 090)
//!   gl-mcp --dependency-audit GROUP|'*' [--previous last.json] [--snapshot-out now.json] [--full-out full.html]
//!          [--ci-out ci.html] [--ci-previous last_ci.json] [--ci-snapshot-out now_ci.json]
//!          [--max-projects N] [--gl-instance NAME] > report.html
//!                                       # one-shot: weekly dependency-CVE email,
//!                                       # diffed against last week's snapshot.

// The binary is a thin shell over the library crate. It used to re-declare every
// module, compiling the whole server twice and hiding library dead code behind
// bin-only warnings.
use gl_mcp::config::Config;
use gl_mcp::server::GlMcpServer;
use gl_mcp::{logging, tools};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `--version`/`-V`: print the bare version and exit (no server start, no
    // config required). scripts/sync-mcp-label.py uses this to read the running
    // binary's version when re-keying the /mcp label.
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    // Headless mode (ADR 076): `gl-mcp tools` / `gl-mcp run <tool> ...` call one
    // tool through the in-process server and exit 0 / 1 (tool error) / 2 (usage).
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if gl_mcp::headless::is_headless(&argv) {
        logging::setup_logging_at("gl_mcp=warn");
        logging::setup_sentry();
        let config = match Config::from_env() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("gl-mcp: configuration error: {e} (set GITLAB_URL and GITLAB_TOKEN)");
                std::process::exit(gl_mcp::headless::EXIT_USAGE);
            }
        };
        let code = gl_mcp::headless::run(
            &argv,
            config,
            &mut std::io::stdin(),
            &mut std::io::stdout(),
            &mut std::io::stderr(),
        )
        .await;
        std::process::exit(code);
    }

    logging::setup_logging();
    logging::setup_sentry();
    let instance_id = logging::instance_id();
    eprintln!(
        "gl-mcp v{} starting (instance: {instance_id})",
        env!("CARGO_PKG_VERSION")
    );

    let config = Config::from_env().unwrap_or_else(|e| {
        eprintln!("Configuration error: {e}");
        eprintln!("Set GITLAB_URL and GITLAB_TOKEN environment variables.");
        std::process::exit(1);
    });

    eprintln!(
        "Configured {} instance(s), read_only={}",
        config.instances.len(),
        config.read_only,
    );

    let args: Vec<String> = std::env::args().collect();

    // One-shot CLI mode: --adoption-report GROUP [--days N] [--gl-instance NAME].
    // Prints the same HTML the generate_ai_adoption_report MCP tool returns,
    // then exits. Lets cron/CI (e.g. a weekly email workflow) reuse the exact
    // adoption engine without speaking MCP.
    if let Some(group) = args
        .iter()
        .position(|a| a == "--adoption-report")
        .and_then(|i| args.get(i + 1))
    {
        let days: u32 = args
            .iter()
            .position(|a| a == "--days")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(30);
        let instance = args
            .iter()
            .position(|a| a == "--gl-instance")
            .and_then(|i| args.get(i + 1))
            .map(|s| s.as_str())
            .unwrap_or("");

        let resolver = gl_mcp::resolver::Resolver::new(&config);
        let client = match tools::adoption::github_repo(group) {
            Some(_) => None,
            None => Some(
                resolver
                    .resolve(instance, "")
                    .map_err(|e| anyhow::anyhow!("{e}"))?,
            ),
        };
        let html = tools::adoption::generate_ai_adoption_report(
            client,
            group,
            days,
            tools::adoption::DORMANT_DAYS,
            None,
        )
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        println!("{html}");
        return Ok(());
    }

    // One-shot CLI mode: --dependency-audit GROUP. Prints the weekly email HTML and
    // writes the snapshot (with the subject line) for the next run to diff against.
    if let Some(group) = args
        .iter()
        .position(|a| a == "--dependency-audit")
        .and_then(|i| args.get(i + 1))
    {
        let flag = |name: &str| {
            args.iter()
                .position(|a| a == name)
                .and_then(|i| args.get(i + 1))
                .cloned()
        };
        let max_projects: usize = flag("--max-projects")
            .and_then(|s| s.parse().ok())
            .unwrap_or(200);
        let instance = flag("--gl-instance").unwrap_or_default();
        // A missing previous snapshot is the first run, not an error.
        let previous = flag("--previous").and_then(|p| std::fs::read_to_string(p).ok());
        let ci_previous = flag("--ci-previous").and_then(|p| std::fs::read_to_string(p).ok());
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();

        let resolver = gl_mcp::resolver::Resolver::new(&config);
        let client = resolver
            .resolve(&instance, "")
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let report = tools::dep_report::weekly_report(
            client,
            group,
            max_projects,
            previous.as_deref(),
            ci_previous.as_deref(),
            &today,
        )
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        if let Some(out) = flag("--snapshot-out") {
            std::fs::write(&out, &report.snapshot)?;
        }
        if let Some(out) = flag("--full-out") {
            std::fs::write(&out, &report.full)?;
        }
        // CI-file literals: a separate email for a restricted list (ADR 079).
        if let Some(out) = flag("--ci-out") {
            std::fs::write(&out, &report.ci_body)?;
        }
        if let Some(out) = flag("--ci-snapshot-out") {
            std::fs::write(&out, &report.ci_snapshot)?;
        }
        println!("{}", report.body);
        return Ok(());
    }

    let transport = args
        .iter()
        .position(|a| a == "--transport")
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
        .unwrap_or("stdio");

    let port: u16 = args
        .iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(8000);

    // HTTP binds loopback unless told otherwise (see http_guard).
    let host = args
        .iter()
        .position(|a| a == "--host")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_else(|| "127.0.0.1".to_string());

    match transport {
        "http" | "sse" | "streamable-http" => {
            #[cfg(feature = "http")]
            {
                serve_http(config, &host, port).await
            }
            #[cfg(not(feature = "http"))]
            {
                let _ = (config, &host, port);
                anyhow::bail!("HTTP transport not compiled (rebuild with --features http)");
            }
        }
        _ => {
            let _ = (port, host);
            serve_stdio(config).await
        }
    }
}

async fn serve_stdio(config: Config) -> anyhow::Result<()> {
    use rmcp::ServiceExt;
    use rmcp::transport::stdio;

    let server = GlMcpServer::new(config);
    let service = server.serve(stdio()).await?;
    eprintln!("gl-mcp: serving via stdio");
    service.waiting().await?;
    Ok(())
}

#[cfg(feature = "http")]
async fn serve_http(config: Config, host: &str, port: u16) -> anyhow::Result<()> {
    use axum::response::IntoResponse;
    use gl_mcp::http_guard;
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    };
    use std::net::SocketAddr;
    use std::sync::Arc;

    // Fail closed: off loopback without a token, the server does not start.
    let policy = http_guard::policy(
        host,
        std::env::var(http_guard::TOKEN_ENV).ok().as_deref(),
        std::env::var(http_guard::ALLOWED_HOSTS_ENV).ok().as_deref(),
    )
    .map_err(|e| anyhow::anyhow!(e))?;

    let session_manager = Arc::new(LocalSessionManager::default());
    let http_config = match &policy.allowed_hosts {
        None => StreamableHttpServerConfig::default(),
        Some(hosts) if hosts.is_empty() => {
            StreamableHttpServerConfig::default().disable_allowed_hosts()
        }
        Some(hosts) => StreamableHttpServerConfig::default().with_allowed_hosts(hosts.clone()),
    };

    let mcp_service = StreamableHttpService::new(
        move || Ok(GlMcpServer::new(config.clone())),
        session_manager,
        http_config,
    );

    let mut app = axum::Router::new().fallback_service(mcp_service);
    if let Some(token) = policy.token.clone() {
        let token = Arc::new(token);
        app = app.layer(axum::middleware::from_fn(
            move |req: axum::extract::Request, next: axum::middleware::Next| {
                let token = token.clone();
                async move {
                    let header = req
                        .headers()
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok());
                    if http_guard::authorized(header, &token) {
                        next.run(req).await
                    } else {
                        axum::http::StatusCode::UNAUTHORIZED.into_response()
                    }
                }
            },
        ));
    }

    let addr = SocketAddr::new(policy.bind, port);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!(
        "gl-mcp: serving HTTP on http://{addr}/mcp ({})",
        if policy.token.is_some() {
            "bearer token required"
        } else {
            "loopback only, no token"
        }
    );

    axum::serve(listener, app).await?;
    Ok(())
}
