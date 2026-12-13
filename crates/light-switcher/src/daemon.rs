use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HICON,
    KillTimer, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PostQuitMessage,
    RegisterClassExW, SetTimer, TranslateMessage, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP,
    WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_THEMECHANGED, WM_TIMER, WM_TIMECHANGE,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use wincommon::config::open_file_in_shell;
use wincommon::hotkey::parse_hotkey;
use wincommon::single_instance::SingleInstance;
use wincommon::tray::{
    IconGlyph, MenuItem, TrayIcon, WM_TRAY_CALLBACK, create_tray_icon, is_immersive_color_change,
    load_embedded_app_icon, register_taskbar_created, show_popup_menu,
};
use wincommon::utf16::to_wide;

use crate::config::{Config, ScheduleMode, load_config, parse_hhmm};
use crate::solar::{LocalClock, compute_sunrise_sunset, current_local_clock};
use crate::theme::{Theme, apply_theme, read_theme_state, run_hook_command};

const WND_CLASS: &str = "DesktopUtils_LightSwitcher_Daemon";
const TIMER_CHECK_ID: usize = 1;
const TIMER_INTERVAL_MS: u32 = 60_000;
const HOTKEY_TOGGLE_ID: i32 = 1;

const CMD_TOGGLE: u32 = 1001;
const CMD_LIGHT: u32 = 1002;
const CMD_DARK: u32 = 1003;
const CMD_SYNC_NOW: u32 = 1004;
const CMD_RELOAD: u32 = 1005;
const CMD_OPEN_CFG: u32 = 1006;
const CMD_EXIT: u32 = 1007;

struct DaemonState {
    hwnd: HWND,
    config_path: PathBuf,
    config: Config,
    tray: Option<TrayIcon>,
    hotkey_registered: bool,
    last_scheduled_theme: Option<Theme>,
}

thread_local! {
    static STATE: RefCell<Option<DaemonState>> = const { RefCell::new(None) };
    static TASKBAR_CREATED_MSG: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub fn compute_schedule(cfg: &Config, clock: &LocalClock) -> Option<(u16, u16, Theme)> {
    let (light_min, dark_min) = match cfg.mode {
        ScheduleMode::Fixed => {
            let l = parse_hhmm(&cfg.light_time).unwrap_or(7 * 60);
            let d = parse_hhmm(&cfg.dark_time).unwrap_or(19 * 60);
            (l, d)
        }
        ScheduleMode::Solar => {
            let (sr, ss) = compute_sunrise_sunset(
                clock.year,
                clock.month,
                clock.day,
                cfg.latitude,
                cfg.longitude,
                clock.utc_offset_min,
            )?;
            let l = (sr as i32 + cfg.sunrise_offset_min).clamp(0, 1439) as u16;
            let d = (ss as i32 + cfg.sunset_offset_min).clamp(0, 1439) as u16;
            (l, d)
        }
    };

    let now = clock.minute_of_day;
    let is_light = if light_min <= dark_min {
        now >= light_min && now < dark_min
    } else {
        now >= light_min || now < dark_min
    };

    let theme = if is_light { Theme::Light } else { Theme::Dark };
    Some((light_min, dark_min, theme))
}

fn tray_visual_for(theme: Theme, cfg: &Config, clock: &LocalClock) -> (HICON, String) {
    let icon = match theme {
        Theme::Light => create_tray_icon(IconGlyph::Sun),
        Theme::Dark => create_tray_icon(IconGlyph::Moon),
    };
    let tip = if let Some((l, d, _)) = compute_schedule(cfg, clock) {
        format!(
            "Light Switcher: {} (Light {:02}:{:02} / Dark {:02}:{:02})",
            theme.as_str(),
            l / 60,
            l % 60,
            d / 60,
            d % 60
        )
    } else {
        format!("Light Switcher: {}", theme.as_str())
    };
    (icon, tip)
}

/// Switches theme without holding any `STATE` RefCell borrow across `apply_theme`
/// (which broadcasts `WM_SETTINGCHANGE` synchronously back into `daemon_wndproc`).
fn switch_to_theme(target: Theme) {
    let params = STATE.with(|s| {
        let Ok(borrow) = s.try_borrow() else {
            return None;
        };
        borrow.as_ref().map(|state| {
            let cmd = match target {
                Theme::Light => state.config.on_light_cmd.clone(),
                Theme::Dark => state.config.on_dark_cmd.clone(),
            };
            (
                state.config.apply_to_apps,
                state.config.apply_to_system,
                cmd,
            )
        })
    });

    let Some((apply_apps, apply_sys, cmd)) = params else {
        return;
    };

    if apply_theme(target, apply_apps, apply_sys).is_ok() {
        run_hook_command(&cmd);
        refresh_tray_visual_safe(Some(target));
    }
}

fn refresh_tray_visual_safe(known_theme: Option<Theme>) {
    let theme = known_theme.unwrap_or_else(|| read_theme_state().effective_theme());
    let clock = current_local_clock();
    STATE.with(|s| {
        if let Ok(mut borrow) = s.try_borrow_mut() {
            if let Some(state) = borrow.as_mut() {
                let (icon, tip) = tray_visual_for(theme, &state.config, &clock);
                if let Some(tray) = state.tray.as_mut() {
                    tray.update(icon, &tip);
                }
            }
        }
    });
}

fn register_toggle_hotkey(state: &mut DaemonState) {
    if state.hotkey_registered {
        unsafe {
            UnregisterHotKey(state.hwnd, HOTKEY_TOGGLE_ID);
        }
        state.hotkey_registered = false;
    }
    if state.config.hotkey.trim().is_empty() {
        return;
    }
    if let Ok((mods, vk)) = parse_hotkey(&state.config.hotkey) {
        let ok = unsafe { RegisterHotKey(state.hwnd, HOTKEY_TOGGLE_ID, mods, vk) };
        state.hotkey_registered = ok != 0;
    }
}

fn check_schedule_safe(force: bool) {
    let clock = current_local_clock();
    let decision = STATE.with(|s| {
        let Ok(mut borrow) = s.try_borrow_mut() else {
            return None;
        };
        let state = borrow.as_mut()?;
        let (_, _, expected) = compute_schedule(&state.config, &clock)?;
        if force || state.last_scheduled_theme != Some(expected) {
            state.last_scheduled_theme = Some(expected);
            Some(expected)
        } else {
            None
        }
    });

    let Some(expected) = decision else {
        return;
    };

    let current = read_theme_state().effective_theme();
    if force || current != expected {
        switch_to_theme(expected);
    } else {
        refresh_tray_visual_safe(Some(current));
    }
}

pub fn run_daemon() -> i32 {
    let Some(_instance) = SingleInstance::acquire("Local\\DesktopUtils_LightSwitcher") else {
        return 0;
    };

    let (config_path, cfg_res) = load_config();
    let config = cfg_res.unwrap_or_default();

    let hinst = unsafe { GetModuleHandleW(null()) };
    let class_name = to_wide(WND_CLASS);
    let title = to_wide("Light Switcher Daemon");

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
        return 1;
    }

    TASKBAR_CREATED_MSG.with(|m| m.set(register_taskbar_created(hwnd)));

    let current = read_theme_state().effective_theme();
    let clock = current_local_clock();
    let (icon, tip) = tray_visual_for(current, &config, &clock);
    let tray = TrayIcon::new(hwnd, 1, icon, &tip);

    let sync_on_start = config.sync_on_start;
    let initial_scheduled = compute_schedule(&config, &clock).map(|(_, _, t)| t);
    let mut state = DaemonState {
        hwnd,
        config_path,
        config,
        tray: Some(tray),
        hotkey_registered: false,
        last_scheduled_theme: initial_scheduled,
    };
    register_toggle_hotkey(&mut state);

    STATE.with(|s| *s.borrow_mut() = Some(state));

    if sync_on_start {
        check_schedule_safe(true);
    }

    unsafe {
        SetTimer(hwnd, TIMER_CHECK_ID, TIMER_INTERVAL_MS, None);
    }

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    0
}

fn show_context_menu() {
    let Some((hwnd, cfg_path)) = STATE.with(|s| {
        let Ok(borrow) = s.try_borrow() else {
            return None;
        };
        borrow
            .as_ref()
            .map(|state| (state.hwnd, state.config_path.clone()))
    }) else {
        return;
    };
    let current = read_theme_state().effective_theme();

    let menu = vec![
        MenuItem::Action {
            id: CMD_TOGGLE,
            label: "Toggle Light / Dark".to_string(),
            checked: false,
            enabled: true,
        },
        MenuItem::Action {
            id: CMD_LIGHT,
            label: "Switch to Light".to_string(),
            checked: current == Theme::Light,
            enabled: true,
        },
        MenuItem::Action {
            id: CMD_DARK,
            label: "Switch to Dark".to_string(),
            checked: current == Theme::Dark,
            enabled: true,
        },
        MenuItem::Separator,
        MenuItem::Action {
            id: CMD_SYNC_NOW,
            label: "Sync Schedule Now".to_string(),
            checked: false,
            enabled: true,
        },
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
            CMD_TOGGLE => {
                let next = read_theme_state().effective_theme().flipped();
                switch_to_theme(next);
            }
            CMD_LIGHT => switch_to_theme(Theme::Light),
            CMD_DARK => switch_to_theme(Theme::Dark),
            CMD_SYNC_NOW => check_schedule_safe(true),
            CMD_RELOAD => {
                let (_, res) = load_config();
                if let Ok(new_cfg) = res {
                    STATE.with(|s| {
                        if let Ok(mut borrow) = s.try_borrow_mut() {
                            if let Some(state) = borrow.as_mut() {
                                state.config = new_cfg;
                                register_toggle_hotkey(state);
                            }
                        }
                    });
                    check_schedule_safe(true);
                }
            }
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
                let next = read_theme_state().effective_theme().flipped();
                switch_to_theme(next);
            } else if ev == WM_RBUTTONUP {
                show_context_menu();
            }
            0
        }
        WM_HOTKEY => {
            if wparam as i32 == HOTKEY_TOGGLE_ID {
                let next = read_theme_state().effective_theme().flipped();
                switch_to_theme(next);
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_CHECK_ID {
                check_schedule_safe(false);
            }
            0
        }
        WM_TIMECHANGE => {
            check_schedule_safe(true);
            0
        }
        WM_POWERBROADCAST => {
            let ev = wparam as u32;
            if ev == PBT_APMRESUMEAUTOMATIC || ev == PBT_APMRESUMESUSPEND {
                check_schedule_safe(false);
            }
            0
        }
        WM_SETTINGCHANGE => {
            if is_immersive_color_change(lparam) {
                refresh_tray_visual_safe(None);
            }
            0
        }
        WM_THEMECHANGED => {
            refresh_tray_visual_safe(None);
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_CHECK_ID);
            }
            let taken = STATE.with(|s| s.borrow_mut().take());
            if let Some(mut state) = taken {
                if state.hotkey_registered {
                    unsafe {
                        UnregisterHotKey(hwnd, HOTKEY_TOGGLE_ID);
                    }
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
