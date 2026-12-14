//! GitLab commit and diff tools with smart filtering and token compression.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;

// ─── Smart filtering ───

const SKIP_FILES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "composer.lock",
    "go.sum",
    "Cargo.lock",
    "Gemfile.lock",
    "pnpm-lock.yaml",
    "poetry.lock",
    "Pipfile.lock",
];

const SKIP_PATTERNS: &[&str] = &[
    ".min.js",
    ".min.css",
    ".map",
    "vendor/",
    "node_modules/",
    "__generated__",
    ".pb.go",
    "dist/",
    "build/",
];

/// Shared diff processing: parse diffs into language-grouped structure.
struct DiffFile {
    path: String,
    lang: String,
    status: &'static str,
    additions: usize,
    deletions: usize,
    diff_text: String,
}

// ─── Tool implementations ───

/// Selected lines with their 1-based numbers, and the file's total line count.
type NumberedLines<'a> = (Vec<(usize, &'a str)>, usize);

/// Per-day, per-project activity struct.
struct DayProjectStats {
    pushes: u64,
    commits: u64,
    merges: u64,
    mr_opened: u64,
    mr_merged: u64,
    mr_approved: u64,
    other_events: u64,
}

impl DayProjectStats {
    fn new() -> Self {
        Self {
            pushes: 0,
            commits: 0,
            merges: 0,
            mr_opened: 0,
            mr_merged: 0,
            mr_approved: 0,
            other_events: 0,
        }
    }
    fn total(&self) -> u64 {
        self.pushes + self.mr_opened + self.mr_merged + self.mr_approved + self.other_events
    }
}

/// Get the branches and tags that contain a specific commit.
/// Lines of blame shown at most; a window keeps the answer readable and cheap.
const BLAME_MAX_LINES: usize = 300;
/// Window used when only a start line is given.
const BLAME_DEFAULT_WINDOW: u32 = 100;

#[cfg(test)]
mod file_window_tests;

mod events;
mod fetch;
mod fetch2;
mod logic;
mod render;
pub use self::events::*;
pub use self::fetch::*;
pub use self::fetch2::*;
pub use self::logic::*;
pub(crate) use self::render::*;
