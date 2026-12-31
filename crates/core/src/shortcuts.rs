use crate::config::ShortcutsConfig;
use crate::diff::FileDiff;
use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ShortcutError {
    #[error("invalid ignore_paths glob '{pattern}': {source}")]
    InvalidGlob {
        pattern: String,
        source: globset::Error,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub rule_id: String,
    pub severity: Severity,
    pub path: String,
    pub line: usize,
    pub snippet: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Swift,
    Kotlin,
    TypeScript,
    Python,
    Rust,
    Other,
}

pub fn detect_language(path: &str) -> Language {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".swift") {
        Language::Swift
    } else if lower.ends_with(".kt") || lower.ends_with(".kts") {
        Language::Kotlin
    } else if lower.ends_with(".ts")
        || lower.ends_with(".tsx")
        || lower.ends_with(".js")
        || lower.ends_with(".jsx")
        || lower.ends_with(".mjs")
        || lower.ends_with(".cjs")
    {
        Language::TypeScript
    } else if lower.ends_with(".py") {
        Language::Python
    } else if lower.ends_with(".rs") {
        Language::Rust
    } else {
        Language::Other
    }
}

pub fn is_allowed_with_reason(lang: Language, rule_id: &str, current: &str, prev: Option<&str>) -> bool {
    let check_line = |line: &str| {
        let Some(idx) = line.find("reviewgate:allow ") else {
            return false;
        };
        let rest = line[idx + "reviewgate:allow ".len()..].trim();
        let Some((allowed_rule, reason_part)) = rest.split_once("--") else {
            return false;
        };
        allowed_rule.trim() == rule_id && !reason_part.trim().is_empty()
    };

    if check_line(current) {
        return true;
    }

    // Only let a preceding line suppress the next line when it is a standalone comment.
    prev.is_some_and(|p| is_comment(lang, p.trim()) && check_line(p))
}

pub fn scan_shortcuts(
    files: &[FileDiff],
    cfg: &ShortcutsConfig,
) -> Result<Vec<Finding>, ShortcutError> {
    if !cfg.enabled {
        return Ok(Vec::new());
    }

    let mut builder = GlobSetBuilder::new();
    for pattern in &cfg.ignore_paths {
        let glob = Glob::new(pattern).map_err(|source| ShortcutError::InvalidGlob {
            pattern: pattern.clone(),
            source,
        })?;
        builder.add(glob);
    }
    let ignore_set: GlobSet = builder.build().map_err(|source| ShortcutError::InvalidGlob {
        pattern: "<combined>".to_string(),
        source,
    })?;

    let mut findings = Vec::new();

    for file in files {
        if ignore_set.is_match(&file.path) {
            continue;
        }
        let lang = detect_language(&file.path);
        if lang == Language::Other {
            continue;
        }

        let is_ignored = |rule: &str| cfg.ignore_rules.iter().any(|r| r == rule);

        for (idx, added) in file.added_lines.iter().enumerate() {
            let line = added.content.as_str();
            let trimmed = line.trim();
            let prev = idx
                .checked_sub(1)
                .and_then(|i| file.added_lines.get(i))
                .map(|a| a.content.as_str());

            let mut push = |rule_id: &str, severity: Severity, message: &str| {
                if is_ignored(rule_id) || is_allowed_with_reason(lang, rule_id, line, prev) {
                    return;
                }
                findings.push(Finding {
                    rule_id: rule_id.to_string(),
                    severity,
                    path: file.path.clone(),
                    line: added.line,
                    snippet: trimmed.chars().take(120).collect(),
                    message: message.to_string(),
                });
            };

            // 1. Skipped / disabled tests
            if is_skipped_test(lang, trimmed) {
                push(
                    "test/skipped",
                    Severity::Error,
                    "Skipped or ignored test added in diff",
                );
            }

            // 2. Linter / compiler suppressions
            if is_lint_suppression(lang, trimmed) {
                push(
                    "lint/suppression",
                    Severity::Warning,
                    "Lint or compiler warning suppression added",
                );
            }

            // 3. Type escape hatches
            if is_type_escape(lang, trimmed) {
                push(
                    "type/escape-hatch",
                    Severity::Warning,
                    "Unsafe type cast or escape hatch added",
                );
            }

            // 4. Swallowed errors (single line or consecutive catch/except + pass)
            if is_swallowed_error(lang, trimmed, prev) {
                push(
                    "err/swallowed",
                    Severity::Error,
                    "Error appears swallowed or ignored silently",
                );
            }

            // 5. Unimplemented stubs
            if is_stub_added(lang, trimmed) {
                push(
                    "stub/unimplemented",
                    Severity::Warning,
                    "Unimplemented stub or fatalError placeholder added",
                );
            }
        }
    }

    Ok(findings)
}

fn is_skipped_test(lang: Language, t: &str) -> bool {
    match lang {
        Language::Swift => t.contains("XCTSkip(") || t.contains(".disabled("),
        Language::Kotlin => t.contains("@Ignore") || t.contains("@Disabled"),
        Language::TypeScript => {
            t.contains("it.skip(")
                || t.contains("test.skip(")
                || t.contains("describe.skip(")
                || t.starts_with("xit(")
                || t.starts_with("xtest(")
                || t.starts_with("xdescribe(")
        }
        Language::Python => {
            t.contains("@pytest.mark.skip")
                || t.contains("@unittest.skip")
                || t.contains("pytest.skip(")
        }
        Language::Rust => t.contains("#[ignore"),
        Language::Other => false,
    }
}

fn is_lint_suppression(lang: Language, t: &str) -> bool {
    match lang {
        Language::Swift => t.contains("swiftlint:disable"),
        Language::Kotlin => t.contains("@Suppress(") || t.contains("@file:Suppress("),
        Language::TypeScript => {
            t.contains("@ts-ignore")
                || t.contains("@ts-nocheck")
                || t.contains("eslint-disable")
                || t.contains("biome-ignore")
        }
        Language::Python => t.contains("# noqa") || t.contains("# type: ignore"),
        Language::Rust => t.contains("#[allow(") || t.contains("#![allow("),
        Language::Other => false,
    }
}

fn is_type_escape(lang: Language, t: &str) -> bool {
    if is_comment(lang, t) {
        return false;
    }
    match lang {
        Language::Swift => t.contains(" as! ") || t.contains("try! "),
        Language::Kotlin => t.contains("!!"),
        Language::TypeScript => t.contains(" as any") || t.contains(": any"),
        Language::Python | Language::Rust | Language::Other => false,
    }
}

fn is_swallowed_error(lang: Language, t: &str, prev: Option<&str>) -> bool {
    if is_comment(lang, t) {
        return false;
    }
    match lang {
        Language::TypeScript | Language::Kotlin | Language::Swift => {
            let compact: String = t.chars().filter(|c| !c.is_whitespace()).collect();
            compact.contains("catch{}") || compact.contains("catch(e){}") || compact.contains("catch(_){}")
                || compact.contains("catch(err){}")
                || (compact.contains("catch(_:Exception){}") || compact.contains("catch(e:Exception){}"))
        }
        Language::Python => {
            if t == "pass" {
                if let Some(p) = prev {
                    let pt = p.trim();
                    return pt.starts_with("except") && pt.ends_with(':');
                }
            }
            false
        }
        Language::Rust => false,
        Language::Other => false,
    }
}

fn is_stub_added(lang: Language, t: &str) -> bool {
    if is_comment(lang, t) {
        return false;
    }
    match lang {
        Language::Swift => t.contains("fatalError("),
        Language::Kotlin => t.contains("TODO("),
        Language::TypeScript => t.contains("throw new Error(\"Not implemented") || t.contains("throw new Error('Not implemented"),
        Language::Python => t.contains("raise NotImplementedError"),
        Language::Rust => t.contains("todo!(") || t.contains("unimplemented!("),
        Language::Other => false,
    }
}

fn is_comment(lang: Language, t: &str) -> bool {
    match lang {
        Language::Python => t.starts_with('#'),
        Language::Swift | Language::Kotlin | Language::TypeScript | Language::Rust => {
            t.starts_with("//") || t.starts_with("/*") || t.starts_with('*')
        }
        Language::Other => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{AddedLine, FileStatus};

    fn make_diff(path: &str, lines: &[&str]) -> FileDiff {
        FileDiff {
            path: path.to_string(),
            old_path: None,
            status: FileStatus::Modified,
            added_count: lines.len(),
            removed_count: 0,
            added_lines: lines
                .iter()
                .enumerate()
                .map(|(i, c)| AddedLine {
                    line: i + 1,
                    content: (*c).to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn detects_shortcuts_across_all_target_languages() -> Result<(), ShortcutError> {
        let diffs = vec![
            make_diff(
                "ios/App/Auth.swift",
                &[
                    "let token = raw as! String",
                    "XCTSkip(\"flaky\")",
                    "fatalError(\"todo\")",
                ],
            ),
            make_diff(
                "android/app/Login.kt",
                &[
                    "@Ignore",
                    "@Suppress(\"UNCHECKED_CAST\")",
                    "val name = user!!.name",
                    "TODO(\"finish\")",
                ],
            ),
            make_diff(
                "web/src/pay.ts",
                &[
                    "// @ts-ignore",
                    "const x = payload as any;",
                    "try { run(); } catch (e) {}",
                    "it.skip('works', () => {})",
                ],
            ),
            make_diff(
                "api/service.py",
                &[
                    "@pytest.mark.skip",
                    "except Exception:",
                    "    pass",
                    "raise NotImplementedError",
                ],
            ),
            make_diff(
                "crates/core/src/lib.rs",
                &["#[ignore]", "#[allow(dead_code)]", "todo!()"],
            ),
        ];

        let findings = scan_shortcuts(&diffs, &ShortcutsConfig::default())?;
        assert!(findings.iter().any(|f| f.path.ends_with("Auth.swift") && f.rule_id == "type/escape-hatch"));
        assert!(findings.iter().any(|f| f.path.ends_with("Auth.swift") && f.rule_id == "test/skipped"));
        assert!(findings.iter().any(|f| f.path.ends_with("Auth.swift") && f.rule_id == "stub/unimplemented"));
        assert!(findings.iter().any(|f| f.path.ends_with("Login.kt") && f.rule_id == "lint/suppression"));
        assert!(findings.iter().any(|f| f.path.ends_with("pay.ts") && f.rule_id == "err/swallowed"));
        assert!(findings.iter().any(|f| f.path.ends_with("service.py") && f.rule_id == "err/swallowed"));
        assert!(findings.iter().any(|f| f.path.ends_with("lib.rs") && f.rule_id == "stub/unimplemented"));
        assert_eq!(findings.len(), 17);
        Ok(())
    }

    #[test]
    fn honors_inline_allow_only_when_reason_is_present() -> Result<(), ShortcutError> {
        let diffs = vec![make_diff(
            "web/src/a.ts",
            &[
                "const a = x as any; // reviewgate:allow type/escape-hatch -- external SDK type gap",
                "const b = y as any; // reviewgate:allow type/escape-hatch -- ",
                "// reviewgate:allow type/escape-hatch -- legacy bridge",
                "const c = z as any;",
                "const d = w as any;",
            ],
        )];

        let findings = scan_shortcuts(&diffs, &ShortcutsConfig::default())?;
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].line, 2);
        assert_eq!(findings[1].line, 5);
        Ok(())
    }
}
