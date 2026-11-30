//! GitLab repository tools: search code, tree, languages, compare, tags, stats.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use crate::tools::commits::detect_language;
use serde_json::Value;
use std::collections::BTreeMap;

/// Search code across a project (GitLab blobs search).
/// Repos searched concurrently during a group-wide sweep.
const SEARCH_CONCURRENCY: usize = 12;
/// Cap on repos visited in one group sweep. Truncation is always disclosed —
/// a partial sweep reported as complete is worse than no sweep.
const SEARCH_MAX_REPOS: usize = 60;

/// Ceiling for an explicit `full_sweep`. Still bounded: an unbounded sweep over a
/// large instance is a way to hang, not a way to be thorough.
const SEARCH_FULL_CEILING: usize = 500;

/// Extensions whose content is never readable as a snippet.
const BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "ico", "bmp", "svgz", "pdf", "zip", "gz", "jar", "aar",
    "apk", "so", "dylib", "dll", "exe", "bin", "ttf", "otf", "woff", "woff2", "mp3", "mp4", "jks",
    "keystore", "p12",
];

/// Dependency lockfiles: matches there are almost never what a code search is after.
const LOCKFILES: &[&str] = &[
    "bun.lock",
    "bun.lockb",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "Cargo.lock",
    "composer.lock",
    "Gemfile.lock",
    "poetry.lock",
    "go.sum",
];

#[cfg(test)]
mod tests;

mod fetch;
mod fetch2;
mod logic;
mod render;
pub use self::fetch::*;
pub use self::fetch2::*;
pub(crate) use self::logic::*;
pub(crate) use self::render::*;
