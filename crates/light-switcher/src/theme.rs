use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, FreeLibrary, HWND};
use windows_sys::Win32::Graphics::Gdi::{
    RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, RegCloseKey,
    RegCreateKeyExW, RegFlushKey, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    WM_THEMECHANGED,
};

use wincommon::config::exe_dir;
use wincommon::utf16::to_wide;

const PERSONALIZE_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    pub fn as_str(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    pub fn flipped(self) -> Self {
        match self {
            Theme::Light => Theme::Dark,
            Theme::Dark => Theme::Light,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemeState {
    pub apps_light: Option<bool>,
    pub system_light: Option<bool>,
}

impl ThemeState {
    pub fn effective_theme(self) -> Theme {
        match self.apps_light.or(self.system_light) {
            Some(true) => Theme::Light,
            _ => Theme::Dark,
        }
    }
}

pub fn read_theme_state() -> ThemeState {
    let subkey = to_wide(PERSONALIZE_SUBKEY);
    let mut hkey: HKEY = null_mut();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if status != ERROR_SUCCESS {
        return ThemeState {
            apps_light: None,
            system_light: None,
        };
    }

    let apps_light = read_dword(hkey, "AppsUseLightTheme").map(|v| v != 0);
    let system_light = read_dword(hkey, "SystemUsesLightTheme").map(|v| v != 0);

    unsafe {
        RegCloseKey(hkey);
    }

    ThemeState {
        apps_light,
        system_light,
    }
}

fn read_dword(hkey: HKEY, name: &str) -> Option<u32> {
    let wname = to_wide(name);
    let mut ty: u32 = 0;
    let mut val: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            wname.as_ptr(),
            null(),
            &mut ty,
            &mut val as *mut u32 as *mut u8,
            &mut size,
        )
    };
    if status == ERROR_SUCCESS && ty == REG_DWORD {
        Some(val)
    } else {
        None
    }
}

/// Flushes uxtheme's cached immersive color policy and menu themes so
/// all shell surfaces (including secondary monitor taskbars) re-read the registry.
fn refresh_uxtheme_policy() {
    let dll = to_wide("uxtheme.dll");
    unsafe {
        let hmod = LoadLibraryW(dll.as_ptr());
        if hmod.is_null() {
            return;
        }
        // Ordinal 104: RefreshImmersiveColorPolicyState()
        if let Some(f) = GetProcAddress(hmod, 104usize as *const u8) {
            let func: unsafe extern "system" fn() = std::mem::transmute(f);
            func();
        }
        // Ordinal 135: FlushMenuThemes()
        if let Some(f) = GetProcAddress(hmod, 135usize as *const u8) {
            let func: unsafe extern "system" fn() = std::mem::transmute(f);
            func();
        }
        FreeLibrary(hmod);
    }
}

/// Explicitly notifies and redraws both primary (`Shell_TrayWnd`) and all
/// secondary (`Shell_SecondaryTrayWnd`) taskbar windows.
fn refresh_shell_taskbars(section_wide: &[u16]) {
    for cls in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        let cls_w = to_wide(cls);
        let mut prev: HWND = null_mut();
        loop {
            let hwnd = unsafe { FindWindowExW(null_mut(), prev, cls_w.as_ptr(), null()) };
            if hwnd.is_null() {
                break;
            }
            let mut result: usize = 0;
            unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_SETTINGCHANGE,
                    0,
                    section_wide.as_ptr() as isize,
                    SMTO_ABORTIFHUNG,
                    2000,
                    &mut result,
                );
                SendMessageTimeoutW(
                    hwnd,
                    WM_THEMECHANGED,
                    0,
                    0,
                    SMTO_ABORTIFHUNG,
                    2000,
                    &mut result,
                );
                RedrawWindow(
                    hwnd,
                    null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW | RDW_FRAME,
                );
            }
            prev = hwnd;
        }
    }
}

pub fn apply_theme(theme: Theme, apply_apps: bool, apply_system: bool) -> Result<(), String> {
    if !apply_apps && !apply_system {
        return Ok(());
    }

    let subkey = to_wide(PERSONALIZE_SUBKEY);
    let mut hkey: HKEY = null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            null(),
            &mut hkey,
            null_mut(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("RegCreateKeyExW failed with code {status}"));
    }

    let dword: u32 = match theme {
        Theme::Light => 1,
        Theme::Dark => 0,
    };
    let bytes = dword.to_le_bytes();

    if apply_apps {
        let name = to_wide("AppsUseLightTheme");
        unsafe {
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_DWORD,
                bytes.as_ptr(),
                bytes.len() as u32,
            );
        }
    }
    if apply_system {
        let name = to_wide("SystemUsesLightTheme");
        unsafe {
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_DWORD,
                bytes.as_ptr(),
                bytes.len() as u32,
            );
        }
    }

    unsafe {
        RegFlushKey(hkey);
        RegCloseKey(hkey);
    }

    refresh_uxtheme_policy();

    let section = to_wide("ImmersiveColorSet");
    let mut result: usize = 0;
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            section.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        );
    }

    refresh_shell_taskbars(&section);
    // Secondary XAML taskbar islands sometimes apply UISettings asynchronously after the
    // initial broadcast; re-pinging once after 200 ms keeps all monitors aligned.
    thread::sleep(Duration::from_millis(200));
    refresh_shell_taskbars(&section);

    Ok(())
}

/// Spawns an optional hook command (e.g. `["DisplayController.exe", "profile", "night"]`)
/// without creating a visible console window.
pub fn run_hook_command(argv: &[String]) {
    let Some(program) = argv.first().filter(|s| !s.trim().is_empty()) else {
        return;
    };

    let prog_path = Path::new(program);
    let resolved = if prog_path.components().count() == 1 {
        let sibling = exe_dir().join(program);
        if sibling.exists() {
            sibling
        } else {
            prog_path.to_path_buf()
        }
    } else {
        prog_path.to_path_buf()
    };

    let _ = Command::new(resolved)
        .args(&argv[1..])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}
