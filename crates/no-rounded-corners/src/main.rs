#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod dwm;

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HICON, MSG,
    PostQuitMessage, RegisterClassExW, TranslateMessage, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_THEMECHANGED, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use wincommon::cli::{attach_parent_console, cli_println};
use wincommon::config::open_file_in_shell;
use wincommon::dpi::enable_per_monitor_dpi;
use wincommon::single_instance::SingleInstance;
use wincommon::tray::{
    IconGlyph, MenuItem, TrayIcon, WM_TRAY_CALLBACK, create_tray_icon, is_immersive_color_change,
    load_embedded_app_icon, register_taskbar_created, show_popup_menu,
};
use wincommon::utf16::to_wide;

use crate::config::{Config, load_config};
use crate::dwm::{apply_to_all, install_hooks, set_hook_state, uninstall_hooks};

const WND_CLASS: &str = "DesktopUtils_NoRoundedCorners_Daemon";

const CMD_TOGGLE: u32 = 1001;
const CMD_REAPPLY: u32 = 1002;
const CMD_RELOAD: u32 = 1003;
const CMD_OPEN_CFG: u32 = 1004;
const CMD_EXIT: u32 = 1005;

struct AppState {
    hwnd: HWND,
    config_path: PathBuf,
    config: Config,
    enabled: bool,
    tray: Option<TrayIcon>,
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
    static TASKBAR_CREATED_MSG: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn make_tray_visual(enabled: bool) -> (HICON, &'static str) {
    if enabled {
        (
            create_tray_icon(IconGlyph::SharpCorners),
            "No Rounded Corners (Active)",
        )
    } else {
        (
            create_tray_icon(IconGlyph::SharpCornersDisabled),
            "No Rounded Corners (Disabled)",
        )
    }
}

fn refresh_tray() {
    STATE.with(|s| {
        if let Ok(mut borrow) = s.try_borrow_mut() {
            if let Some(state) = borrow.as_mut() {
                let (icon, tip) = make_tray_visual(state.enabled);
                if let Some(tray) = state.tray.as_mut() {
                    tray.update(icon, tip);
                }
            }
        }
    });
}

fn toggle_enabled() {
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            state.enabled = !state.enabled;
            set_hook_state(state.enabled, state.config.clone());
            apply_to_all(&state.config, state.enabled);
            let (icon, tip) = make_tray_visual(state.enabled);
            if let Some(tray) = state.tray.as_mut() {
                tray.update(icon, tip);
            }
        }
    });
}

fn show_context_menu() {
    let (hwnd, cfg_path, enabled) = STATE.with(|s| {
        let borrow = s.borrow();
        let state = borrow.as_ref().unwrap();
        (state.hwnd, state.config_path.clone(), state.enabled)
    });

    let menu = vec![
        MenuItem::Action {
            id: CMD_TOGGLE,
            label: if enabled {
                "Enabled".to_string()
            } else {
                "Enable".to_string()
            },
            checked: enabled,
            enabled: true,
        },
        MenuItem::Action {
            id: CMD_REAPPLY,
            label: "Reapply to All Windows".to_string(),
            checked: false,
            enabled,
        },
        MenuItem::Separator,
        MenuItem::Action {
            id: CMD_RELOAD,
            label: "Reload Config".to_string(),
            checked: false,
            enabled: true,
        },
        MenuItem::Action {
            id: CMD_OPEN_CFG,
            label: "Open Config".to_string(),
            checked: false,
            enabled: true,
        },
        MenuItem::Separator,
        MenuItem::Action {
            id: CMD_EXIT,
            label: "Exit".to_string(),
            checked: false,
            enabled: true,
        },
    ];

    if let Some(cmd) = show_popup_menu(hwnd, &menu) {
        match cmd {
            CMD_TOGGLE => toggle_enabled(),
            CMD_REAPPLY => STATE.with(|s| {
                if let Some(state) = s.borrow().as_ref() {
                    apply_to_all(&state.config, state.enabled);
                }
            }),
            CMD_RELOAD => STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    if let (_, Ok(new_cfg)) = load_config() {
                        state.config = new_cfg.clone();
                        set_hook_state(state.enabled, new_cfg);
                        apply_to_all(&state.config, state.enabled);
                    }
                }
            }),
            CMD_OPEN_CFG => open_file_in_shell(&cfg_path),
            CMD_EXIT => unsafe {
                DestroyWindow(hwnd);
            },
            _ => {}
        }
    }
}

unsafe extern "system" fn daemon_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY_CALLBACK => {
            let ev = lparam as u32;
            if ev == WM_LBUTTONUP {
                toggle_enabled();
            } else if ev == WM_RBUTTONUP {
                show_context_menu();
            }
            0
        }
        WM_SETTINGCHANGE => {
            if is_immersive_color_change(lparam) {
                refresh_tray();
            }
            0
        }
        WM_THEMECHANGED => {
            refresh_tray();
            0
        }
        WM_DESTROY => {
            uninstall_hooks();
            let taken = STATE.with(|s| s.borrow_mut().take());
            if let Some(mut state) = taken {
                if state.config.restore_on_exit && state.enabled {
                    apply_to_all(&state.config, false);
                }
                drop(state.tray.take());
            }
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => {
            if msg != 0 && msg == TASKBAR_CREATED_MSG.with(|m| m.get()) {
                STATE.with(|s| {
                    if let Ok(borrow) = s.try_borrow() {
                        if let Some(state) = borrow.as_ref() {
                            if let Some(tray) = state.tray.as_ref() {
                                tray.re_add();
                            }
                        }
                    }
                });
                return 0;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn main() {
    enable_per_monitor_dpi();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h" || a == "help") {
        attach_parent_console();
        cli_println(
            "NoRoundedCorners - Lightweight 0-VRAM Windows 11 DWM corner disabler\n\
             \n\
             Usage:\n\
               NoRoundedCorners          Run resident WinEvent watcher + tray icon\n\
               NoRoundedCorners --help   Show this help",
        );
        return;
    }

    let Some(_instance) = SingleInstance::acquire("Local\\DesktopUtils_NoRoundedCorners") else {
        return;
    };

    let (config_path, cfg_res) = load_config();
    let cfg = cfg_res.unwrap_or_default();

    let hinst = unsafe { GetModuleHandleW(null()) };
    let class_name = to_wide(WND_CLASS);
    let title = to_wide("No Rounded Corners");

    let app_icon = load_embedded_app_icon(hinst);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(daemon_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: app_icon,
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: app_icon,
    };
    unsafe {
        RegisterClassExW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    TASKBAR_CREATED_MSG.with(|m| m.set(register_taskbar_created(hwnd)));

    set_hook_state(true, cfg.clone());
    apply_to_all(&cfg, true);
    if !install_hooks() {
        unsafe {
            DestroyWindow(hwnd);
        }
        return;
    }

    let (icon, tip) = make_tray_visual(true);
    let tray = TrayIcon::new(hwnd, 1, icon, tip);

    STATE.with(|s| {
        *s.borrow_mut() = Some(AppState {
            hwnd,
            config_path,
            config: cfg,
            enabled: true,
            tray: Some(tray),
        });
    });

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
