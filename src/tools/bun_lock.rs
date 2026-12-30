//! Bun's text lockfile, `bun.lock` (ADR 098): JSON with trailing commas.
//!
//! `workspaces` lists every project of the repository with what it declares;
//! `packages` maps an install path (`name`, or `parent/name` for a nested
//! version) to an array whose first item is `name@version` and, for a registry
//! package, whose second is the registry ("" is the public one).

use serde_json::Value;

use super::npm_roles::Graph;

const RUNS: [&str; 3] = ["dependencies", "optionalDependencies", "peerDependencies"];

/// One entry of `packages`.
pub(crate) struct BunPackage<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub registry: &'a str,
}

/// The lockfile as JSON: trailing commas and comments dropped outside strings.
pub(crate) fn parse(text: &str) -> Option<Value> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut comma = false; // a comma that waits for what follows it
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c == '/' && chars.peek() == Some(&'/') {
            chars.by_ref().find(|c| *c == '\n');
            continue;
        }
        if std::mem::take(&mut comma) && c != '}' && c != ']' {
            out.push(',');
        }
        match c {
            ',' => comma = true,
            '"' => {
                out.push(c);
                while let Some(s) = chars.next() {
                    out.push(s);
                    match s {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            _ => out.push(c),
        }
    }
    serde_json::from_str(&out).ok()
}

/// `name@version` with the name's own leading '@' kept.
fn split_id(id: &str) -> Option<(&str, &str)> {
    let at = id.get(1..)?.find('@')? + 1;
    Some((&id[..at], &id[at + 1..]))
}

/// Every resolved package, workspaces and git checkouts included.
pub(crate) fn packages(doc: &Value) -> impl Iterator<Item = BunPackage<'_>> {
    doc["packages"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
        .filter_map(|entry| {
            let (name, version) = split_id(entry[0].as_str()?)?;
            Some(BunPackage {
                name,
                version,
                registry: entry[1].as_str().unwrap_or(""),
            })
        })
}

/// The dependency graph by package name. A workspace is a root of its own, so
/// what it declares for development stays development.
pub(crate) fn graph(doc: &Value) -> Graph {
    let mut g = Graph::default();
    let keys = |v: &Value| -> Vec<String> {
        v.as_object()
            .into_iter()
            .flat_map(|o| o.keys().cloned())
            .collect()
    };
    for project in doc["workspaces"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
    {
        for kind in RUNS {
            g.roots.runtime.extend(keys(&project[kind]));
        }
        g.roots.dev.extend(keys(&project["devDependencies"]));
    }
    for (path, entry) in doc["packages"].as_object().into_iter().flatten() {
        let Some((name, _)) = entry[0].as_str().and_then(split_id) else {
            continue;
        };
        // The details are the entry's only object, at an index that depends on
        // where the package comes from.
        let info = entry
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v.is_object());
        let edges = g.edges.entry(name.to_string()).or_default();
        for kind in RUNS {
            edges.extend(info.into_iter().flat_map(|i| keys(&i[kind])));
        }
        // An alias (`"old": "npm:new@1"`) is declared under the name in its path.
        let declared = alias(path);
        if declared != name {
            g.edges
                .entry(declared.to_string())
                .or_default()
                .insert(name.to_string());
        }
    }
    g
}

/// The last package name of an install path (`a/@s/b` is `@s/b`).
fn alias(path: &str) -> &str {
    let mut cuts = path.rmatch_indices('/').map(|(i, _)| i);
    let Some(last) = cuts.next() else {
        return path;
    };
    let scope = cuts.next().map_or(0, |i| i + 1);
    if path[scope..].starts_with('@') {
        &path[scope..]
    } else {
        &path[last + 1..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::npm_roles::{Role, classify};

    const LOCK: &str = r#"{
  "lockfileVersion": 1, // text format
  "workspaces": {
    "": {
      "name": "app",
      "dependencies": { "left": "^1.0.0", "old": "npm:renamed@2", "@app/lib": "workspace:*", },
      "devDependencies": { "tester": "^3.0.0", },
    },
    "lib": { "name": "@app/lib", "dependencies": { "@scope/used": "1.0.0", }, },
  },
  "packages": {
    "@app/lib": ["@app/lib@workspace:lib"],
    "@scope/used": ["@scope/used@1.0.0", "", {}, "sha512-a,]"],
    "forked": ["forked@github:acme/forked#abc123", {}, "acme-forked-abc123"],
    "left": ["left@1.2.0", "", { "dependencies": { "deep": "^1", }, }, "sha512-b"],
    "deep": ["deep@1.5.0", "", {}, "sha512-c"],
    "old": ["renamed@2.1.0", "", { "dependencies": { "under": "1" } }, "sha512-d"],
    "under": ["under@1.0.0", "", {}, "sha512-e"],
    "private": ["private@4.0.0", "https://git.example.org/npm/", {}, "sha512-f"],
    "tester": ["tester@3.0.0", "", { "dependencies": { "deep": "^0.9" } }, "sha512-g"],
    "tester/deep": ["deep@0.9.0", "", {}, "sha512-h"],
    "tester/only": ["only@1.0.0-rc.1", "", {}, "sha512-i"],
  },
}
"#;

    #[test]
    fn trailing_commas_and_comments_go_but_strings_stay() {
        let doc = parse(LOCK).expect("valid");
        assert_eq!(doc["packages"]["@scope/used"][3], "sha512-a,]");
        assert_eq!(parse(r#"{"a": "x // \" ,}",}"#).unwrap()["a"], "x // \" ,}");
        assert!(parse("not json").is_none());
    }

    #[test]
    fn every_package_is_read_with_nested_versions_and_real_names() {
        let doc = parse(LOCK).unwrap();
        let ids: Vec<String> = packages(&doc)
            .map(|p| format!("{} {}", p.name, p.version))
            .collect();
        for want in [
            "deep 1.5.0",
            "deep 0.9.0",
            "renamed 2.1.0",
            "@app/lib workspace:lib",
        ] {
            assert!(ids.iter().any(|i| i == want), "{want} missing in {ids:?}");
        }
    }

    #[test]
    fn roles_follow_workspaces_and_aliases() {
        let roles = classify(&graph(&parse(LOCK).unwrap()), None).unwrap();
        for name in ["left", "deep", "renamed", "under", "@scope/used"] {
            assert_eq!(roles[name], Role::Runtime, "{name}");
        }
        assert_eq!(roles["tester"], Role::Dev);
    }

    #[test]
    fn alias_is_the_last_name_of_a_path() {
        assert_eq!(alias("a"), "a");
        assert_eq!(alias("@s/b"), "@s/b");
        assert_eq!(alias("a/b"), "b");
        assert_eq!(alias("@s/a/@t/b"), "@t/b");
    }
}
