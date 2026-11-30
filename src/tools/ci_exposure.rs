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

/// What the value suggests. Never stored: only the verdict is.
pub(crate) fn evidence(key: &str, value: &str) -> Evidence {
    let v = unquote(value);
    if let Some((what, _)) = VALUE_FORMATS.iter().find(|(_, re)| re.is_match(v)) {
        return Evidence::Format(what);
    }
    let lower = v.to_ascii_lowercase();
    let chars: Vec<char> = v.chars().collect();
    let same = chars.windows(2).all(|w| w[0] == w[1]);
    let step =
        |d: i32| chars.len() >= 3 && chars.windows(2).all(|w| w[1] as i32 - w[0] as i32 == d);
    let short_number = chars.len() <= 6 && chars.iter().all(char::is_ascii_digit);
    let named_after_key = lower == key.to_ascii_lowercase()
        || lower.replace(['-', '_'], "") == key.to_ascii_lowercase().replace(['-', '_'], "");
    if same
        || step(1)
        || step(-1)
        || short_number
        || named_after_key
        || DEFAULTS.contains(&lower.as_str())
    {
        return Evidence::Trivial;
    }
    let (letters, digits) = (
        chars.iter().any(|c| c.is_ascii_alphabetic()),
        chars.iter().any(char::is_ascii_digit),
    );
    let distinct = chars
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    if chars.len() >= 20 && letters && digits && distinct * 2 >= chars.len().min(40) {
        return Evidence::Random;
    }
    Evidence::Unclear
}

/// CI definition files: the root file and the conventional homes of included files.
pub(crate) fn is_ci_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let yaml = name.ends_with(".yml") || name.ends_with(".yaml");
    name == ".gitlab-ci.yml"
        || (yaml && (name.ends_with(".gitlab-ci.yml") || name.ends_with(".gitlab-ci.yaml")))
        || (yaml
            && (lower.starts_with(".gitlab/")
                || lower.starts_with("ci/")
                || lower.contains("/ci/")))
}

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

/// Initialisation variables of the official database images: they set the password
/// of the service container the job starts, not of a real database.
fn service_database_key(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    ["MYSQL_", "MARIADB_", "POSTGRES_", "MONGO_INITDB_"]
        .iter()
        .any(|p| k.starts_with(p))
}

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

/// Front-end build variables: every framework inlines these into the JavaScript it
/// ships, so their values are public by design (an error-tracking DSN, a payment provider's
/// client-side token). A name that still says SECRET, PRIVATE or PASSWORD is reported:
/// that is a secret about to be published, not public config.
pub(crate) fn browser_public_key(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    let public = [
        "NUXT_PUBLIC_",
        "NEXT_PUBLIC_",
        "VITE_",
        "REACT_APP_",
        "VUE_APP_",
        "EXPO_PUBLIC_",
        "GATSBY_",
        "PUBLIC_",
    ]
    .iter()
    .any(|p| k.starts_with(p));
    public
        && !["SECRET", "PRIVATE", "PASSWORD", "PASSWD"]
            .iter()
            .any(|m| k.contains(m))
}

/// Names of the public half of a key pair: an access key ID, a public or publishable
/// key, a client ID. They identify a key; on their own they sign nothing. A name that
/// says SECRET or PRIVATE is never one.
pub(crate) fn identifier_key(key: &str) -> bool {
    let k = key.to_ascii_uppercase().replace(['-', '.'], "_");
    if k.contains("SECRET") || k.contains("PRIVATE") {
        return false;
    }
    [
        "ACCESS_KEY",
        "ACCESSKEY",
        "KEY_ID",
        "PUBLIC_KEY",
        "PUB_KEY",
        "PUBKEY",
        "PUBLISHABLE",
    ]
    .iter()
    .any(|m| k.contains(m))
        || k.ends_with("_ID")
}

pub(crate) fn secret_key(key: &str) -> bool {
    let k = key.to_ascii_uppercase().replace(['-', '.'], "_");
    SECRET_KEY.iter().any(|m| k.contains(m))
        && !NOT_SECRET.iter().any(|m| k.contains(m))
        && !browser_public_key(key)
}

/// A value that holds no credential: a reference resolved at run time, a
/// placeholder, a flag value or a path.
pub(crate) fn harmless(value: &str) -> bool {
    harmless_reason(value).is_some()
}

/// Public material only: SSH public keys (alone or in a list) or certificates, and
/// nothing private.
pub(crate) fn public_keys_only(value: &str) -> bool {
    let ssh = ["ssh-rsa ", "ssh-ed25519 ", "ecdsa-sha2-", "sk-ssh-ed25519@"]
        .iter()
        .any(|p| value.contains(p));
    let cert = value.contains("BEGIN CERTIFICATE");
    (ssh || cert) && !value.contains("PRIVATE")
}

/// Values that are an address, not a credential: an email, a hostname or IP, or a
/// URL with no user info, no query and no token-length path segment (a webhook's
/// long segment is its secret, so webhooks still count).
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[^@\s:/]+@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}|(?:\d{1,3}\.){3}\d{1,3}(?::\d+)?|[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,24}(?::\d+)?|https?://[^\s/@?]+(?:/[^\s?@]*)?)$").unwrap()
});

fn address(v: &str) -> bool {
    ADDRESS.is_match(v)
        && !v.split(['/', '.']).skip(1).any(|seg| {
            seg.len() >= 20
                && seg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':'))
        })
}

/// Why a value is not a credential, if it is not: a category, never the value.
pub(crate) fn harmless_reason(value: &str) -> Option<&'static str> {
    let v = unquote(value);
    if v.is_empty() {
        return Some("empty");
    }
    if REFERENCE.is_match(v) {
        return Some("reference to another variable"); // `$VAR`, `${VAR}`, `$(cat file)`
    }
    if SECRET_STORE_REF.is_match(v) {
        return Some("reference to a secret store");
    }
    if BUILD_SECRET_MOUNT.is_match(v) {
        return Some("build secret mount (reads the value at build time)");
    }
    if public_keys_only(v) {
        return Some("public keys or certificates only");
    }
    if address(v) {
        return Some("an address (email, host or URL without credentials)");
    }
    let lower = v.to_ascii_lowercase();
    let placeholder = v.chars().all(|c| matches!(c, '*' | 'x' | 'X' | '.' | '-' | '_'))
        // `<your password>` is cut at its first space, so the closing `>` is often gone.
        || v.starts_with('<')
        || v.starts_with("{{") // a template; the pattern stops at its first space
        || ["changeme", "change_me", "redacted", "todo", "none", "null", "~", "your_", "example"]
            .iter()
            .any(|p| lower == *p || lower.starts_with(p));
    let flag = [
        "true", "false", "yes", "no", "on", "off", "|", ">", "|-", ">-",
    ]
    .contains(&lower.as_str());
    let file_like = [
        ".json",
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".crt",
        ".cer",
        ".jks",
        ".keystore",
        ".env",
        ".txt",
        ".yml",
        ".yaml",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext));
    let path = v.starts_with('/')
        || v.starts_with("./")
        || v.starts_with("~/")
        || v.starts_with('.')
        || (file_like && !v.contains("://"));
    let too_short = v.chars().count() < 3; // no real credential is this short
    if placeholder {
        Some("placeholder")
    } else if flag {
        Some("boolean or YAML marker")
    } else if path {
        Some("file path")
    } else if too_short {
        Some("under 3 characters")
    } else {
        None
    }
}

/// The value without its quotes, escaped quotes (`\"…\"` inside an `echo`) included.
fn unquote(value: &str) -> &str {
    value
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '\\'))
        .trim()
}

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

pub(crate) fn fingerprint(value: &str) -> u64 {
    RUN_KEY.hash_one(unquote(value))
}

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

/// Every literal credential in one CI file.
pub(crate) fn find_secrets(path: &str, content: &str) -> Vec<SecretHit> {
    let mut out: Vec<SecretHit> = Vec::new();
    for (i, raw) in content.lines().enumerate() {
        let trimmed = raw.trim_start();
        let commented = trimmed.starts_with('#');
        let line = trimmed.trim_start_matches('#').trim_start();
        let n = i + 1;
        let mut push = |key: &str, kind: SecretKind, value: &str| {
            if !out.iter().any(|h| h.line == n && h.key == key) {
                let (len, fingerprint, evidence) = (
                    unquote(value).chars().count(),
                    fingerprint(value),
                    evidence(key, value),
                );
                out.push(SecretHit {
                    path: path.to_string(),
                    line: n,
                    key: key.to_string(),
                    kind,
                    commented,
                    len,
                    fingerprint,
                    evidence,
                });
            }
        };
        for (what, m) in KNOWN
            .iter()
            .filter_map(|(what, re)| re.find(line).map(|m| (*what, m)))
        {
            let kind = if what.contains("access key id") {
                SecretKind::Identifier
            } else {
                SecretKind::KnownFormat(what)
            };
            push("-", kind, m.as_str());
        }
        for c in HEADER.captures_iter(line) {
            if !harmless(&c[2]) {
                push(&c[1], SecretKind::Header, &c[2]);
            }
        }
        for c in FLAG.captures_iter(line) {
            if !harmless(&c[2]) {
                push(&c[1], SecretKind::Flag, &c[2]);
            }
        }
        for c in URL_CRED.captures_iter(line) {
            if !harmless(&c[2]) {
                push("url", SecretKind::UrlCredential, &c[2]);
            }
        }
        for c in YAML_KV
            .captures_iter(line)
            .chain(SHELL_KV.captures_iter(line))
        {
            // A header written as `Authorization: …` is reported once, as a header.
            if secret_key(&c[1]) && !harmless(&c[2]) && !HEADER.is_match(line) {
                let kind = if service_database_key(&c[1]) {
                    SecretKind::ServiceDatabase
                } else if identifier_key(&c[1]) {
                    SecretKind::Identifier
                } else {
                    SecretKind::Assignment
                };
                push(&c[1], kind, &c[2]);
            }
        }
    }
    // The job's own connection to its service container (`DB_PASSWORD` equal to
    // `MYSQL_ROOT_PASSWORD` in the same file) is that throwaway password too.
    let service: Vec<u64> = out
        .iter()
        .filter(|h| h.kind == SecretKind::ServiceDatabase)
        .map(|h| h.fingerprint)
        .collect();
    for h in out
        .iter_mut()
        .filter(|h| h.kind == SecretKind::Assignment && service.contains(&h.fingerprint))
    {
        h.kind = SecretKind::ServiceDatabase;
    }
    // A bare credential on a line already reported under its key adds nothing.
    let keyed: Vec<usize> = out
        .iter()
        .filter(|h| h.key != "-")
        .map(|h| h.line)
        .collect();
    out.retain(|h| h.key != "-" || !keyed.contains(&h.line));
    out
}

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

/// Group hits by value within this run: live credentials first, then the most copied.
pub(crate) fn credentials<'a>(
    hits: impl IntoIterator<Item = (&'a str, &'a SecretHit)>,
) -> Vec<Credential> {
    let mut by_value: Vec<(u64, Credential)> = Vec::new();
    for (repo, h) in hits {
        let key = if h.key == "-" {
            h.kind.describe()
        } else {
            h.key.clone()
        };
        let i = match by_value.iter().position(|(f, _)| *f == h.fingerprint) {
            Some(i) => i,
            None => {
                by_value.push((
                    h.fingerprint,
                    Credential {
                        keys: Vec::new(),
                        places: Vec::new(),
                        live: false,
                        evidence: h.evidence,
                    },
                ));
                by_value.len() - 1
            }
        };
        let c = &mut by_value[i].1;
        if !c.keys.contains(&key) {
            c.keys.push(key);
        }
        c.places
            .push((repo.to_string(), h.path.clone(), h.line, h.commented));
        c.live |= h.high();
    }
    let mut out: Vec<Credential> = by_value
        .into_iter()
        .map(|(_, mut c)| {
            c.keys.sort();
            c.places.sort();
            c.places.dedup();
            c
        })
        .collect();
    out.sort_by(|a, b| {
        (!a.live, std::cmp::Reverse(a.places.len()), &a.places).cmp(&(
            !b.live,
            std::cmp::Reverse(b.places.len()),
            &b.places,
        ))
    });
    out
}

/// Local files a CI definition includes (`include: 'path'`, `- local: path`), so the
/// check follows the definition instead of stopping at the root file.
pub(crate) fn local_includes(content: &str) -> Vec<String> {
    static LOCAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)^\s*(?:-\s*)?(?:local:|include:)\s*["']?(/?[^\s"'*$]+\.ya?ml)["']?\s*$"#)
            .unwrap()
    });
    let mut out: Vec<String> = LOCAL
        .captures_iter(content)
        .map(|c| c[1].trim_start_matches('/').to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Credential-shaped test values are assembled at run time: a key-shaped
    // literal in the repository trips secret scanners and teaches the pattern.
    fn word(n: usize) -> String {
        "s3".repeat(n).chars().take(n).collect()
    }

    #[test]
    fn literal_assignments_are_found_references_are_not() {
        let pw = word(19);
        let ci = format!(
            "variables:\n  DEPLOY_PASSWORD: \"{pw}\"\n  STORE_TOKEN: $STORE_TOKEN\n  REGISTRY_USERNAME: deploy-bot\n\
             build:\n  cache:\n    key: deps-v1\n  script:\n    - export SIGNING_SECRET={pw}\n    - echo ${{API_KEY}}\n\
             # OLD_STORE_PASSWORD: {pw}\n"
        );
        let hits = find_secrets(".gitlab-ci.yml", &ci);
        let keys: Vec<(&str, usize, bool)> = hits
            .iter()
            .map(|h| (h.key.as_str(), h.line, h.commented))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("DEPLOY_PASSWORD", 2, false),
                ("SIGNING_SECRET", 9, false),
                ("OLD_STORE_PASSWORD", 11, true)
            ]
        );
        assert!(
            hits.iter().all(|h| h.len == 19),
            "length is reported, the value is not"
        );
        let debug = format!("{hits:?}");
        assert!(!debug.contains(&pw), "no value is kept anywhere in a hit");
    }

    #[test]
    fn secret_store_references_and_cut_placeholders_are_not_secrets() {
        for v in [
            "mailer_password:latest",
            "api-key:3",
            "projects/p1/secrets/db/versions/2",
            "arn:aws:secretsmanager:eu-west-1:1:secret:x",
            "vault:secret/data/ci#token",
            "op://ci/deploy/password",
            "<your",
        ] {
            assert!(harmless_reason(v).is_some(), "{v} is not a secret");
        }
        assert_eq!(
            harmless_reason("name:latest"),
            Some("reference to a secret store")
        );
        for v in [
            "ci-bot@example.com",
            "10.0.0.5:6379",
            "redis.internal.example.com",
            "https://hooks.example.com/status",
            "https://auth.example.com/oauth/token",
        ] {
            assert!(harmless_reason(v).is_some(), "{v} is an address");
        }
        let hook = format!("https://hooks.example.com/services/T0/B0/{}", word(24));
        let bot = format!("https://api.example.org/bot123456:{}/send", word(30));
        for v in [
            hook,
            bot,
            format!("https://ci:{}@git.example.com", word(12)),
            format!("https://x.example.com/a?token={}", word(12)),
        ] {
            assert!(
                harmless_reason(&v).is_none(),
                "{v}: a URL carrying a credential still counts"
            );
        }
        let real = word(16);
        for v in [
            format!("admin:{real}"),
            format!("perm:{real}"),
            real.clone(),
        ] {
            assert!(
                harmless_reason(&v).is_none(),
                "a credential must still count"
            );
        }
        let ci = "deploy:\n  script:\n    - gcloud run deploy app --set-secrets MAILER_PASSWORD=mailer_password:latest,MONITOR_API_KEY=monitor_api_key:latest\n";
        assert!(find_secrets(".gitlab-ci.yml", ci).is_empty());
    }

    #[test]
    fn build_secret_mounts_are_references() {
        let ci = "build:\n  script:\n    - docker buildx build --secret id=npm_token,env=NPM_TOKEN --secret id=cfg,src=/run/cfg -t app .\n";
        assert!(
            find_secrets(".gitlab-ci.yml", ci).is_empty(),
            "a mount names where the secret comes from"
        );
        assert_eq!(
            harmless_reason("id=registry_auth,env=CI_JOB_TOKEN"),
            Some("build secret mount (reads the value at build time)")
        );
        let real = format!("--secret {}", word(18));
        assert_eq!(
            find_secrets(".gitlab-ci.yml", &format!("  - tool push {real}\n")).len(),
            1,
            "a literal after --secret still counts"
        );
    }

    #[test]
    fn the_jobs_connection_to_its_service_database_is_not_a_live_secret() {
        let (test_pw, real_pw) = (word(9), "z8".repeat(8));
        let ci = format!(
            "test:\n  variables:\n    MYSQL_ROOT_PASSWORD: {test_pw}\n    DB_PASSWORD: {test_pw}\n    MAIL_PASSWORD: {real_pw}\n"
        );
        let hits = find_secrets(".gitlab-ci.yml", &ci);
        let got: Vec<(&str, bool)> = hits.iter().map(|h| (h.key.as_str(), h.high())).collect();
        assert_eq!(
            got,
            vec![
                ("MYSQL_ROOT_PASSWORD", false),
                ("DB_PASSWORD", false),
                ("MAIL_PASSWORD", true)
            ]
        );
    }

    #[test]
    fn the_value_says_whether_a_finding_is_real() {
        // Shapes assembled at run time: no credential-shaped literal in the tree.
        let quad = |s: &str| [s, s, s, s].join("-");
        assert_eq!(
            evidence("STORE_PASSWORD", &quad("abcd")),
            Evidence::Format("an Apple app-specific password")
        );
        assert_eq!(
            evidence("TRACKER_TOKEN", &format!("perm:{}", word(30))),
            Evidence::Format("a YouTrack permanent token")
        );
        let mixed: String = (0..30u32)
            .map(|i| char::from_digit((i * 7 + 3) % 36, 36).unwrap())
            .collect();
        assert_eq!(evidence("API_TOKEN", &mixed), Evidence::Random);
        assert_eq!(
            evidence("API_TOKEN", &"k3Q9zP".repeat(5)),
            Evidence::Unclear,
            "a repeated block is not random"
        );
        for v in [
            "2345678", "98765", "777", "zzzzzz", "welcome", "Guest", "4096",
        ] {
            assert_eq!(evidence("TOOL_PASSWORD", v), Evidence::Trivial, "{v}");
        }
        assert_eq!(
            evidence("DEPLOY_TOKEN", "deploy_token"),
            Evidence::Trivial,
            "named after its key"
        );
        assert_eq!(
            evidence("DB_PASSWORD", "Summer-River-42"),
            Evidence::Unclear
        );
        let ci = format!(
            "variables:\n  TOOL_PASSWORD: \"3456789\"\n  STORE_PASSWORD: '{}'\n",
            quad("wxyz")
        );
        let hits = find_secrets(".gitlab-ci.yml", &ci);
        let got: Vec<(&str, bool)> = hits.iter().map(|h| (h.key.as_str(), h.high())).collect();
        assert_eq!(
            got,
            vec![("TOOL_PASSWORD", false), ("STORE_PASSWORD", true)],
            "trivial is MEDIUM, a known format stays HIGH"
        );
    }

    #[test]
    fn an_access_key_id_is_listed_but_not_a_live_secret() {
        let (id, secret) = (format!("{}{}", "AKIA", "Q7".repeat(8)), word(40));
        let ci = format!(
            "variables:\n  S3_ACCESS_KEY: {}\n  S3_SECRET_KEY: {secret}\n  - echo {id}\n",
            "m1n10".repeat(4)
        );
        let hits = find_secrets(".gitlab-ci.yml", &ci);
        let got: Vec<(usize, SecretKind, bool)> =
            hits.iter().map(|h| (h.line, h.kind, h.high())).collect();
        assert_eq!(
            got,
            vec![
                (2, SecretKind::Identifier, false),
                (3, SecretKind::Assignment, true),
                (4, SecretKind::Identifier, false)
            ]
        );
        assert!(
            identifier_key("AWS_ACCESS_KEY_ID")
                && identifier_key("STRIPE_PUBLISHABLE_KEY")
                && identifier_key("OAUTH_CLIENT_ID")
        );
        assert!(
            !identifier_key("AWS_SECRET_ACCESS_KEY")
                && !identifier_key("DEPLOY_PRIVATE_KEY")
                && !identifier_key("API_KEY")
        );
    }

    #[test]
    fn one_value_copied_into_several_files_is_one_credential() {
        let (a, b) = (word(19), "q7".repeat(9));
        let one = find_secrets(
            ".gitlab-ci.yml",
            &format!("variables:\n  STORE_PASSWORD: {a}\n  WEBHOOK_TOKEN: {b}\n"),
        );
        let two = find_secrets(
            "ci/release.yml",
            &format!("  - export UPLOAD_PASSWORD={a}\n# STORE_PASSWORD: {a}\n"),
        );
        let creds = credentials(
            one.iter()
                .map(|h| ("acme/desktop", h))
                .chain(two.iter().map(|h| ("acme/netkit", h))),
        );
        assert_eq!(creds.len(), 2, "two distinct values");
        assert_eq!(creds[0].keys, vec!["STORE_PASSWORD", "UPLOAD_PASSWORD"]);
        assert_eq!(creds[0].places.len(), 3, "copied three times, rotated once");
        assert!(creds[0].live && creds[1].live);
        assert_eq!(creds[1].keys, vec!["WEBHOOK_TOKEN"]);
        assert!(
            !format!("{creds:?}").contains(&a),
            "grouping keeps no value either"
        );
    }

    #[test]
    fn headers_flags_urls_and_known_formats() {
        let tok = word(24);
        let ci = format!(
            "  - curl -H \"PRIVATE-TOKEN: {tok}\" https://gitlab.example.com/api/v4/projects\n\
             \x20 - curl -H \"Authorization: Bearer $CI_JOB_TOKEN\" https://example.com\n\
             \x20 - tool upload --password {tok} --user ci\n\
             \x20 - git clone https://ci:{tok}@git.example.com/g/p.git\n\
             \x20 - echo {}{}\n",
            "glpat-",
            word(20)
        );
        let hits = find_secrets("ci/deploy.yml", &ci);
        let got: Vec<(usize, SecretKind)> = hits.iter().map(|h| (h.line, h.kind)).collect();
        assert_eq!(
            got,
            vec![
                (1, SecretKind::Header),
                (3, SecretKind::Flag),
                (4, SecretKind::UrlCredential),
                (5, SecretKind::KnownFormat("a GitLab access token")),
            ],
            "Bearer $CI_JOB_TOKEN on line 2 is a reference, not a secret"
        );
    }

    #[test]
    fn placeholders_flags_and_paths_are_not_secrets() {
        let dollar = format!("  DEPLOY_PASSWORD: \"{}$9{}\"\n", word(4), word(4));
        assert_eq!(
            find_secrets(".gitlab-ci.yml", &dollar).len(),
            1,
            "a $ inside a literal is not a reference"
        );
        for v in [
            "\"\"",
            "'***'",
            "xxxx",
            "<your-token>",
            "changeme",
            "true",
            "/run/secrets/token",
            "|",
            "{{ .Token }}",
        ] {
            let hits = find_secrets(".gitlab-ci.yml", &format!("  DEPLOY_TOKEN: {v}\n"));
            assert!(hits.is_empty(), "{v} flagged");
        }
        assert!(
            !secret_key("SECRET_DETECTION_DISABLED")
                && !secret_key("TOKEN_TTL")
                && !secret_key("key")
        );
        assert!(secret_key("registry.password") && secret_key("SIGNING_PASSWORD"));
    }

    #[test]
    fn shapes_seen_in_real_pipelines_are_judged_right() {
        let tok = word(30);
        let ci = [
            r#"  - echo "CLOUD_SECRET_ACCESS_KEY=\"${CLOUD_KEY}\"" > .env"#.to_string(),
            r#"  - echo "Missing token: set it in the CI/CD settings?"; exit 1"#.to_string(),
            "  GOOGLE_APPLICATION_CREDENTIALS: .config/service_account.json".to_string(),
            format!("  MYSQL_ROOT_PASSWORD: {}", word(6)),
            format!(
                r#"  - upload -F token={tok} -F "mode=upload" https://api.example.com/v1/files"#
            ),
            "# secret: don't commit it".to_string(),
        ]
        .join("\n");
        let hits = find_secrets(".gitlab-ci.yml", &ci);
        let got: Vec<(usize, &str, SecretKind, bool)> = hits
            .iter()
            .map(|h| (h.line, h.key.as_str(), h.kind, h.high()))
            .collect();
        assert_eq!(
            got,
            vec![
                (4, "MYSQL_ROOT_PASSWORD", SecretKind::ServiceDatabase, false),
                (5, "token", SecretKind::Assignment, true)
            ],
            "an escaped reference, prose, a key-file path and a commented sentence are not secrets"
        );
    }

    #[test]
    fn ci_files_and_local_includes() {
        for p in [
            ".gitlab-ci.yml",
            "build.gitlab-ci.yml",
            ".gitlab/ci/release.yml",
            "ci/deploy.yaml",
            "pipelines/ci/x.yml",
        ] {
            assert!(is_ci_file(p), "{p}");
        }
        for p in [
            "docker-compose.yml",
            "config/app.yml",
            ".gitlab-ci.yml.bak",
            "ci/notes.md",
        ] {
            assert!(!is_ci_file(p), "{p}");
        }
        let root = "include:\n  - local: '/ci/build.yml'\n  - local: ci/release.yml\n  - project: other/p\n    file: x.yml\n";
        assert_eq!(local_includes(root), vec!["ci/build.yml", "ci/release.yml"]);
        assert_eq!(
            local_includes("include: '.gitlab/ci/all.yml'\n"),
            vec![".gitlab/ci/all.yml"]
        );
    }

    #[test]
    fn noise_is_skipped_with_a_reason_and_real_values_are_not() {
        let ci = [
            "  MYSQL_ROOT_PASSWORD: zzzzzzzz".to_string(),
            format!("  POSTGRES_PASSWORD: {}", word(24)),
            format!("  STORE_ACCESS_KEY: {}", word(20)),
            format!("  DEPLOY_TOKEN: {}", word(30)),
        ]
        .join("\n");
        let why: Vec<(usize, Option<&str>)> = find_secrets(".gitlab-ci.yml", &ci)
            .iter()
            .map(|h| (h.line, h.not_reported()))
            .collect();
        assert_eq!(
            why,
            vec![
                (1, Some("trivial password of a test service container")),
                (2, None), // a service password that is not trivial may be reused elsewhere
                (3, Some("names a key, signs nothing")),
                (4, None),
            ]
        );
    }

    #[test]
    fn front_end_build_variables_are_public_unless_named_secret() {
        for k in [
            "NUXT_PUBLIC_TRACKING_DSN",
            "VITE_PAYMENT_CLIENT_TOKEN",
            "NEXT_PUBLIC_API_KEY",
            "REACT_APP_MAPS_KEY",
        ] {
            assert!(browser_public_key(k), "{k}");
            assert!(!secret_key(k), "{k}");
        }
        for k in [
            "NUXT_PUBLIC_API_SECRET",
            "VITE_ADMIN_PASSWORD",
            "NEXT_PUBLIC_PRIVATE_KEY",
            "BUILD_AUTH_TOKEN",
            "APP_PUBLIC_TOKEN",
        ] {
            assert!(!browser_public_key(k), "{k}");
        }
    }
}
