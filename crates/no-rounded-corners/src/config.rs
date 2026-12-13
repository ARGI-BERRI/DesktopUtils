use std::fs;
use std::path::PathBuf;

use serde::Deserialize;
use wincommon::config::{ensure_config_file, resolve_config_path};

pub const APP_NAME: &str = "NoRoundedCorners";

pub const DEFAULT_CONFIG_TOML: &str = r#"# NoRoundedCorners configuration
# Corner preference: "do_not_round" or "small"
preference = "do_not_round"

# Restore default Windows 11 rounded corners when disabled or exiting
restore_on_exit = true

# Window classes to ignore
exclude_classes = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
]

# Executable basenames to ignore (case-insensitive, e.g. ["Terminal.exe"])
exclude_processes = []
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerPreference {
    DoNotRound,
    Small,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub preference: CornerPreference,
    pub restore_on_exit: bool,
    pub exclude_classes: Vec<String>,
    pub exclude_processes: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            preference: CornerPreference::DoNotRound,
            restore_on_exit: true,
            exclude_classes: vec![
                "Progman".to_string(),
                "WorkerW".to_string(),
                "Shell_TrayWnd".to_string(),
                "Shell_SecondaryTrayWnd".to_string(),
                "NotifyIconOverflowWindow".to_string(),
                "TopLevelWindowForOverflowXamlIsland".to_string(),
            ],
            exclude_processes: Vec::new(),
        }
    }
}

pub fn load_config() -> (PathBuf, Result<Config, String>) {
    let path = resolve_config_path(APP_NAME);
    let _ = ensure_config_file(&path, DEFAULT_CONFIG_TOML);
    let result = match fs::read_to_string(&path) {
        Ok(raw) => toml::from_str::<Config>(&raw)
            .map_err(|e| format!("failed to parse {}: {e}", path.display())),
        Err(e) => Err(format!("failed to read {}: {e}", path.display())),
    };
    (path, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_toml_parses() {
        let cfg: Config = toml::from_str(DEFAULT_CONFIG_TOML).expect("default toml should parse");
        assert_eq!(cfg.preference, CornerPreference::DoNotRound);
        assert!(cfg.restore_on_exit);
        assert!(cfg.exclude_classes.iter().any(|c| c == "Shell_TrayWnd"));
    }
}
