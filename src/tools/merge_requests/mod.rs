//! GitLab merge request tools.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[cfg(test)]
mod tests;

mod fetch;
mod fetch2;
mod logic;
mod render;
pub use self::fetch::*;
pub use self::fetch2::*;
use self::logic::*;
pub(crate) use self::render::*;
