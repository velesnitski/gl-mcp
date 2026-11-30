//! ci_exposure: pure logic (split from one file for size, ADR 085).

#[allow(unused_imports)]
use super::*;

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

/// Initialisation variables of the official database images: they set the password
/// of the service container the job starts, not of a real database.
pub(super) fn service_database_key(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    ["MYSQL_", "MARIADB_", "POSTGRES_", "MONGO_INITDB_"]
        .iter()
        .any(|p| k.starts_with(p))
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

pub(super) fn address(v: &str) -> bool {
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
pub(super) fn unquote(value: &str) -> &str {
    value
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '\\'))
        .trim()
}

pub(crate) fn fingerprint(value: &str) -> u64 {
    RUN_KEY.hash_one(unquote(value))
}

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
