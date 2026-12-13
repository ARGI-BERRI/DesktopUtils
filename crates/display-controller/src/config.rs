use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::Deserialize;
use wincommon::config::{ensure_config_file, resolve_config_path};

pub const APP_NAME: &str = "DisplayController";

pub const DEFAULT_CONFIG_TOML: &str = r#"# DisplayController configuration
# Step size (%) used by brightness/contrast hotkeys
step = 10

# Expand individual monitor sliders by default when multiple displays are connected
expand_individual = false

[hotkeys]
# Leave empty "" to disable any hotkey
brightness_up = ""
brightness_down = ""
contrast_up = ""
contrast_down = ""
toggle_popup = ""

[profiles.day]
brightness = 80
contrast = 70

[profiles.night]
brightness = 25
contrast = 65

# Example per-monitor override inside a profile:
# [profiles.night.monitors."0"]
# brightness = 20
# contrast = 60
"#;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub step: u32,
    pub expand_individual: bool,
    pub hotkeys: HotkeysConfig,
    pub profiles: BTreeMap<String, ProfileConfig>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HotkeysConfig {
    pub brightness_up: String,
    pub brightness_down: String,
    pub contrast_up: String,
    pub contrast_down: String,
    pub toggle_popup: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProfileConfig {
    pub brightness: Option<u32>,
    pub contrast: Option<u32>,
    pub monitors: BTreeMap<String, MonitorOverride>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MonitorOverride {
    pub brightness: Option<u32>,
    pub contrast: Option<u32>,
}

impl Default for Config {
    fn default() -> Self {
        let mut profiles = BTreeMap::new();
        profiles.insert(
            "day".to_string(),
            ProfileConfig {
                brightness: Some(80),
                contrast: Some(70),
                monitors: BTreeMap::new(),
            },
        );
        profiles.insert(
            "night".to_string(),
            ProfileConfig {
                brightness: Some(25),
                contrast: Some(65),
                monitors: BTreeMap::new(),
            },
        );
        Self {
            step: 10,
            expand_individual: false,
            hotkeys: HotkeysConfig::default(),
            profiles,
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
    fn default_toml_parses_cleanly() {
        let cfg: Config = toml::from_str(DEFAULT_CONFIG_TOML).expect("default toml should parse");
        assert_eq!(cfg.step, 10);
        assert!(!cfg.expand_individual);
        assert_eq!(cfg.profiles["day"].brightness, Some(80));
        assert_eq!(cfg.profiles["day"].contrast, Some(70));
        assert_eq!(cfg.profiles["night"].brightness, Some(25));
        assert_eq!(cfg.profiles["night"].contrast, Some(65));
    }
}
