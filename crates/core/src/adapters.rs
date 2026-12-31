use crate::config::AdaptersConfig;
use crate::report::CheckResult;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EcosystemAdapter {
    pub name: String,
    pub marker: String,
    pub recommended_lint: String,
    pub recommended_test: String,
    pub recommended_mutation: String,
    pub run_lint_cmd: Vec<String>,
}

pub fn detect_adapters(repo_root: &Path, cfg: &AdaptersConfig, base_ref: &str) -> Vec<EcosystemAdapter> {
    let mut adapters = Vec::new();

    if cfg.ios {
        if let Some(marker) = find_ios_marker(repo_root) {
            adapters.push(EcosystemAdapter {
                name: "ios-swift".to_string(),
                marker,
                recommended_lint: "swiftlint lint --strict".to_string(),
                recommended_test: "swift test (or xcodebuild test)".to_string(),
                recommended_mutation: format!("xcmutate --since {base_ref}"),
                run_lint_cmd: vec!["swiftlint".into(), "lint".into(), "--quiet".into()],
            });
        }
    }

    if cfg.android {
        if let Some(marker) = find_first_existing(
            repo_root,
            &["settings.gradle.kts", "build.gradle.kts", "build.gradle"],
        ) {
            adapters.push(EcosystemAdapter {
                name: "android-kotlin".to_string(),
                marker,
                recommended_lint: "./gradlew ktlintCheck detekt".to_string(),
                recommended_test: "./gradlew testDebugUnitTest".to_string(),
                recommended_mutation: "Mutflow (K2 plugin) or ./gradlew pitest".to_string(),
                run_lint_cmd: vec!["./gradlew".into(), "ktlintCheck".into()],
            });
        }
    }

    if cfg.typescript && repo_root.join("package.json").exists() {
        adapters.push(EcosystemAdapter {
            name: "typescript-js".to_string(),
            marker: "package.json".to_string(),
            recommended_lint: "npx eslint . && npx tsc --noEmit".to_string(),
            recommended_test: "npm test".to_string(),
            recommended_mutation: "npx stryker run --incremental".to_string(),
            run_lint_cmd: vec!["npx".into(), "tsc".into(), "--noEmit".into()],
        });
    }

    if cfg.python {
        if let Some(marker) = find_first_existing(repo_root, &["pyproject.toml", "setup.py"]) {
            adapters.push(EcosystemAdapter {
                name: "python".to_string(),
                marker,
                recommended_lint: "ruff check . && mypy .".to_string(),
                recommended_test: "pytest".to_string(),
                recommended_mutation: "mutmut run".to_string(),
                run_lint_cmd: vec!["ruff".into(), "check".into(), ".".into()],
            });
        }
    }

    if cfg.rust && repo_root.join("Cargo.toml").exists() {
        adapters.push(EcosystemAdapter {
            name: "rust".to_string(),
            marker: "Cargo.toml".to_string(),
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

    adapters
}

pub fn run_adapter_lints(repo_root: &Path, adapters: &[EcosystemAdapter]) -> Vec<CheckResult> {
    let mut results = Vec::new();
    for adapter in adapters {
        let Some((program, args)) = adapter.run_lint_cmd.split_first() else {
            continue;
        };
        let command_label = adapter.run_lint_cmd.join(" ");
        match Command::new(program).args(args).current_dir(repo_root).output() {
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

fn find_first_existing(repo_root: &Path, candidates: &[&str]) -> Option<String> {
    for c in candidates {
        if repo_root.join(c).exists() {
            return Some((*c).to_string());
        }
    }
    None
}

fn find_ios_marker(repo_root: &Path) -> Option<String> {
    if repo_root.join("Package.swift").exists() {
        return Some("Package.swift".to_string());
    }
    let entries = std::fs::read_dir(repo_root).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".xcworkspace") || name.ends_with(".xcodeproj") {
            return Some(name);
        }
    }
    None
}
