use std::fs;
use std::path::PathBuf;

use serde::Deserialize;
use wincommon::config::{ensure_config_file, resolve_config_path};

pub const APP_NAME: &str = "LightSwitcher";

pub const DEFAULT_CONFIG_TOML: &str = r#"# LightSwitcher configuration
# Schedule mode: "fixed" or "solar"
mode = "fixed"

# Fixed schedule (24-hour HH:MM)
light_time = "07:00"
dark_time = "19:00"

# Solar schedule (used when mode = "solar")
latitude = 35.6762
longitude = 139.6503
sunrise_offset_min = 0
sunset_offset_min = 0

# Which Windows theme flags to update
apply_to_apps = true
apply_to_system = true

# Apply scheduled theme when daemon starts
sync_on_start = true

# Global hotkey to toggle Light/Dark manually ("" to disable)
hotkey = "Win+Ctrl+Shift+L"

# Optional external commands executed after switching theme (e.g. DisplayController.exe):
# on_light_cmd = ["DisplayController.exe", "profile", "day"]
# on_dark_cmd = ["DisplayController.exe", "profile", "night"]
on_light_cmd = []
on_dark_cmd = []
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleMode {
    Fixed,
    Solar,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub mode: ScheduleMode,
    pub light_time: String,
    pub dark_time: String,
    pub latitude: f64,
    pub longitude: f64,
    pub sunrise_offset_min: i32,
    pub sunset_offset_min: i32,
    pub apply_to_apps: bool,
    pub apply_to_system: bool,
    pub sync_on_start: bool,
    pub hotkey: String,
    pub on_light_cmd: Vec<String>,
    pub on_dark_cmd: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: ScheduleMode::Fixed,
            light_time: "07:00".to_string(),
            dark_time: "19:00".to_string(),
            latitude: 35.6762,
            longitude: 139.6503,
            sunrise_offset_min: 0,
            sunset_offset_min: 0,
            apply_to_apps: true,
            apply_to_system: true,
            sync_on_start: true,
            hotkey: "Win+Ctrl+Shift+L".to_string(),
            on_light_cmd: Vec::new(),
            on_dark_cmd: Vec::new(),
        }
    }
}

pub fn parse_hhmm(s: &str) -> Option<u16> {
    let (hh_s, mm_s) = s.trim().split_once(':')?;
    let hh: u16 = hh_s.parse().ok()?;
    let mm: u16 = mm_s.parse().ok()?;
    if hh < 24 && mm < 60 {
        Some(hh * 60 + mm)
    } else {
        None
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
        assert_eq!(cfg.mode, ScheduleMode::Fixed);
        assert_eq!(parse_hhmm(&cfg.light_time), Some(7 * 60));
        assert_eq!(parse_hhmm(&cfg.dark_time), Some(19 * 60));
    }
}
