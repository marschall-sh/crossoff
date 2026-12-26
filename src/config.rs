use std::fs;
use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum StorageMode {
    Journal,
    SingleFile,
    Objects,
}

impl Default for StorageMode {
    fn default() -> Self {
        Self::Objects
    }
}

#[derive(Debug, Deserialize)]
pub struct Config {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_mouse")]
    pub mouse: bool,
    /// Optional absolute path for crossoff data directory.
    #[serde(default)]
    pub data_dir: Option<String>,
    /// Local storage format (shared profiles are managed by migrate/join).
    #[serde(default)]
    pub storage: StorageMode,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            mouse: default_mouse(),
            data_dir: None,
            storage: StorageMode::Objects,
        }
    }
}

fn default_mouse() -> bool {
    true
}

fn default_theme() -> String {
    "tokyo-night".to_string()
}

pub(crate) fn config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        PathBuf::from(xdg).join("crossoff")
    } else {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config/crossoff")
    }
}

pub fn load() -> anyhow::Result<Config> {
    use anyhow::Context;
    let path = config_dir().join("config.toml");
    match fs::read_to_string(&path) {
        Ok(contents) => {
            toml::from_str(&contents).with_context(|| format!("parse {}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mouse_defaults_on_and_can_be_disabled() {
        assert!(Config::default().mouse);
        assert!(toml::from_str::<Config>("theme = 'nord'").unwrap().mouse);
        assert!(!toml::from_str::<Config>("mouse = false").unwrap().mouse);
    }
}
