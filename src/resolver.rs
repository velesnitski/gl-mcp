//! Multi-instance resolver.
//!
//! Priority:
//! 0. A GitHub link, or `instance: github` (ADR 096)
//! 1. Explicit `instance` parameter
//! 2. Auto-detect from URL domain in identifier
//! 3. Default (first configured instance)

use std::collections::HashMap;

use crate::client::GitLabClient;
use crate::config::Config;
use crate::error::{Error, Result};

/// Resolves which GitLab instance to use for a given request.
pub struct Resolver {
    clients: HashMap<String, GitLabClient>,
    domain_map: HashMap<String, String>,
    default_name: String,
    /// Built in, and apart from `clients`: cross-instance queries are GitLab only.
    github: Option<GitLabClient>,
}

impl Resolver {
    pub fn new(config: &Config) -> Self {
        let mut clients = HashMap::new();
        for inst in &config.instances {
            match GitLabClient::new(inst) {
                Ok(client) => {
                    clients.insert(inst.name.clone(), client);
                }
                Err(e) => {
                    eprintln!("Warning: skipping instance '{}': {e}", inst.name);
                }
            }
        }

        let default_name = config
            .instances
            .first()
            .map(|i| i.name.clone())
            .unwrap_or_else(|| "default".to_string());

        Self {
            clients,
            domain_map: config.domain_map(),
            default_name,
            github: GitLabClient::github(std::env::var("GITHUB_TOKEN").ok().as_deref())
                .map_err(|e| eprintln!("Warning: GitHub is not available: {e}"))
                .ok(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_github(mut self, client: GitLabClient) -> Self {
        self.github = Some(client);
        self
    }

    /// Resolve the client to use.
    ///
    /// - If `instance` is non-empty, use that instance by name.
    /// - If `identifier` contains a URL, extract domain and look up instance.
    /// - Otherwise, use the default instance.
    pub fn resolve(&self, instance: &str, identifier: &str) -> Result<&GitLabClient> {
        // 0. GitHub, by link or by name (a GitLab instance of that name wins)
        if crate::github::github_repo(identifier).is_some()
            || (instance == crate::github::INSTANCE && !self.clients.contains_key(instance))
        {
            return self
                .github
                .as_ref()
                .ok_or_else(|| Error::Config("GITHUB_TOKEN is not usable".into()));
        }

        // 1. Explicit instance
        if !instance.is_empty() {
            return self
                .clients
                .get(instance)
                .ok_or_else(|| Error::NotFound(format!("Unknown instance: {instance}")));
        }

        // 2. Auto-detect from URL
        if identifier.contains("://")
            && let Ok(url) = url::Url::parse(identifier)
            && let Some(host) = url.host_str()
            && let Some(name) = self.domain_map.get(host)
            && let Some(client) = self.clients.get(name)
        {
            return Ok(client);
        }

        // 3. Default
        self.clients
            .get(&self.default_name)
            .ok_or_else(|| Error::Config("No default instance configured".into()))
    }

    /// Return all configured clients (for cross-instance queries).
    pub fn all_clients(&self) -> Vec<(&str, &GitLabClient)> {
        self.clients.iter().map(|(k, v)| (k.as_str(), v)).collect()
    }

    /// Number of configured instances.
    pub fn instance_count(&self) -> usize {
        self.clients.len()
    }
}
