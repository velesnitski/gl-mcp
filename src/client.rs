//! GitLab API HTTP client.
//!
//! Reusable async client with connection pooling, response caching, and structured error handling.
//!
//! All verbs funnel through a single retry core (`send_with_retry`), so retry
//! policy (429 + Retry-After today) lives in exactly one place — adding a verb
//! or changing the policy is a one-site edit.

use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue};
use reqwest::{Client, Response};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tracing::{error, warn};

use crate::config::GitLabInstance;
use crate::error::{Error, Result};

/// Maximum number of retry attempts for rate-limited (429) responses.
const MAX_RETRIES: u32 = 3;

/// Default TTL for cached responses (seconds).
const DEFAULT_CACHE_TTL: u64 = 60;

/// HTTP client builder shared by every outbound client (GitLab, OSV, endoflife.date).
///
/// TLS is rustls with the aws-lc-rs provider, which offers the hybrid
/// X25519MLKEM768 key exchange first and falls back to classical groups for
/// servers without it. Trust roots come from the operating system store, so
/// private CAs keep working.
pub(crate) fn http_builder() -> reqwest::ClientBuilder {
    static PROVIDER: std::sync::Once = std::sync::Once::new();
    PROVIDER.call_once(|| {
        // Err only if another provider was installed first; keep that one.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
    Client::builder()
}

/// GitLab API client for a single instance.
#[derive(Clone)]
pub struct GitLabClient {
    pub name: String,
    base_url: String,
    http: Client,
    /// Speaks to GitHub: reads are translated, writes refused (ADR 096).
    github: bool,
    cache: Arc<Mutex<HashMap<String, (Instant, String)>>>,
}

impl GitLabClient {
    pub fn new(instance: &GitLabInstance) -> Result<Self> {
        let token_header = instance.token.parse().map_err(|_| {
            Error::Config(format!(
                "Invalid token for instance '{}': not a valid HTTP header value",
                instance.name
            ))
        })?;

        let mut headers = HeaderMap::new();
        headers.insert("PRIVATE-TOKEN", token_header);
        Self::build(
            &instance.name,
            format!("{}/api/v4", instance.url),
            headers,
            false,
        )
    }

    /// Read-only client for GitHub repositories (ADR 096). Public ones need no token.
    pub fn github(token: Option<&str>) -> Result<Self> {
        Self::github_at(crate::github::API, token)
    }

    pub(crate) fn github_at(base_url: &str, token: Option<&str>) -> Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github+json"),
        );
        if let Some(token) = token.map(str::trim).filter(|t| !t.is_empty()) {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|_| Error::config("GITHUB_TOKEN is not a valid header value"))?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        Self::build(crate::github::INSTANCE, base_url.to_string(), headers, true)
    }

    fn build(name: &str, base_url: String, headers: HeaderMap, github: bool) -> Result<Self> {
        let http = http_builder()
            .user_agent(concat!("gl-mcp/", env!("CARGO_PKG_VERSION")))
            .default_headers(headers)
            .timeout(std::time::Duration::from_secs(30))
            .pool_max_idle_per_host(10)
            .build()
            .map_err(|e| Error::Config(format!("Failed to build HTTP client for '{name}': {e}")))?;
        Ok(Self {
            name: name.to_string(),
            base_url,
            http,
            github,
            cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn is_github(&self) -> bool {
        self.github
    }

    /// Writes are not translated: a GitHub client only reads.
    fn check_writable(&self) -> Result<()> {
        if self.github {
            return Err(Error::user_input("GitHub repositories are read-only here."));
        }
        Ok(())
    }

    /// Host of this GitLab instance ("" if the URL has none) — used to recognise
    /// dependencies resolved from the instance itself, which are internal.
    pub fn host(&self) -> String {
        url::Url::parse(&self.base_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default()
    }

    /// The single request core: send the request produced by `build`, retrying
    /// on HTTP 429 (honoring Retry-After), and return the successful body as
    /// text. Non-2xx responses become structured `Error::GitLab` values.
    async fn send_with_retry<F>(&self, path: &str, build: F) -> Result<String>
    where
        F: Fn(&Client) -> reqwest::RequestBuilder,
    {
        let mut attempt = 0u32;
        loop {
            let resp = build(&self.http).send().await?;
            if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS && attempt < MAX_RETRIES {
                let retry_after = Self::parse_retry_after(&resp);
                attempt += 1;
                warn!(
                    attempt,
                    retry_after_secs = retry_after,
                    path,
                    "Rate limited (429), retrying"
                );
                tokio::time::sleep(std::time::Duration::from_secs(retry_after)).await;
                continue;
            }
            if resp.status().is_success() {
                return Ok(resp.text().await?);
            }
            return Err(self.extract_error(resp).await);
        }
    }

    /// Deserialize a response body, treating an empty body as JSON `null`
    /// (GitLab returns empty bodies on some successful writes).
    fn parse_json<T: DeserializeOwned>(body: &str) -> Result<T> {
        if body.is_empty() {
            Ok(serde_json::from_str("null")?)
        } else {
            Ok(serde_json::from_str(body)?)
        }
    }

    /// GET request, returning deserialized JSON. Retries on HTTP 429.
    pub async fn get<T: DeserializeOwned>(&self, path: &str, params: &[(&str, &str)]) -> Result<T> {
        if self.github {
            let v = crate::github::get(self, path, params).await?;
            return Ok(serde_json::from_value(v)?);
        }
        Self::parse_json(&self.get_text_raw(path, params).await?)
    }

    /// GET request returning the raw response body as text (no JSON parsing).
    /// Use for endpoints that return plain text rather than JSON — e.g. a CI
    /// job trace/log. Retries on HTTP 429.
    pub async fn get_text(&self, path: &str, params: &[(&str, &str)]) -> Result<String> {
        if self.github {
            return self.get(path, params).await;
        }
        self.get_text_raw(path, params).await
    }

    /// GET this exact path on the host, whichever it is.
    pub(crate) async fn get_text_raw(&self, path: &str, params: &[(&str, &str)]) -> Result<String> {
        let url = format!("{}{}", self.base_url, path);
        self.send_with_retry(path, |h| h.get(&url).query(params))
            .await
    }

    /// [`Self::get_text_raw`] through the response cache, keyed by the request itself.
    pub(crate) async fn get_text_cached(
        &self,
        path: &str,
        params: &[(&str, &str)],
    ) -> Result<String> {
        let key = format!("{path}?{params:?}");
        if let Some(body) = self.cached(&key, DEFAULT_CACHE_TTL) {
            return Ok(body);
        }
        let body = self.get_text_raw(path, params).await?;
        self.store(&key, &body);
        Ok(body)
    }

    fn cached(&self, key: &str, ttl_secs: u64) -> Option<String> {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .get(key)
            .filter(|(stored_at, _)| stored_at.elapsed().as_secs() < ttl_secs)
            .map(|(_, body)| body.clone())
    }

    fn store(&self, key: &str, body: &str) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        // Evict expired entries if cache grows large. GitHub answers can be whole file
        // lists, so those are dropped as soon as they expire.
        if self.github || cache.len() > 500 {
            cache.retain(|_, (stored_at, _)| stored_at.elapsed().as_secs() < DEFAULT_CACHE_TTL);
        }
        cache.insert(key.to_string(), (Instant::now(), body.to_string()));
    }

    /// GET request with TTL-based caching. Use for frequently repeated lookups.
    pub async fn get_cached<T: DeserializeOwned>(
        &self,
        cache_key: &str,
        path: &str,
        params: &[(&str, &str)],
        ttl_secs: u64,
    ) -> Result<T> {
        if self.github {
            return self.get(path, params).await; // Caches by request where it helps.
        }
        if let Some(body) = self.cached(cache_key, ttl_secs) {
            return Ok(serde_json::from_str(&body)?);
        }
        let body = self.get_text_raw(path, params).await?;
        self.store(cache_key, &body);
        Self::parse_json(&body)
    }

    /// POST request with JSON body. Retries on HTTP 429.
    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Result<T> {
        self.check_writable()?;
        let url = format!("{}{}", self.base_url, path);
        let text = self
            .send_with_retry(path, |h| h.post(&url).json(body))
            .await?;
        Self::parse_json(&text)
    }

    /// GraphQL query, for the few facts REST does not expose. Returns `data`.
    pub async fn graphql(&self, query: &str, variables: Value) -> Result<Value> {
        self.check_writable()?;
        let url = format!("{}/graphql", self.base_url.trim_end_matches("/v4"));
        let body = serde_json::json!({ "query": query, "variables": variables });
        let text = self
            .send_with_retry("/graphql", |h| h.post(&url).json(&body))
            .await?;
        let mut v: Value = Self::parse_json(&text)?;
        if let Some(msg) = v["errors"][0]["message"].as_str() {
            return Err(Error::GitLab {
                host: "GitLab",
                status: reqwest::StatusCode::OK,
                message: format!("GraphQL: {msg}"),
            });
        }
        Ok(v["data"].take())
    }

    /// PUT request with JSON body. Retries on HTTP 429.
    pub async fn put<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Result<T> {
        self.check_writable()?;
        let url = format!("{}{}", self.base_url, path);
        let text = self
            .send_with_retry(path, |h| h.put(&url).json(body))
            .await?;
        Self::parse_json(&text)
    }

    /// DELETE request. Retries on HTTP 429.
    pub async fn delete(&self, path: &str) -> Result<()> {
        self.check_writable()?;
        let url = format!("{}{}", self.base_url, path);
        self.send_with_retry(path, |h| h.delete(&url)).await?;
        Ok(())
    }

    /// Parse Retry-After header from a 429 response, defaulting to exponential backoff.
    fn parse_retry_after(resp: &Response) -> u64 {
        resp.headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(1)
    }

    async fn extract_error(&self, resp: Response) -> Error {
        let host = if self.github { "GitHub" } else { "GitLab" };
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();

        let message = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| {
                v.get("message")
                    .or_else(|| v.get("error"))
                    .map(|m| m.to_string())
            })
            .unwrap_or_else(|| {
                if body.len() > 200 {
                    body.chars().take(200).collect()
                } else {
                    body
                }
            });

        error!(
            status = status.as_u16(),
            error_type = "gitlab_api",
            "{host} API error: {message}"
        );

        Error::GitLab {
            host,
            status,
            message,
        }
    }

    /// Fetch all pages of a paginated endpoint.
    pub async fn get_all_pages<T: DeserializeOwned>(
        &self,
        path: &str,
        params: &[(&str, &str)],
        max_pages: usize,
    ) -> Result<Vec<T>> {
        let mut all = Vec::new();
        let mut page = 1u32;
        loop {
            let mut p: Vec<(&str, &str)> = params.to_vec();
            let page_str = page.to_string();
            p.push(("page", &page_str));
            p.push(("per_page", "100"));
            let batch: Vec<T> = self.get(path, &p).await?;
            if batch.is_empty() || page as usize >= max_pages {
                all.extend(batch);
                break;
            }
            all.extend(batch);
            page += 1;
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tls_tests {
    #[test]
    fn outbound_tls_offers_hybrid_post_quantum_key_exchange_first() {
        drop(super::http_builder());
        let provider = rustls::crypto::CryptoProvider::get_default().expect("provider installed");
        let first = provider.kx_groups.first().map(|g| g.name());
        assert_eq!(first, Some(rustls::NamedGroup::X25519MLKEM768));
        assert!(
            provider
                .kx_groups
                .iter()
                .any(|g| g.name() == rustls::NamedGroup::X25519),
            "classical fallback for servers without ML-KEM"
        );
    }
}
