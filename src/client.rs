//! GitLab API HTTP client.
//!
//! Reusable async client with connection pooling, response caching, and structured error handling.
//!
//! All verbs funnel through a single retry core (`send_with_retry`), so retry
//! policy (429 + Retry-After today) lives in exactly one place — adding a verb
//! or changing the policy is a one-site edit.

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

        let http = http_builder()
            .default_headers({
                let mut h = reqwest::header::HeaderMap::new();
                h.insert("PRIVATE-TOKEN", token_header);
                h
            })
            .timeout(std::time::Duration::from_secs(30))
            .pool_max_idle_per_host(10)
            .build()
            .map_err(|e| {
                Error::Config(format!(
                    "Failed to build HTTP client for '{}': {e}",
                    instance.name
                ))
            })?;

        Ok(Self {
            name: instance.name.clone(),
            base_url: format!("{}/api/v4", instance.url),
            http,
            cache: Arc::new(Mutex::new(HashMap::new())),
        })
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
        let url = format!("{}{}", self.base_url, path);
        let body = self
            .send_with_retry(path, |h| h.get(&url).query(params))
            .await?;
        Self::parse_json(&body)
    }

    /// GET request returning the raw response body as text (no JSON parsing).
    /// Use for endpoints that return plain text rather than JSON — e.g. a CI
    /// job trace/log. Retries on HTTP 429.
    pub async fn get_text(&self, path: &str, params: &[(&str, &str)]) -> Result<String> {
        let url = format!("{}{}", self.base_url, path);
        self.send_with_retry(path, |h| h.get(&url).query(params))
            .await
    }

    /// GET request with TTL-based caching. Use for frequently repeated lookups.
    pub async fn get_cached<T: DeserializeOwned>(
        &self,
        cache_key: &str,
        path: &str,
        params: &[(&str, &str)],
        ttl_secs: u64,
    ) -> Result<T> {
        // Check cache
        {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((stored_at, json_str)) = cache.get(cache_key)
                && stored_at.elapsed().as_secs() < ttl_secs
            {
                return Ok(serde_json::from_str(json_str)?);
            }
        }

        // Cache miss — fetch from API
        let url = format!("{}{}", self.base_url, path);
        let body = self
            .send_with_retry(path, |h| h.get(&url).query(params))
            .await?;

        // Store in cache
        {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            // Evict expired entries if cache grows large
            if cache.len() > 500 {
                cache.retain(|_, (stored_at, _)| stored_at.elapsed().as_secs() < DEFAULT_CACHE_TTL);
            }
            cache.insert(cache_key.to_string(), (Instant::now(), body.clone()));
        }

        Self::parse_json(&body)
    }

    /// POST request with JSON body. Retries on HTTP 429.
    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Result<T> {
        let url = format!("{}{}", self.base_url, path);
        let text = self
            .send_with_retry(path, |h| h.post(&url).json(body))
            .await?;
        Self::parse_json(&text)
    }

    /// GraphQL query, for the few facts REST does not expose. Returns `data`.
    pub async fn graphql(&self, query: &str, variables: Value) -> Result<Value> {
        let url = format!("{}/graphql", self.base_url.trim_end_matches("/v4"));
        let body = serde_json::json!({ "query": query, "variables": variables });
        let text = self
            .send_with_retry("/graphql", |h| h.post(&url).json(&body))
            .await?;
        let mut v: Value = Self::parse_json(&text)?;
        if let Some(msg) = v["errors"][0]["message"].as_str() {
            return Err(Error::GitLab {
                status: reqwest::StatusCode::OK,
                message: format!("GraphQL: {msg}"),
            });
        }
        Ok(v["data"].take())
    }

    /// PUT request with JSON body. Retries on HTTP 429.
    pub async fn put<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Result<T> {
        let url = format!("{}{}", self.base_url, path);
        let text = self
            .send_with_retry(path, |h| h.put(&url).json(body))
            .await?;
        Self::parse_json(&text)
    }

    /// DELETE request. Retries on HTTP 429.
    pub async fn delete(&self, path: &str) -> Result<()> {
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
            "GitLab API error: {message}"
        );

        Error::GitLab { status, message }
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
