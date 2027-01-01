use crate::diff::{FileDiff, FileStatus};
use crate::shortcuts::{Finding, Severity};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EvidenceError {
    #[error("failed to read evidence file {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("failed to parse JSON evidence file {path}: {source}")]
    ParseJson {
        path: String,
        source: serde_json::Error,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileCoverageSummary {
    pub path: String,
    pub covered_lines: usize,
    pub executable_lines: usize,
    pub percent: f64,
    pub uncovered_lines: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffCoverageReport {
    pub covered_lines: usize,
    pub executable_lines: usize,
    pub percent: f64,
    pub files: Vec<FileCoverageSummary>,
}

/// Parse an LCOV tracefile (`SF:`, `DA:<line>,<hits>`, `end_of_record`).
pub fn parse_lcov(raw: &str) -> HashMap<String, BTreeMap<usize, u64>> {
    let mut records: HashMap<String, BTreeMap<usize, u64>> = HashMap::new();
    let mut current_path: Option<String> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(sf) = trimmed.strip_prefix("SF:") {
            let normalized = normalize_path(sf);
            if !normalized.is_empty() {
                records.entry(normalized.clone()).or_default();
                current_path = Some(normalized);
            } else {
                current_path = None;
            }
            continue;
        }
        if trimmed == "end_of_record" {
            current_path = None;
            continue;
        }
        if let Some(da) = trimmed.strip_prefix("DA:")
            && let Some(path) = current_path.as_ref()
        {
            let mut parts = da.split(',');
            let Some(line_no) = parts.next().and_then(|s| s.parse::<usize>().ok()) else {
                continue;
            };
            let Some(hits) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            if let Some(entry) = records.get_mut(path) {
                entry
                    .entry(line_no)
                    .and_modify(|h| *h = h.saturating_add(hits))
                    .or_insert(hits);
            }
        }
    }

    records
}

pub fn load_diff_coverage(
    coverage_path: &Path,
    repo_root: &Path,
    files: &[FileDiff],
) -> Result<DiffCoverageReport, EvidenceError> {
    let raw = std::fs::read_to_string(coverage_path).map_err(|source| EvidenceError::Read {
        path: coverage_path.display().to_string(),
        source,
    })?;
    let lcov = parse_lcov(&raw);
    Ok(evaluate_diff_coverage(repo_root, files, &lcov))
}

pub fn evaluate_diff_coverage(
    repo_root: &Path,
    files: &[FileDiff],
    lcov: &HashMap<String, BTreeMap<usize, u64>>,
) -> DiffCoverageReport {
    let repo_prefix = normalize_path(&repo_root.to_string_lossy());
    let mut normalized_lcov: HashMap<String, &BTreeMap<usize, u64>> = HashMap::new();
    for (k, v) in lcov {
        normalized_lcov.insert(strip_repo_prefix(k, &repo_prefix), v);
    }

    let mut summaries = Vec::new();
    let mut total_covered = 0usize;
    let mut total_exec = 0usize;

    for file in files {
        if file.status == FileStatus::Deleted || file.added_lines.is_empty() {
            continue;
        }
        let target = normalize_path(&file.path);
        let Some(line_hits) = find_lcov_entry(&target, &normalized_lcov) else {
            continue;
        };

        let mut covered = 0usize;
        let mut exec = 0usize;
        let mut uncovered = Vec::new();
        let mut seen = BTreeSet::new();

        for added in &file.added_lines {
            if !seen.insert(added.line) {
                continue;
            }
            // Only count executable lines present in the LCOV DA table.
            let Some(&hits) = line_hits.get(&added.line) else {
                continue;
            };
            exec += 1;
            if hits > 0 {
                covered += 1;
            } else {
                uncovered.push(added.line);
            }
        }

        if exec == 0 {
            continue;
        }

        total_covered += covered;
        total_exec += exec;
        let percent = (covered as f64 / exec as f64) * 100.0;
        summaries.push(FileCoverageSummary {
            path: file.path.clone(),
            covered_lines: covered,
            executable_lines: exec,
            percent,
            uncovered_lines: uncovered,
        });
    }

    summaries.sort_by(|a, b| {
        a.percent
            .partial_cmp(&b.percent)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.path.cmp(&b.path))
    });

    let percent = if total_exec == 0 {
        100.0
    } else {
        (total_covered as f64 / total_exec as f64) * 100.0
    };

    DiffCoverageReport {
        covered_lines: total_covered,
        executable_lines: total_exec,
        percent,
        files: summaries,
    }
}

/// Convert uncovered diff summaries into actionable findings (only for files with uncovered lines).
pub fn coverage_findings(report: &DiffCoverageReport, min_percent: Option<f64>) -> Vec<Finding> {
    let mut findings = Vec::new();
    let severity = match min_percent {
        Some(min) if report.executable_lines > 0 && report.percent < min => Severity::Error,
        _ => Severity::Warning,
    };

    for file in &report.files {
        if file.uncovered_lines.is_empty() {
            continue;
        }
        let first_line = file.uncovered_lines[0];
        let ranges = format_line_ranges(&file.uncovered_lines);
        findings.push(Finding {
            rule_id: "test/diff-uncovered".to_string(),
            severity,
            path: file.path.clone(),
            line: first_line,
            snippet: format!(
                "{}/{} added line(s) covered ({:.1}%) — uncovered: {ranges}",
                file.covered_lines, file.executable_lines, file.percent
            ),
            message: format!("Added executable lines not covered by tests ({ranges})"),
        });
    }

    findings
}

/// Load surviving/missed mutants from:
/// - `cargo-mutants` `missed.txt` (or any `path:line[:col]: message` text report)
/// - `cargo-mutants` `outcomes.json`
/// - Stryker JSON report (`{ "files": { ... } }`)
pub fn load_mutants(
    mutants_path: &Path,
    repo_root: &Path,
    diff_files: &[FileDiff],
) -> Result<Vec<Finding>, EvidenceError> {
    let raw = std::fs::read_to_string(mutants_path).map_err(|source| EvidenceError::Read {
        path: mutants_path.display().to_string(),
        source,
    })?;
    let repo_prefix = normalize_path(&repo_root.to_string_lossy());
    let diff_paths: BTreeSet<String> = diff_files
        .iter()
        .filter(|f| f.status != FileStatus::Deleted)
        .map(|f| normalize_path(&f.path))
        .collect();

    let is_json = mutants_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        || raw.trim_start().starts_with('{');

    if is_json {
        parse_mutants_json(mutants_path, &raw, &repo_prefix, &diff_paths)
    } else {
        Ok(parse_mutants_text(&raw, &repo_prefix, &diff_paths))
    }
}

fn parse_mutants_text(raw: &str, repo_prefix: &str, diff_paths: &BTreeSet<String>) -> Vec<Finding> {
    let mut findings = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((raw_path, line_no, desc)) = parse_colon_location(trimmed) else {
            continue;
        };
        let norm_path = strip_repo_prefix(&normalize_path(raw_path), repo_prefix);
        let Some(matched_path) = match_diff_path(&norm_path, diff_paths) else {
            continue;
        };
        findings.push(Finding {
            rule_id: "test/mutant-survived".to_string(),
            severity: Severity::Error,
            path: matched_path,
            line: line_no,
            snippet: desc.chars().take(120).collect(),
            message: "Surviving mutant: tests still passed after mutating this line".to_string(),
        });
    }
    findings
}

fn parse_colon_location(line: &str) -> Option<(&str, usize, &str)> {
    // Handles both `src/foo.rs:42:5: replace ...` and `src/foo.rs:42: replace ...`
    let (path, rest) = line.split_once(':')?;
    let (line_str, after_line) = rest.split_once(':')?;
    let line_no = line_str.trim().parse::<usize>().ok()?;
    let after_line = after_line.trim();
    if let Some((col_str, msg)) = after_line.split_once(':')
        && col_str.trim().parse::<usize>().is_ok()
    {
        return Some((path.trim(), line_no, msg.trim()));
    }
    Some((path.trim(), line_no, after_line))
}

fn parse_mutants_json(
    path: &Path,
    raw: &str,
    repo_prefix: &str,
    diff_paths: &BTreeSet<String>,
) -> Result<Vec<Finding>, EvidenceError> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|source| EvidenceError::ParseJson {
            path: path.display().to_string(),
            source,
        })?;

    let mut findings = Vec::new();

    // Format A: cargo-mutants `outcomes.json` (`{ "outcomes": [...] }`)
    if let Some(outcomes) = value.get("outcomes").and_then(|v| v.as_array()) {
        for item in outcomes {
            let summary = item.get("summary").and_then(|v| v.as_str()).unwrap_or("");
            if !summary.eq_ignore_ascii_case("MissedMutant") {
                continue;
            }
            let Some(mutant) = item
                .get("scenario")
                .and_then(|s| s.get("Mutant"))
                .or_else(|| item.get("mutant"))
            else {
                continue;
            };
            let Some(raw_file) = mutant.get("file").and_then(|v| v.as_str()) else {
                continue;
            };
            let norm = strip_repo_prefix(&normalize_path(raw_file), repo_prefix);
            let Some(matched_path) = match_diff_path(&norm, diff_paths) else {
                continue;
            };
            let line_no = mutant
                .get("span")
                .and_then(|s| s.get("start"))
                .and_then(|st| st.get("line"))
                .and_then(|l| l.as_u64())
                .unwrap_or(1) as usize;
            let replacement = mutant
                .get("replacement")
                .and_then(|v| v.as_str())
                .unwrap_or("missed mutant");
            let fn_name = mutant
                .get("function")
                .and_then(|f| f.get("function_name"))
                .and_then(|v| v.as_str());
            let snippet = match fn_name {
                Some(name) => format!("{name}: replace with {replacement}"),
                None => format!("replace with {replacement}"),
            };
            findings.push(Finding {
                rule_id: "test/mutant-survived".to_string(),
                severity: Severity::Error,
                path: matched_path,
                line: line_no,
                snippet: snippet.chars().take(120).collect(),
                message: "Surviving mutant: tests still passed after mutating this line"
                    .to_string(),
            });
        }
        return Ok(findings);
    }

    // Format B: Stryker JSON (`{ "files": { "src/a.ts": { "mutants": [...] } } }`)
    if let Some(files_obj) = value.get("files").and_then(|v| v.as_object()) {
        for (raw_file, file_entry) in files_obj {
            let norm = strip_repo_prefix(&normalize_path(raw_file), repo_prefix);
            let Some(matched_path) = match_diff_path(&norm, diff_paths) else {
                continue;
            };
            let Some(mutants) = file_entry.get("mutants").and_then(|v| v.as_array()) else {
                continue;
            };
            for m in mutants {
                let status = m.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if !matches!(status, "Survived" | "NoCoverage") {
                    continue;
                }
                let line_no = m
                    .get("location")
                    .and_then(|l| l.get("start"))
                    .and_then(|s| s.get("line"))
                    .and_then(|l| l.as_u64())
                    .unwrap_or(1) as usize;
                let mutator = m
                    .get("mutatorName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mutant");
                let replacement = m.get("replacement").and_then(|v| v.as_str()).unwrap_or("");
                let snippet = if replacement.is_empty() {
                    format!("{status}: {mutator}")
                } else {
                    format!("{status}: {mutator} -> {replacement}")
                };
                findings.push(Finding {
                    rule_id: "test/mutant-survived".to_string(),
                    severity: Severity::Error,
                    path: matched_path.clone(),
                    line: line_no,
                    snippet: snippet.chars().take(120).collect(),
                    message: if status == "NoCoverage" {
                        "Mutant had zero test coverage".to_string()
                    } else {
                        "Surviving mutant: tests still passed after mutating this line".to_string()
                    },
                });
            }
        }
    }

    Ok(findings)
}

pub fn format_line_ranges(lines: &[usize]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    let mut start = lines[0];
    let mut end = lines[0];

    for &line in &lines[1..] {
        if line == end + 1 {
            end = line;
        } else {
            parts.push(if start == end {
                format!("L{start}")
            } else {
                format!("L{start}-L{end}")
            });
            start = line;
            end = line;
        }
    }
    parts.push(if start == end {
        format!("L{start}")
    } else {
        format!("L{start}-L{end}")
    });
    parts.join(", ")
}

fn normalize_path(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/");
    while let Some(stripped) = s.strip_prefix("./") {
        s = stripped.to_string();
    }
    s
}

fn strip_repo_prefix(path: &str, repo_prefix: &str) -> String {
    if repo_prefix.is_empty() {
        return path.to_string();
    }
    let prefix_slash = format!("{}/", repo_prefix.trim_end_matches('/'));
    if let Some(rest) = path.strip_prefix(&prefix_slash) {
        return rest.to_string();
    }
    path.to_string()
}

fn find_lcov_entry<'a>(
    target: &str,
    entries: &'a HashMap<String, &'a BTreeMap<usize, u64>>,
) -> Option<&'a BTreeMap<usize, u64>> {
    if let Some(v) = entries.get(target) {
        return Some(v);
    }
    let suffix = format!("/{target}");
    entries
        .iter()
        .find(|(k, _)| k.ends_with(&suffix))
        .map(|(_, v)| *v)
}

fn match_diff_path(candidate: &str, diff_paths: &BTreeSet<String>) -> Option<String> {
    if diff_paths.contains(candidate) {
        return Some(candidate.to_string());
    }
    let suffix = format!("/{candidate}");
    diff_paths
        .iter()
        .find(|p| p.ends_with(&suffix) || candidate.ends_with(&format!("/{p}")))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::AddedLine;

    fn file_with_lines(path: &str, lines: &[usize]) -> FileDiff {
        FileDiff {
            path: path.to_string(),
            old_path: None,
            status: FileStatus::Modified,
            added_count: lines.len(),
            removed_count: 0,
            added_lines: lines
                .iter()
                .map(|&l| AddedLine {
                    line: l,
                    content: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn evaluates_lcov_diff_coverage_and_ignores_non_executable_lines() {
        let lcov_raw = "\
TN:
SF:/Users/dev/app/src/billing.ts
DA:10,3
DA:11,0
DA:12,0
DA:14,1
end_of_record
";
        let lcov = parse_lcov(lcov_raw);
        let diffs = vec![file_with_lines("src/billing.ts", &[9, 10, 11, 12, 13, 14])];
        let report = evaluate_diff_coverage(Path::new("/Users/dev/app"), &diffs, &lcov);

        assert_eq!(report.executable_lines, 4);
        assert_eq!(report.covered_lines, 2);
        assert!((report.percent - 50.0).abs() < 0.01);
        assert_eq!(report.files[0].uncovered_lines, vec![11, 12]);

        let warn_findings = coverage_findings(&report, Some(40.0));
        assert_eq!(warn_findings[0].severity, Severity::Warning);
        assert!(warn_findings[0].snippet.contains("L11-L12"));

        let err_findings = coverage_findings(&report, Some(80.0));
        assert_eq!(err_findings[0].severity, Severity::Error);
    }

    #[test]
    fn parses_cargo_mutants_missed_txt_and_outcomes_json() -> Result<(), EvidenceError> {
        let diffs = vec![file_with_lines("crates/core/src/tax.rs", &[42])];
        let missed = "\
crates/core/src/tax.rs:42:5: replace calculate_tax -> i64 with 0
crates/core/src/unrelated.rs:9:1: replace foo with 1
";
        let text_findings = parse_mutants_text(
            missed,
            "/repo",
            &BTreeSet::from(["crates/core/src/tax.rs".to_string()]),
        );
        assert_eq!(text_findings.len(), 1);
        assert_eq!(text_findings[0].line, 42);
        assert_eq!(text_findings[0].rule_id, "test/mutant-survived");

        let outcomes = r#"{
          "outcomes": [
            {
              "summary": "MissedMutant",
              "scenario": {
                "Mutant": {
                  "file": "crates/core/src/tax.rs",
                  "span": { "start": { "line": 42, "column": 5 } },
                  "replacement": "0",
                  "function": { "function_name": "calculate_tax" }
                }
              }
            },
            {
              "summary": "CaughtMutant",
              "scenario": { "Mutant": { "file": "crates/core/src/tax.rs" } }
            }
          ]
        }"#;
        let json_findings = parse_mutants_json(
            Path::new("outcomes.json"),
            outcomes,
            "/repo",
            &BTreeSet::from(["crates/core/src/tax.rs".to_string()]),
        )?;
        assert_eq!(json_findings.len(), 1);
        assert!(json_findings[0].snippet.contains("calculate_tax"));
        let _ = diffs;
        Ok(())
    }

    #[test]
    fn parses_stryker_json_survived_and_nocoverage() -> Result<(), EvidenceError> {
        let stryker = r#"{
          "files": {
            "src/pay.ts": {
              "mutants": [
                { "status": "Survived", "mutatorName": "EqualityOperator", "replacement": ">=", "location": { "start": { "line": 18 } } },
                { "status": "NoCoverage", "mutatorName": "BlockStatement", "replacement": "{}", "location": { "start": { "line": 22 } } },
                { "status": "Killed", "mutatorName": "ArithmeticOperator", "location": { "start": { "line": 25 } } }
              ]
            }
          }
        }"#;
        let findings = parse_mutants_json(
            Path::new("stryker.json"),
            stryker,
            "",
            &BTreeSet::from(["src/pay.ts".to_string()]),
        )?;
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].line, 18);
        assert_eq!(findings[1].line, 22);
        assert!(findings[1].message.contains("zero test coverage"));
        Ok(())
    }

    #[test]
    fn formats_compact_line_ranges() {
        assert_eq!(
            format_line_ranges(&[3, 5, 6, 7, 10, 12, 13]),
            "L3, L5-L7, L10, L12-L13"
        );
    }
}
