use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::null;

use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::utf16::{os_to_wide, to_wide};

/// Returns the directory containing the running executable, falling back to `.`.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Resolves `<app_name>.toml`.
/// Prefers `<exe_dir>/<app_name>.toml` if it exists (portable mode);
/// otherwise uses `%APPDATA%\DesktopUtils\<app_name>.toml`.
pub fn resolve_config_path(app_name: &str) -> PathBuf {
    let portable = exe_dir().join(format!("{app_name}.toml"));
    if portable.exists() {
        return portable;
    }

    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata)
                .join("DesktopUtils")
                .join(format!("{app_name}.toml"));
        }
    }

    portable
}

/// Ensures the config file exists on disk, writing `default_toml` if missing.
pub fn ensure_config_file(path: &Path, default_toml: &str) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, default_toml)
}

/// Opens a file (such as a TOML config) in the user's default editor via `ShellExecuteW`.
pub fn open_file_in_shell(path: &Path) {
    let op = to_wide("open");
    let file = os_to_wide(path.as_os_str());
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}
