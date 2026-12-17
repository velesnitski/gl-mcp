//! Build scripts that declare dependencies without a lockfile (ADR 092).

use super::*;

/// Configurations whose dependencies ship in or build the app.
const GRADLE_CONFIGS: [&str; 12] = [
    "implementation",
    "api",
    "compileOnly",
    "runtimeOnly",
    "compile",
    "kapt",
    "ksp",
    "annotationProcessor",
    "classpath",
    "debugImplementation",
    "releaseImplementation",
    "coreLibraryDesugaring",
];

/// Literal `group:artifact:version` coordinates in a `build.gradle(.kts)`, as in
/// `implementation("g:a:1.2.3")` or `implementation 'g:a:1.2.3'`. Test
/// configurations are dev-only. Versions from variables (`$x`), ranges and dynamic
/// versions cannot be matched and are counted as unversioned; catalog references
/// (`libs.x`) are covered by the catalog itself.
pub(super) fn gradle_build(text: &str, p: &mut Parsed) {
    for line in text.lines() {
        let t = line.trim();
        let config: String = t
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let test = config.starts_with("test") || config.starts_with("androidTest");
        let base = config
            .trim_start_matches("androidTest")
            .trim_start_matches("test");
        let known = GRADLE_CONFIGS
            .iter()
            .any(|c| c.eq_ignore_ascii_case(base) || config == *c);
        if !known {
            continue;
        }
        let rest = &t[config.len()..];
        let Some(coord) = rest.split(['"', '\'']).nth(1) else {
            continue;
        };
        let parts: Vec<&str> = coord.split(':').collect();
        let [group, artifact, version, ..] = parts.as_slice() else {
            continue;
        };
        let version = version.split('@').next().unwrap_or("");
        if group.is_empty() || artifact.is_empty() {
            continue;
        }
        if version.is_empty() || version.contains(['$', '+', '[', '(', ',']) {
            p.unversioned += 1;
            continue;
        }
        p.push_dev(
            Ecosystem::Maven,
            &format!("{group}:{artifact}"),
            version,
            test,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_literal_gradle_coordinates() {
        let text = r#"
plugins { id 'com.android.application' version '8.0.0' }
dependencies {
    implementation 'com.example:core:1.2.3'
    implementation("com.example:ui:2.0.0@aar")
    api "com.example:net:$netVersion"
    testImplementation 'com.example:mock:4.5'
    androidTestImplementation("com.example:espresso:3.1")
    implementation libs.example.catalog
    implementation project(':module')
    classpath "com.example:gradle:7.+"
    // implementation 'com.example:commented:1.0'
}
"#;
        let mut p = Parsed::default();
        gradle_build(text, &mut p);
        let got: Vec<(String, String, bool)> = p
            .deps
            .iter()
            .zip(&p.dev)
            .map(|(d, dev)| (d.name.clone(), d.version.clone(), *dev))
            .collect();
        assert_eq!(
            got,
            vec![
                ("com.example:core".into(), "1.2.3".into(), false),
                ("com.example:ui".into(), "2.0.0".into(), false),
                ("com.example:mock".into(), "4.5".into(), true),
                ("com.example:espresso".into(), "3.1".into(), true),
            ]
        );
        assert_eq!(p.unversioned, 2, "variable and dynamic versions");
        assert!(p.deps.iter().all(|d| d.ecosystem == Ecosystem::Maven));
    }

    #[test]
    fn uv_lock_keeps_registry_packages_only() {
        let text = r#"
[[package]]
name = "sample-app"
version = "0.1.0"
source = { virtual = "." }

[[package]]
name = "requests"
version = "2.31.0"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "internal-lib"
version = "1.0.0"
source = { git = "https://git.example.org/x/internal-lib.git" }
"#;
        let p = parse_lockfile(LockKind::UvLock, text, "git.example.org");
        let names: Vec<&str> = p.deps.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["requests"]);
        assert_eq!(p.internal_skipped, 2);
        assert_eq!(lockfile_kind("svc/uv.lock"), Some(LockKind::UvLock));
        assert_eq!(
            lockfile_kind("app/build.gradle.kts"),
            Some(LockKind::GradleBuild)
        );
        assert_eq!(lockfile_kind("tools/fixtures/app/build.gradle"), None);
    }

    #[test]
    fn build_scripts_sort_after_lockfiles() {
        let paths = vec![
            "build.gradle".to_string(),
            "app/build.gradle".to_string(),
            "gradle/libs.versions.toml".to_string(),
        ];
        let kinds: Vec<LockKind> = select_lockfiles(&paths)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
        assert_eq!(
            kinds,
            vec![
                LockKind::GradleCatalog,
                LockKind::GradleBuild,
                LockKind::GradleBuild
            ]
        );
    }
}
