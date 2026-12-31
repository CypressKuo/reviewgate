use crate::config::AdaptersConfig;
use crate::report::CheckResult;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

const SKIP_DIRS: &[&str] = &[
    ".git",
    ".reviewgate",
    "node_modules",
    "Pods",
    "DerivedData",
    "target",
    "build",
    ".build",
    ".gradle",
    "dist",
    "venv",
    ".venv",
    "__pycache__",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EcosystemAdapter {
    pub name: String,
    pub marker: String,
    pub recommended_lint: String,
    pub recommended_test: String,
    pub recommended_mutation: String,
    pub run_lint_cmd: Vec<String>,
}

pub fn detect_adapters(
    repo_root: &Path,
    cfg: &AdaptersConfig,
    base_ref: &str,
) -> Vec<EcosystemAdapter> {
    let mut dirs = vec![(String::new(), repo_root.to_path_buf())];
    collect_subdirs(repo_root, "", 2, &mut dirs);

    let mut adapters = Vec::new();
    let mut found_ios = false;
    let mut found_android = false;
    let mut found_ts = false;
    let mut found_py = false;
    let mut found_rust = false;

    for (rel_dir, abs_dir) in &dirs {
        let fmt_marker = |name: &str| {
            if rel_dir.is_empty() {
                name.to_string()
            } else {
                format!("{rel_dir}/{name}")
            }
        };

        if cfg.ios
            && !found_ios
            && let Some(marker_name) = find_ios_marker(abs_dir)
        {
            found_ios = true;
            adapters.push(EcosystemAdapter {
                name: "ios-swift".to_string(),
                marker: fmt_marker(&marker_name),
                recommended_lint: "swiftlint lint --strict".to_string(),
                recommended_test: "swift test (or xcodebuild test)".to_string(),
                recommended_mutation: format!("xcmutate --since {base_ref}"),
                run_lint_cmd: vec!["swiftlint".into(), "lint".into(), "--quiet".into()],
            });
        }

        if cfg.android
            && !found_android
            && let Some(marker_name) = find_first_existing(
                abs_dir,
                &["settings.gradle.kts", "build.gradle.kts", "build.gradle"],
            )
        {
            found_android = true;
            adapters.push(EcosystemAdapter {
                name: "android-kotlin".to_string(),
                marker: fmt_marker(&marker_name),
                recommended_lint: "./gradlew ktlintCheck detekt".to_string(),
                recommended_test: "./gradlew testDebugUnitTest".to_string(),
                recommended_mutation: "Mutflow (K2 plugin) or ./gradlew pitest".to_string(),
                run_lint_cmd: vec!["./gradlew".into(), "ktlintCheck".into()],
            });
        }

        if cfg.typescript && !found_ts && abs_dir.join("package.json").exists() {
            found_ts = true;
            adapters.push(EcosystemAdapter {
                name: "typescript-js".to_string(),
                marker: fmt_marker("package.json"),
                recommended_lint: "npx eslint . && npx tsc --noEmit".to_string(),
                recommended_test: "npm test".to_string(),
                recommended_mutation: "npx stryker run --incremental".to_string(),
                run_lint_cmd: vec!["npx".into(), "tsc".into(), "--noEmit".into()],
            });
        }

        if cfg.python
            && !found_py
            && let Some(marker_name) = find_first_existing(abs_dir, &["pyproject.toml", "setup.py"])
        {
            found_py = true;
            adapters.push(EcosystemAdapter {
                name: "python".to_string(),
                marker: fmt_marker(&marker_name),
                recommended_lint: "ruff check . && mypy .".to_string(),
                recommended_test: "pytest".to_string(),
                recommended_mutation: "mutmut run".to_string(),
                run_lint_cmd: vec!["ruff".into(), "check".into(), ".".into()],
            });
        }

        if cfg.rust && !found_rust && abs_dir.join("Cargo.toml").exists() {
            found_rust = true;
            adapters.push(EcosystemAdapter {
                name: "rust".to_string(),
                marker: fmt_marker("Cargo.toml"),
                recommended_lint: "cargo clippy --all-targets -- -D warnings".to_string(),
                recommended_test: "cargo test".to_string(),
                recommended_mutation: format!("cargo mutants --in-diff <(git diff {base_ref})"),
                run_lint_cmd: vec![
                    "cargo".into(),
                    "clippy".into(),
                    "--all-targets".into(),
                    "--".into(),
                    "-D".into(),
                    "warnings".into(),
                ],
            });
        }
    }

    adapters
}

pub fn run_adapter_lints(repo_root: &Path, adapters: &[EcosystemAdapter]) -> Vec<CheckResult> {
    let mut results = Vec::new();
    for adapter in adapters {
        let Some((program, args)) = adapter.run_lint_cmd.split_first() else {
            continue;
        };
        let work_dir = Path::new(&adapter.marker)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| repo_root.join(p))
            .unwrap_or_else(|| repo_root.to_path_buf());
        let command_label = adapter.run_lint_cmd.join(" ");
        match Command::new(program)
            .args(args)
            .current_dir(&work_dir)
            .output()
        {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let combined = format!("{stdout}{stderr}");
                let tail: String = combined
                    .lines()
                    .rev()
                    .take(12)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                results.push(CheckResult {
                    adapter: adapter.name.clone(),
                    command: command_label,
                    passed: out.status.success(),
                    skipped: false,
                    exit_code: out.status.code(),
                    output_tail: tail,
                });
            }
            Err(err) => {
                results.push(CheckResult {
                    adapter: adapter.name.clone(),
                    command: command_label,
                    passed: false,
                    skipped: true,
                    exit_code: None,
                    output_tail: format!("skipped (tool unavailable): {err}"),
                });
            }
        }
    }
    results
}

fn collect_subdirs(
    dir: &Path,
    rel_prefix: &str,
    remaining_depth: usize,
    out: &mut Vec<(String, PathBuf)>,
) {
    if remaining_depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_dir() {
                return None;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if SKIP_DIRS.contains(&name.as_str())
                || name.ends_with(".xcodeproj")
                || name.ends_with(".xcworkspace")
            {
                return None;
            }
            let rel = if rel_prefix.is_empty() {
                name
            } else {
                format!("{rel_prefix}/{name}")
            };
            Some((rel, path))
        })
        .collect();
    subdirs.sort_by(|a, b| a.0.cmp(&b.0));

    let next_level = subdirs.clone();
    out.extend(subdirs);
    for (rel, path) in next_level {
        collect_subdirs(&path, &rel, remaining_depth - 1, out);
    }
}

fn find_first_existing(dir: &Path, candidates: &[&str]) -> Option<String> {
    for c in candidates {
        if dir.join(c).exists() {
            return Some((*c).to_string());
        }
    }
    None
}

fn find_ios_marker(dir: &Path) -> Option<String> {
    if dir.join("Package.swift").exists() {
        return Some("Package.swift".to_string());
    }
    let mut entries: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    entries
        .into_iter()
        .find(|name| name.ends_with(".xcworkspace") || name.ends_with(".xcodeproj"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_nested_monorepo_ecosystems() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        std::fs::create_dir_all(tmp.path().join("ios/App.xcodeproj"))?;
        std::fs::create_dir_all(tmp.path().join("android/app"))?;
        std::fs::write(tmp.path().join("android/settings.gradle.kts"), "")?;
        std::fs::write(tmp.path().join("android/app/build.gradle.kts"), "")?;
        std::fs::create_dir_all(tmp.path().join("firebase/functions"))?;
        std::fs::write(tmp.path().join("firebase/functions/package.json"), "{}")?;

        let adapters = detect_adapters(tmp.path(), &AdaptersConfig::default(), "origin/main");
        let markers: Vec<&str> = adapters.iter().map(|a| a.marker.as_str()).collect();
        assert_eq!(
            markers,
            vec![
                "android/settings.gradle.kts",
                "ios/App.xcodeproj",
                "firebase/functions/package.json",
            ]
        );
        Ok(())
    }
}
