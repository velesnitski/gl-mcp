//! Secrets written into CI files (ADR 077).
//!
//! A credential typed into `.gitlab-ci.yml` is readable by everyone who can read the
//! repository, by every fork and clone, and stays in git history after the line is
//! deleted. The variable audit never sees it: it is not a CI variable at all.
//!
//! **No value ever leaves this module.** A hit carries the file, the line, the key it
//! was assigned to, how it was written, whether the line is commented out, and the
//! value's length. A scanner that prints the secrets it finds into a report or a
//! logged transcript has reproduced the leak it reports.
//!
//! To tell one credential copied into several files from several credentials, a hit
//! also carries a fingerprint: the value hashed with a key drawn at random when the
//! process starts. Equal values compare equal within one run; the key dies with the
//! process, so a fingerprint means nothing outside it and is never written anywhere.

use std::hash::{BuildHasher, RandomState};
use std::sync::LazyLock;

use regex::Regex;

/// How the secret was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SecretKind {
    /// `PASSWORD: value`, `export TOKEN=value`, `FOO_SECRET=value cmd`.
    Assignment,
    /// `PRIVATE-TOKEN: value`, `Authorization: Bearer value` in a script line.
    Header,
    /// `--password value`, `--token=value`.
    Flag,
    /// `scheme://user:password@host`.
    UrlCredential,
    /// A credential recognisable by its own format, whatever it is assigned to.
    KnownFormat(&'static str),
    /// The initial password of a database service container (`MYSQL_ROOT_PASSWORD`,
    /// `POSTGRES_PASSWORD`, …): usually a throwaway test database, so one level lower.
    ServiceDatabase,
    /// The public half of a key pair: an access key ID (`S3_ACCESS_KEY`, `AKIA…`).
    /// It names the key and signs nothing alone, so it is MEDIUM, not a live secret.
    Identifier,
}

impl SecretKind {
    pub(crate) fn describe(self) -> String {
        match self {
            Self::Assignment => "literal value assigned".into(),
            Self::Header => "literal credential in an HTTP header".into(),
            Self::Flag => "literal value passed on the command line".into(),
            Self::UrlCredential => "password embedded in a URL".into(),
            Self::KnownFormat(what) => format!("{what} in the file"),
            Self::ServiceDatabase => "literal password for a database service container (fine for a throwaway test database; never reuse it)".into(),
            Self::Identifier => "access key ID in the file (names the key, signs nothing alone; keep it next to its secret in CI variables)".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SecretHit {
    pub path: String,
    pub line: usize,
    /// The variable, header or flag name; "-" for a bare credential.
    pub key: String,
    pub kind: SecretKind,
    /// The line is commented out: no longer used, still in the file and in history.
    pub commented: bool,
    /// Length of the value. The value itself is never kept.
    pub len: usize,
    /// Equal for equal values within this process only (see the module docs).
    pub fingerprint: u64,
    /// What the value itself suggests, judged without keeping it (ADR 081).
    pub evidence: Evidence,
}

/// Evidence from the value's shape: a known credential format makes a finding
/// near-certain; a trivial value (a default word, a repeated or sequential run) is most likely a
/// test default or a leftover, so it is MEDIUM, not a live secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Evidence {
    /// The value has the format of a specific credential type.
    Format(&'static str),
    /// Long and random-looking: mixed letters and digits, no dictionary shape.
    Random,
    /// A default, a repeated or sequential run, or a short number.
    Trivial,
    /// Nothing either way.
    Unclear,
}

impl Evidence {
    /// One line for reports: why the finding is (or likely is not) a real credential.
    pub(crate) fn note(self) -> Option<String> {
        match self {
            Self::Format(what) => Some(format!("format matches {what}")),
            Self::Random => Some("random-looking value".into()),
            Self::Trivial => Some("trivial value (default, repeated or sequential): likely a test or leftover — confirm nothing accepts it".into()),
            Self::Unclear => None,
        }
    }
}

/// Credential formats recognisable from the value alone, beyond `KNOWN` (which
/// matches anywhere on a line): these need the whole value.
static VALUE_FORMATS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        (
            "an Apple app-specific password",
            r"^[a-z]{4}-[a-z]{4}-[a-z]{4}-[a-z]{4}$",
        ),
        (
            "a YouTrack permanent token",
            r"^perm[:-][A-Za-z0-9+/=._-]{20,}$",
        ),
        (
            "a GitLab token",
            r"^gl(?:pat|dt|cbt|ptt|rt|oas)-[A-Za-z0-9_-]{20,}$",
        ),
        (
            "a Slack webhook",
            r"^https://hooks\.slack\.com/services/\S+$",
        ),
        ("a Telegram bot token", r"^\d{8,10}:[A-Za-z0-9_-]{35}$"),
        ("a JWT", r"^eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\."),
        (
            "an API key with a provider prefix",
            r"^(?:sk|pk|rk|xai|AKIA|ghp|gho|sk-ant|sk-proj)[-_][A-Za-z0-9_-]{16,}$",
        ),
    ]
    .into_iter()
    .map(|(what, re)| (what, Regex::new(re).unwrap()))
    .collect()
});

const DEFAULTS: &[&str] = &[
    "password",
    "passw0rd",
    "pass",
    "admin",
    "root",
    "secret",
    "test",
    "testtest",
    "test123",
    "qwerty",
    "qwerty123",
    "changeit",
    "default",
    "demo",
    "guest",
    "user",
    "letmein",
    "welcome",
    "abc123",
    "token",
    "dev",
    "local",
];

/// Key fragments that name a secret. Bare `KEY` is deliberately absent: GitLab's own
/// `cache: key:` would match it on nearly every pipeline.
const SECRET_KEY: &[&str] = &[
    "PASSWORD",
    "PASSWD",
    "PASSPHRASE",
    "PWD",
    "SECRET",
    "TOKEN",
    "API_KEY",
    "APIKEY",
    "ACCESS_KEY",
    "PRIVATE_KEY",
    "SIGNING_KEY",
    "CREDENTIAL",
    "WEBHOOK",
    "DSN",
];

/// Fragments that make a secret-sounding key something else: who, where, how long.
const NOT_SECRET: &[&str] = &[
    "USER",
    "LOGIN",
    "EMAIL",
    "_ID",
    "_PATH",
    "_FILE",
    "_NAME",
    "_TYPE",
    "_LENGTH",
    "_TTL",
    "_EXPIR",
    "_HEADER",
    "_SCOPE",
    "_ENABLED",
    "_DISABLED",
    "_REQUIRED",
];

impl SecretHit {
    /// HIGH for a live credential; MEDIUM when commented out or a service-container
    /// password.
    pub(crate) fn high(&self) -> bool {
        !self.commented
            && !matches!(
                self.kind,
                SecretKind::ServiceDatabase | SecretKind::Identifier
            )
            && self.evidence != Evidence::Trivial
    }

    /// Why this hit is not worth reporting, if it is not (ADR 082): the public half of a
    /// key pair, or a throwaway service-container password that is also trivial. Both
    /// are listed as skipped, by category, so a skip can still be checked.
    pub(crate) fn not_reported(&self) -> Option<&'static str> {
        match (self.kind, self.evidence) {
            (SecretKind::Identifier, _) => Some("names a key, signs nothing"),
            (SecretKind::ServiceDatabase, Evidence::Trivial) => {
                Some("trivial password of a test service container")
            }
            _ => None,
        }
    }
}

/// Values that are an address, not a credential: an email, a hostname or IP, or a
/// URL with no user info, no query and no token-length path segment (a webhook's
/// long segment is its secret, so webhooks still count).
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[^@\s:/]+@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}|(?:\d{1,3}\.){3}\d{1,3}(?::\d+)?|[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,24}(?::\d+)?|https?://[^\s/@?]+(?:/[^\s?@]*)?)$").unwrap()
});

/// A pointer into a secret store, not the secret: GCP `--set-secrets KEY=name:latest`
/// (or `name:3`), `projects/…/secrets/…`, AWS Secrets Manager and SSM ARNs, Vault
/// paths, 1Password `op://` references. `--set-secrets` takes a comma-separated list,
/// so the rest of the list may follow.
static SECRET_STORE_REF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Za-z0-9_.-]+:(?:latest|\d{1,3})|projects/[^/\s]+/secrets/\S+|arn:aws:(?:secretsmanager|ssm):\S+|vault:\S+|secret/data/\S+|op://\S+)(?:,\S*)?$").unwrap()
});

/// A BuildKit / Podman secret mount: `--secret id=name,env=VAR`, `id=name,src=path`.
/// It names where the build reads the secret from; the value is not in the line.
static BUILD_SECRET_MOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:id|type|target|required|mode|uid|gid)=[^,\s]*,)*(?:id=[^,\s]+)(?:,(?:src|source|env|type|target|required|mode|uid|gid)=[^,\s]*)*$").unwrap()
});

/// A run-time reference: `$NAME`, `${NAME}`, `$(command)`. A `$` followed by anything
/// else is part of a literal (a password may contain one), not a reference.
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$(?:\{?[A-Za-z_]|\()").unwrap());

/// Drawn once per process and never stored: fingerprints cannot be compared across
/// runs or reversed by anyone who sees one.
static RUN_KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);

/// A value: double-quoted (escapes allowed, `\"…\"` too), single-quoted, or bare.
const VALUE: &str = r#"(\\?"(?:[^"\\]|\\.)*\\?"|\\?'[^']*'|[^\s"'#;]+)"#;

/// YAML `KEY: value` — the whole line, so `token: …` inside a sentence in an `echo`
/// or a comment is prose, not an assignment.
static YAML_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"^(?:-\s+)?["']?([A-Za-z_][A-Za-z0-9_.-]*)["']?\s*:\s+{VALUE}\s*(?:#.*)?$"#
    ))
    .unwrap()
});
/// Shell `KEY=value`, anywhere on the line (`export`, inline env, form fields).
static SHELL_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"(?:^|[\s;&("'])(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)={VALUE}"#
    ))
    .unwrap()
});
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(private-token|job-token|deploy-token|x-api-key|api-key|authorization)\s*:\s*(?:(?:bearer|basic|token)\s+)?([^\s"'\\]+)"#).unwrap()
});
static FLAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(--(?:password|passwd|pass|token|api-key|apikey|secret|client-secret|auth-token))(?:=|\s+)("[^"]*"|'[^']*'|[^\s"'\\]+)"#).unwrap()
});
static URL_CRED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"[A-Za-z][A-Za-z0-9+.-]*://([^/\s:@"']+):([^@\s/"']+)@"#).unwrap()
});

/// Credential formats recognisable without a key. Each pattern is specific enough
/// that a match is the credential itself, not something that resembles one.
static KNOWN: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        (
            "a GitLab access token",
            r"\bgl(?:pat|dt|cbt|ptt|rt|oas)-[A-Za-z0-9_-]{20,}",
        ),
        (
            "a GitHub token",
            r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{50,})",
        ),
        ("a Slack token", r"\bxox[abposr]-[A-Za-z0-9-]{10,}"),
        ("an AWS access key id", r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b"),
        ("a Google API key", r"\bAIza[0-9A-Za-z_-]{35}\b"),
        ("a Stripe live key", r"\b[sr]k_live_[0-9A-Za-z]{20,}"),
    ]
    .into_iter()
    .map(|(what, re)| (what, Regex::new(re).unwrap()))
    // The PEM armour is assembled, so this file never carries a key-shaped line.
    .chain(std::iter::once((
        "a private key block",
        Regex::new(&format!(
            "-----BEGIN (?:[A-Z]+ )?{}-----",
            ["PRIVATE", "KEY"].join(" ")
        ))
        .unwrap(),
    )))
    .collect()
});

/// One credential and every place it is written: the same value in several files is
/// one rotation, not several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Credential {
    /// Names it was assigned to, sorted; "-" never appears (a bare credential is
    /// named by how it was recognised).
    pub keys: Vec<String>,
    /// (repository, file, line, commented out), sorted.
    pub places: Vec<(String, String, usize, bool)>,
    /// At least one copy is a live (HIGH) line.
    pub live: bool,
    /// What the value suggests (same value, so same for every copy).
    pub evidence: Evidence,
}

#[cfg(test)]
mod tests;

mod logic;
pub(crate) use self::logic::*;
