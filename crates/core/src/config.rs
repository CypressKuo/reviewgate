use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

pub const DEFAULT_CONFIG_FILENAME: &str = "reviewgate.toml";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("failed to parse config file {path}: {source}")]
    Parse {
        path: String,
        source: toml::de::Error,
    },
    #[error("max_rounds must be at least 1, got {0}")]
    InvalidMaxRounds(u32),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub max_rounds: u32,
    pub fail_on_out_of_scope: bool,
    pub fail_on_shortcuts: bool,
    pub scope: ScopeConfig,
    pub risk: RiskConfig,
    pub shortcuts: ShortcutsConfig,
    pub adapters: AdaptersConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_rounds: 2,
            fail_on_out_of_scope: false,
            fail_on_shortcuts: false,
            scope: ScopeConfig::default(),
            risk: RiskConfig::default(),
            shortcuts: ShortcutsConfig::default(),
            adapters: AdaptersConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ScopeConfig {
    pub include: Vec<String>,
    pub adjacent: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RiskConfig {
    pub high: Vec<String>,
    pub low: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutsConfig {
    pub enabled: bool,
    pub ignore_rules: Vec<String>,
    pub ignore_paths: Vec<String>,
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            ignore_rules: Vec::new(),
            ignore_paths: vec![
                "**/*.lock".to_string(),
                "**/Pods/**".to_string(),
                "**/DerivedData/**".to_string(),
                "**/node_modules/**".to_string(),
                "**/dist/**".to_string(),
                "**/build/**".to_string(),
                "**/target/**".to_string(),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AdaptersConfig {
    pub ios: bool,
    pub android: bool,
    pub typescript: bool,
    pub python: bool,
    pub rust: bool,
}

impl Default for AdaptersConfig {
    fn default() -> Self {
        Self {
            ios: true,
            android: true,
            typescript: true,
            python: true,
            rust: true,
        }
    }
}

impl Config {
    pub fn load(repo_root: &Path, explicit_path: Option<&Path>) -> Result<Self, ConfigError> {
        let path = match explicit_path {
            Some(p) => p.to_path_buf(),
            None => repo_root.join(DEFAULT_CONFIG_FILENAME),
        };

        if !path.exists() {
            if explicit_path.is_some() {
                return Err(ConfigError::Read {
                    path: path.display().to_string(),
                    source: std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "config file not found",
                    ),
                });
            }
            return Ok(Self::default());
        }

        let content = std::fs::read_to_string(&path).map_err(|source| ConfigError::Read {
            path: path.display().to_string(),
            source,
        })?;

        let config: Self = toml::from_str(&content).map_err(|source| ConfigError::Parse {
            path: path.display().to_string(),
            source,
        })?;

        if config.max_rounds == 0 {
            return Err(ConfigError::InvalidMaxRounds(0));
        }

        Ok(config)
    }
}
