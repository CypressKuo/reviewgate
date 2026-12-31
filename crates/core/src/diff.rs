use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DiffError {
    #[error("failed to execute git diff: {0}")]
    GitExec(std::io::Error),
    #[error("git diff failed with exit code {code:?}: {stderr}")]
    GitFailed { code: Option<i32>, stderr: String },
    #[error("failed to read diff file {path}: {source}")]
    ReadFile {
        path: String,
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedLine {
    pub line: usize,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub added_count: usize,
    pub removed_count: usize,
    pub added_lines: Vec<AddedLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffSummary {
    pub hash: String,
    pub files: Vec<FileDiff>,
    pub total_added: usize,
    pub total_removed: usize,
}

impl DiffSummary {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

pub fn read_git_diff(
    repo_root: &Path,
    base: Option<&str>,
    staged: bool,
) -> Result<String, DiffError> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo_root)
        .arg("diff")
        .arg("--unified=0")
        .arg("--no-color")
        .arg("--no-ext-diff")
        .arg("--no-textconv")
        .arg("--no-renames");

    if staged {
        cmd.arg("--cached");
    }

    if let Some(base_ref) = base {
        cmd.arg(base_ref);
    }

    let output = cmd.output().map_err(DiffError::GitExec)?;
    if !output.status.success() {
        return Err(DiffError::GitFailed {
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn read_diff_file(path: &Path) -> Result<String, DiffError> {
    std::fs::read_to_string(path).map_err(|source| DiffError::ReadFile {
        path: path.display().to_string(),
        source,
    })
}

/// Read a file's contents from a git revision (e.g. `HEAD` or `origin/main`).
/// Returns `None` if the file did not exist at that revision or git fails.
pub fn read_git_show(repo_root: &Path, git_ref: &str, path: &str) -> Option<String> {
    let spec = format!("{git_ref}:{path}");
    let output = Command::new("git")
        .current_dir(repo_root)
        .arg("show")
        .arg(spec)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

pub fn parse_unified_diff(raw: &str) -> DiffSummary {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut current: Option<FileDiff> = None;
    let mut current_new_line: usize = 0;
    let mut in_hunk = false;
    let mut canonical_chunks: Vec<(String, Vec<String>)> = Vec::new();
    let mut current_canonical: Vec<String> = Vec::new();

    let flush = |current: &mut Option<FileDiff>,
                 current_canonical: &mut Vec<String>,
                 files: &mut Vec<FileDiff>,
                 canonical_chunks: &mut Vec<(String, Vec<String>)>| {
        if let Some(file) = current.take() {
            let key = file.path.clone();
            let lines = std::mem::take(current_canonical);
            canonical_chunks.push((key, lines));
            files.push(file);
        } else {
            current_canonical.clear();
        }
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush(
                &mut current,
                &mut current_canonical,
                &mut files,
                &mut canonical_chunks,
            );
            in_hunk = false;
            current_new_line = 0;

            let (old_p, new_p) = parse_diff_git_paths(rest);
            current = Some(FileDiff {
                path: new_p,
                old_path: old_p,
                status: FileStatus::Modified,
                added_count: 0,
                removed_count: 0,
                added_lines: Vec::new(),
            });
            continue;
        }

        let Some(file) = current.as_mut() else {
            continue;
        };

        if !in_hunk {
            if line.starts_with("index ") {
                // Skip volatile git blob SHA lines so identical content hashes identically.
                continue;
            }
            if line.starts_with("new file mode ") {
                file.status = FileStatus::Added;
                current_canonical.push("status:added".to_string());
                continue;
            }
            if line.starts_with("deleted file mode ") {
                file.status = FileStatus::Deleted;
                current_canonical.push("status:deleted".to_string());
                continue;
            }
            if let Some(renamed_from) = line.strip_prefix("rename from ") {
                file.status = FileStatus::Renamed;
                file.old_path = Some(renamed_from.trim().to_string());
                current_canonical.push(format!("from:{}", renamed_from.trim()));
                continue;
            }
            if let Some(renamed_to) = line.strip_prefix("rename to ") {
                file.status = FileStatus::Renamed;
                file.path = renamed_to.trim().to_string();
                current_canonical.push(format!("to:{}", renamed_to.trim()));
                continue;
            }
            if let Some(path) = line.strip_prefix("--- ") {
                let cleaned = strip_prefix_path(path);
                if cleaned != "/dev/null" {
                    file.old_path = Some(cleaned);
                }
                continue;
            }
            if let Some(path) = line.strip_prefix("+++ ") {
                let cleaned = strip_prefix_path(path);
                if cleaned != "/dev/null" {
                    file.path = cleaned;
                }
                continue;
            }
        }

        if let Some(hunk_start) = parse_hunk_new_start(line) {
            in_hunk = true;
            current_new_line = hunk_start;
            current_canonical.push(line.to_string());
            continue;
        }

        if !in_hunk {
            continue;
        }

        if let Some(added) = line.strip_prefix('+') {
            file.added_count += 1;
            file.added_lines.push(AddedLine {
                line: current_new_line,
                content: added.to_string(),
            });
            current_new_line += 1;
            current_canonical.push(line.to_string());
        } else if line.starts_with('-') {
            file.removed_count += 1;
            current_canonical.push(line.to_string());
        } else if line.starts_with(' ') {
            current_new_line += 1;
            current_canonical.push(line.to_string());
        }
    }

    flush(
        &mut current,
        &mut current_canonical,
        &mut files,
        &mut canonical_chunks,
    );

    canonical_chunks.sort_by(|a, b| a.0.cmp(&b.0));
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let mut hasher = Sha256::new();
    for (path, lines) in &canonical_chunks {
        hasher.update(b"FILE:");
        hasher.update(path.as_bytes());
        hasher.update(b"\n");
        for l in lines {
            hasher.update(l.as_bytes());
            hasher.update(b"\n");
        }
    }
    let hash = format!("{:x}", hasher.finalize());

    let total_added = files.iter().map(|f| f.added_count).sum();
    let total_removed = files.iter().map(|f| f.removed_count).sum();

    DiffSummary {
        hash,
        files,
        total_added,
        total_removed,
    }
}

fn parse_diff_git_paths(rest: &str) -> (Option<String>, String) {
    let mut parts = rest.split_whitespace();
    let old_part = parts.next().map(strip_prefix_path);
    let new_part = parts
        .next()
        .map(strip_prefix_path)
        .or_else(|| old_part.clone())
        .unwrap_or_default();
    (old_part, new_part)
}

fn strip_prefix_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    if let Some(p) = trimmed.strip_prefix("a/") {
        return p.to_string();
    }
    if let Some(p) = trimmed.strip_prefix("b/") {
        return p.to_string();
    }
    trimmed.to_string()
}

fn parse_hunk_new_start(line: &str) -> Option<usize> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let header = &rest[..end];
    let new_part = header.split_whitespace().nth(1)?;
    let num_part = new_part.strip_prefix('+')?;
    let start_str = num_part.split(',').next()?;
    start_str.parse::<usize>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_hash_ignores_volatile_index_lines() {
        let diff_a = "\
diff --git a/src/app.ts b/src/app.ts
index 1111111..2222222 100644
--- a/src/app.ts
+++ b/src/app.ts
@@ -1,0 +2,1 @@
+const x = 1;
";
        let diff_b = "\
diff --git a/src/app.ts b/src/app.ts
index aaaaaaa..bbbbbbb 100644
--- a/src/app.ts
+++ b/src/app.ts
@@ -1,0 +2,1 @@
+const x = 1;
";
        let parsed_a = parse_unified_diff(diff_a);
        let parsed_b = parse_unified_diff(diff_b);
        assert_eq!(parsed_a.hash, parsed_b.hash);
        assert_eq!(parsed_a.total_added, 1);
        assert_eq!(parsed_a.total_removed, 0);
        assert_eq!(parsed_a.files[0].added_lines[0].line, 2);
        assert_eq!(parsed_a.files[0].added_lines[0].content, "const x = 1;");
    }

    #[test]
    fn parses_added_and_deleted_counts_and_statuses() {
        let diff = "\
diff --git a/ios/App/Auth.swift b/ios/App/Auth.swift
new file mode 100644
--- /dev/null
+++ b/ios/App/Auth.swift
@@ -0,0 +1,2 @@
+func login() {}
+let ok = true
diff --git a/old.py b/old.py
deleted file mode 100644
--- a/old.py
+++ /dev/null
@@ -1,2 +0,0 @@
-x = 1
-y = 2
";
        let parsed = parse_unified_diff(diff);
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(parsed.files[0].path, "ios/App/Auth.swift");
        assert_eq!(parsed.files[0].status, FileStatus::Added);
        assert_eq!(parsed.files[0].added_count, 2);
        assert_eq!(parsed.files[1].path, "old.py");
        assert_eq!(parsed.files[1].status, FileStatus::Deleted);
        assert_eq!(parsed.files[1].removed_count, 2);
    }
}
