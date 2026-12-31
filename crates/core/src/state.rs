use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const STATE_DIR: &str = ".reviewgate";
pub const STATE_FILE: &str = "state.json";

#[derive(Debug, Error)]
pub enum StateError {
    #[error("failed to read state file {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("failed to parse state file {path}: {source}")]
    Parse {
        path: String,
        source: serde_json::Error,
    },
    #[error("failed to serialize state: {0}")]
    Serialize(serde_json::Error),
    #[error("failed to write state file {path}: {source}")]
    Write {
        path: String,
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoundRecord {
    pub round: u32,
    pub diff_hash: String,
    pub file_count: usize,
    pub shortcut_count: usize,
    pub out_of_scope_count: usize,
    pub verdict: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GateState {
    pub last_diff_hash: Option<String>,
    pub round: u32,
    pub history: Vec<RoundRecord>,
}

impl GateState {
    pub fn state_path(repo_root: &Path) -> PathBuf {
        repo_root.join(STATE_DIR).join(STATE_FILE)
    }

    pub fn load(repo_root: &Path) -> Result<Self, StateError> {
        let path = Self::state_path(repo_root);
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(&path).map_err(|source| StateError::Read {
            path: path.display().to_string(),
            source,
        })?;
        serde_json::from_str(&raw).map_err(|source| StateError::Parse {
            path: path.display().to_string(),
            source,
        })
    }

    pub fn save(&self, repo_root: &Path) -> Result<(), StateError> {
        let path = Self::state_path(repo_root);
        let dir = path.parent().unwrap_or(repo_root);
        std::fs::create_dir_all(dir).map_err(|source| StateError::Write {
            path: dir.display().to_string(),
            source,
        })?;

        let serialized = serde_json::to_string_pretty(self).map_err(StateError::Serialize)?;
        let tmp_path = dir.join(format!("{STATE_FILE}.tmp"));
        std::fs::write(&tmp_path, serialized).map_err(|source| StateError::Write {
            path: tmp_path.display().to_string(),
            source,
        })?;
        std::fs::rename(&tmp_path, &path).map_err(|source| StateError::Write {
            path: path.display().to_string(),
            source,
        })?;
        Ok(())
    }

    pub fn reset(repo_root: &Path) -> Result<bool, StateError> {
        let path = Self::state_path(repo_root);
        if !path.exists() {
            return Ok(false);
        }
        std::fs::remove_file(&path).map_err(|source| StateError::Write {
            path: path.display().to_string(),
            source,
        })?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_save_load_reset() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let mut state = GateState::load(tmp.path())?;
        assert_eq!(state.round, 0);
        assert!(state.last_diff_hash.is_none());

        state.round = 1;
        state.last_diff_hash = Some("abc123".to_string());
        state.save(tmp.path())?;

        let reloaded = GateState::load(tmp.path())?;
        assert_eq!(reloaded.round, 1);
        assert_eq!(reloaded.last_diff_hash.as_deref(), Some("abc123"));

        assert!(GateState::reset(tmp.path())?);
        assert!(!GateState::reset(tmp.path())?);
        Ok(())
    }
}
