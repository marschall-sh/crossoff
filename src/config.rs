use std::fs;
use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum StorageMode {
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
    /// Storage format. Object storage is the default sync-safe format.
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

fn config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        PathBuf::from(xdg).join("crossoff")
    } else {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config/crossoff")
    }
}

pub fn load() -> Config {
    let path = config_dir().join("config.toml");
    if path.exists() {
        if let Ok(contents) = fs::read_to_string(&path) {
            if let Ok(config) = toml::from_str(&contents) {
                return config;
            }
        }
    }
    Config::default()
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
