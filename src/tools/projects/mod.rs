//! GitLab project tools.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use serde_json::Value;
use std::fmt::Write as _;

use super::users::{access_level_name, parse_access_level, protection_level_name, resolve_user_id};

/// Scopes accepted for a project access token.
const PAT_SCOPES: &[&str] = &[
    "api",
    "read_api",
    "read_repository",
    "write_repository",
    "read_registry",
    "write_registry",
    "create_runner",
    "manage_runner",
    "k8s_proxy",
    "ai_features",
    "read_observability",
    "write_observability",
    "self_rotate",
];

/// How a freshly minted credential reaches whatever consumes it.
///
/// Modelled as an enum rather than an `Option<&str>` on purpose: in the `Stored` arm
/// the secret is **not in scope at all**, so no later edit to the renderer can leak it
/// by accident, and a test can assert exactly that. A convention that is merely
/// documented gets broken; one the type system enforces does not.
pub(crate) enum CredentialDelivery<'a> {
    /// Written straight into a masked CI/CD variable. The value never reaches output.
    Stored { key: &'a str, protected: bool },
    /// Handed back in the response — and therefore into the transcript and the
    /// model's context, both of which are retained.
    Revealed { value: &'a str },
}

/// What a project's runners mean for a job that is sitting `pending`.
///
/// GitLab renders all four of these as `pending (0s)` — byte-identical output for a
/// missing runner, a sleeping runner, a tag typo and a genuinely busy queue. They are
/// four different problems with four different fixes, and collapsing them into
/// "waiting" is what makes a stuck job unreadable.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RunnerVerdict {
    /// Nothing is attached to the project at all.
    NoRunners,
    /// Runners exist, but every one of them is offline.
    AllOffline,
    /// Runners are online, but none accepts this job's tags.
    NoTagMatch,
    /// At least one online runner can take the job — a pending job here really is
    /// just queued.
    Eligible,
    /// No runner is known to match, but some online runner's tag settings could not
    /// be read — saying "no match" here would be a guess.
    Unknown,
}

pub(crate) struct RunnerFacts {
    /// Online and not paused: able to take a job right now.
    pub online: bool,
    pub tags: Vec<String>,
    /// `None` when neither the list nor the runner's own record said.
    pub run_untagged: Option<bool>,
}

impl RunnerVerdict {
    /// One-line diagnosis for a pending job.
    pub(crate) fn pending_note(&self) -> &'static str {
        match self {
            Self::NoRunners => {
                "no runner is attached to this project — it will wait forever, not fail"
            }
            Self::AllOffline => "every attached runner is offline",
            Self::NoTagMatch => "no online runner accepts this job's tags",
            Self::Eligible => "an online runner matches — genuinely queued",
            Self::Unknown => {
                "no runner is known to match, but the tag settings of some online runners are not visible to this token — cannot tell queued from unrunnable"
            }
        }
    }
}

/// One runner (or runner machine) for the instance-wide inventory.
#[derive(Debug, Clone, Default)]
pub(crate) struct RunnerRow {
    pub id: u64,
    pub description: String,
    pub kind: String,
    pub state: String,
    pub version: String,
    pub platform: String,
    pub contacted: String,
    pub tags: Vec<String>,
    pub scope: String,
    pub jobs_30d: Option<usize>,
}

#[cfg(test)]
mod pat_tests;

mod fetch;
mod fetch2;
mod logic;
mod render;
pub use self::fetch::*;
pub use self::fetch2::*;
pub(crate) use self::logic::*;
pub(crate) use self::render::*;
