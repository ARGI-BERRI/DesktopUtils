#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod hook;
mod rules;

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_RMENU;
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

use crate::config::{Config, load_config, parse_compose_vk, persist_compose_key};
use crate::hook::{
    HookEngine, WM_COMPOSE_EMIT, WM_COMPOSE_STATE, flush_pending_emits, install_hook,
    uninstall_hook, with_engine,
};
use crate::rules::ComposeTrie;

const WND_CLASS: &str = "DesktopUtils_SpecialCharsComposer_Daemon";

const CMD_TOGGLE: u32 = 1001;
const CMD_RELOAD: u32 = 1002;
const CMD_OPEN_CFG: u32 = 1003;
const CMD_EXIT: u32 = 1004;
const CMD_KEY_BASE: u32 = 2000;

const COMPOSE_KEY_CHOICES: &[(&str, &str)] = &[
    ("ralt", "Right Alt (ralt)"),
    ("caps", "Caps Lock (caps)"),
    ("rctrl", "Right Ctrl (rctrl)"),
    ("apps", "Apps / Menu (apps)"),
    ("rwin", "Right Win (rwin)"),
    ("muhenkan", "Muhenkan / 無変換"),
    ("henkan", "Henkan / 変換"),
    ("pause", "Pause"),
    ("scroll", "Scroll Lock"),
];

struct AppState {
    hwnd: HWND,
    config_path: PathBuf,
    config: Config,
    tray: Option<TrayIcon>,
    composing: bool,
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
    static TASKBAR_CREATED_MSG: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn make_tray_visual(enabled: bool, composing: bool, compose_key: &str) -> (HICON, String) {
    if !enabled {
        (
            create_tray_icon(IconGlyph::ComposeDisabled),
            format!("Special Chars Composer [{compose_key}] (Disabled)"),
        )
    } else if composing {
        (
            create_tray_icon(IconGlyph::ComposeActive),
            format!("Special Chars Composer [{compose_key}] (Composing...)"),
        )
    } else {
        (
            create_tray_icon(IconGlyph::Compose),
            format!("Special Chars Composer [{compose_key}] (Active)"),
        )
    }
}

fn refresh_tray() {
    let enabled = with_engine(|e| e.is_enabled()).unwrap_or(true);
    STATE.with(|s| {
        if let Ok(mut borrow) = s.try_borrow_mut() {
            if let Some(state) = borrow.as_mut() {
                let (icon, tip) =
                    make_tray_visual(enabled, state.composing, &state.config.compose_key);
                if let Some(tray) = state.tray.as_mut() {
                    tray.update(icon, &tip);
                }
            }
        }
    });
}

fn show_context_menu() {
    let Some((hwnd, cfg_path, current_key)) = STATE.with(|s| {
        let Ok(borrow) = s.try_borrow() else {
            return None;
        };
        borrow.as_ref().map(|state| {
            (
                state.hwnd,
                state.config_path.clone(),
                state.config.compose_key.clone(),
            )
        })
    }) else {
        return;
    };
    let enabled = with_engine(|e| e.is_enabled()).unwrap_or(true);

    let key_items: Vec<MenuItem> = COMPOSE_KEY_CHOICES
        .iter()
        .enumerate()
        .map(|(i, (id_str, label))| MenuItem::Action {
            id: CMD_KEY_BASE + i as u32,
            label: (*label).to_string(),
            checked: current_key.eq_ignore_ascii_case(id_str),
            enabled: true,
        })
        .collect();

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
        MenuItem::Submenu {
            label: format!("Compose Key ({current_key})"),
            items: key_items,
        },
        MenuItem::Separator,
        MenuItem::Action {
            id: CMD_RELOAD,
            label: "Reload Rules & Config".to_string(),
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
            CMD_TOGGLE => {
                with_engine(|e| {
                    let next = !e.is_enabled();
                    e.set_enabled(next);
                });
                STATE.with(|s| {
                    if let Ok(mut borrow) = s.try_borrow_mut() {
                        if let Some(state) = borrow.as_mut() {
                            state.composing = false;
                        }
                    }
                });
                refresh_tray();
            }
            CMD_RELOAD => {
                let (_, res) = load_config();
                let cfg = res.unwrap_or_default();
                let vk = parse_compose_vk(&cfg.compose_key).unwrap_or(VK_RMENU as u32);
                let trie = ComposeTrie::build_default(&cfg.extra_rules_path);
                with_engine(|e| {
                    e.update_config(vk, cfg.timeout_ms, cfg.beep_on_invalid, trie);
                });
                STATE.with(|s| {
                    if let Ok(mut borrow) = s.try_borrow_mut() {
                        if let Some(state) = borrow.as_mut() {
                            state.config = cfg;
                            state.composing = false;
                        }
                    }
                });
                refresh_tray();
            }
            CMD_OPEN_CFG => open_file_in_shell(&cfg_path),
            CMD_EXIT => unsafe {
                DestroyWindow(hwnd);
            },
            id if id >= CMD_KEY_BASE => {
                let idx = (id - CMD_KEY_BASE) as usize;
                if let Some(&(key_name, _)) = COMPOSE_KEY_CHOICES.get(idx) {
                    if let Some(vk) = parse_compose_vk(key_name) {
                        persist_compose_key(&cfg_path, key_name);
                        let (timeout_ms, beep, extra) = STATE.with(|s| {
                            let mut borrow = s.borrow_mut();
                            let state = borrow.as_mut().unwrap();
                            state.config.compose_key = key_name.to_string();
                            state.composing = false;
                            (
                                state.config.timeout_ms,
                                state.config.beep_on_invalid,
                                state.config.extra_rules_path.clone(),
                            )
                        });
                        let trie = ComposeTrie::build_default(&extra);
                        with_engine(|e| {
                            e.update_config(vk, timeout_ms, beep, trie);
                        });
                        refresh_tray();
                    }
                }
            }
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
                with_engine(|e| {
                    let next = !e.is_enabled();
                    e.set_enabled(next);
                });
                STATE.with(|s| {
                    if let Ok(mut borrow) = s.try_borrow_mut() {
                        if let Some(state) = borrow.as_mut() {
                            state.composing = false;
                        }
                    }
                });
                refresh_tray();
            } else if ev == WM_RBUTTONUP {
                show_context_menu();
            }
            0
        }
        WM_COMPOSE_STATE => {
            let composing = wparam != 0;
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(state) = borrow.as_mut() {
                        state.composing = composing;
                    }
                }
            });
            refresh_tray();
            0
        }
        WM_COMPOSE_EMIT => {
            flush_pending_emits();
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
            uninstall_hook();
            let taken = STATE.with(|s| s.borrow_mut().take());
            if let Some(mut state) = taken {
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
            "SpecialCharsComposer - Lightweight 0-VRAM Latin/diacritic Compose key utility\n\
             \n\
             Usage:\n\
               SpecialCharsComposer          Run resident keyboard hook + tray icon\n\
               SpecialCharsComposer --help   Show this help",
        );
        return;
    }

    let Some(_instance) = SingleInstance::acquire("Local\\DesktopUtils_SpecialCharsComposer") else {
        return;
    };

    let (config_path, cfg_res) = load_config();
    let cfg = cfg_res.unwrap_or_default();
    let compose_vk = parse_compose_vk(&cfg.compose_key).unwrap_or(VK_RMENU as u32);
    let trie = ComposeTrie::build_default(&cfg.extra_rules_path);

    let hinst = unsafe { GetModuleHandleW(null()) };
    let class_name = to_wide(WND_CLASS);
    let title = to_wide("Special Chars Composer");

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

    let engine = HookEngine::new(
        hwnd,
        cfg.enabled_on_start,
        compose_vk,
        cfg.timeout_ms,
        cfg.beep_on_invalid,
        trie,
    );
    if !install_hook(engine) {
        unsafe {
            DestroyWindow(hwnd);
        }
        return;
    }

    let (icon, tip) = make_tray_visual(cfg.enabled_on_start, false, &cfg.compose_key);
    let tray = TrayIcon::new(hwnd, 1, icon, &tip);

    STATE.with(|s| {
        *s.borrow_mut() = Some(AppState {
            hwnd,
            config_path,
            config: cfg,
            tray: Some(tray),
            composing: false,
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
