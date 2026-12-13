use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use wincommon::config::{ensure_config_file, resolve_config_path};

pub const APP_NAME: &str = "SpecialCharsComposer";

pub const DEFAULT_CONFIG_TOML: &str = r#"# SpecialCharsComposer configuration
# Compose trigger key:
#   ralt | lalt | rctrl | lctrl | caps | scroll | pause | rwin | apps |
#   muhenkan | henkan | kana | f13..f24
compose_key = "ralt"

# Sequence timeout in milliseconds (0 = no timeout)
timeout_ms = 5000

# Play system beep on invalid compose sequence
beep_on_invalid = false

# Start enabled
enabled_on_start = true

# Optional path to a custom .XCompose file (if empty, %USERPROFILE%\.XCompose is loaded if present)
extra_rules_path = ""
"#;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub compose_key: String,
    pub timeout_ms: u64,
    pub beep_on_invalid: bool,
    pub enabled_on_start: bool,
    pub extra_rules_path: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            compose_key: "ralt".to_string(),
            timeout_ms: 5000,
            beep_on_invalid: false,
            enabled_on_start: true,
            extra_rules_path: String::new(),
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

/// Updates `compose_key = "..."` in the config file while preserving comments and other keys.
pub fn persist_compose_key(path: &Path, new_key: &str) {
    let content = fs::read_to_string(path).unwrap_or_else(|_| DEFAULT_CONFIG_TOML.to_string());
    let mut replaced = false;
    let mut out = Vec::new();

    for line in content.lines() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('#') && trimmed.starts_with("compose_key") && trimmed.contains('=')
        {
            out.push(format!("compose_key = \"{new_key}\""));
            replaced = true;
        } else {
            out.push(line.to_string());
        }
    }
    if !replaced {
        out.insert(0, format!("compose_key = \"{new_key}\""));
    }

    let mut joined = out.join("\n");
    joined.push('\n');
    let _ = fs::write(path, joined);
}

pub fn parse_compose_vk(name: &str) -> Option<u32> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    let vk = match name.trim().to_ascii_lowercase().as_str() {
        "ralt" | "rmenu" | "altgr" => VK_RMENU,
        "lalt" | "lmenu" => VK_LMENU,
        "rctrl" | "rcontrol" => VK_RCONTROL,
        "lctrl" | "lcontrol" => VK_LCONTROL,
        "caps" | "capslock" => VK_CAPITAL,
        "scroll" | "scrolllock" => VK_SCROLL,
        "pause" => VK_PAUSE,
        "rwin" => VK_RWIN,
        "apps" | "menu" => VK_APPS,
        "muhenkan" | "nonconvert" => VK_NONCONVERT,
        "henkan" | "convert" => VK_CONVERT,
        "kana" => VK_KANA,
        "f13" => VK_F13,
        "f14" => VK_F14,
        "f15" => VK_F15,
        "f16" => VK_F16,
        "f17" => VK_F17,
        "f18" => VK_F18,
        "f19" => VK_F19,
        "f20" => VK_F20,
        "f21" => VK_F21,
        "f22" => VK_F22,
        "f23" => VK_F23,
        "f24" => VK_F24,
        _ => return None,
    };
    Some(vk as u32)
}
