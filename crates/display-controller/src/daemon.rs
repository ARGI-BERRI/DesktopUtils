use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, TranslateMessage, WM_APP, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_HOTKEY, WM_LBUTTONUP, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_THEMECHANGED,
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

use crate::config::{Config, load_config};
use crate::ddcci::{MonitorSnapshot, ValueChange, apply_monitor_changes, list_monitors};
use crate::popup::{
    ControlKind, WM_POPUP_CLOSED, WM_POPUP_EXPAND_CHANGED, WorkerCmd, open_popup,
    sync_popup_snapshots,
};

const WND_CLASS: &str = "DesktopUtils_DisplayController_Daemon";
const WM_SNAPSHOT_READY: u32 = WM_APP + 21;

const HK_BRI_UP: i32 = 1;
const HK_BRI_DOWN: i32 = 2;
const HK_CON_UP: i32 = 3;
const HK_CON_DOWN: i32 = 4;
const HK_TOGGLE_POPUP: i32 = 5;

const CMD_SLIDERS: u32 = 1001;
const CMD_REFRESH: u32 = 1002;
const CMD_RELOAD: u32 = 1003;
const CMD_OPEN_CFG: u32 = 1004;
const CMD_EXIT: u32 = 1005;
const CMD_PROFILE_BASE: u32 = 2000;

struct DaemonState {
    hwnd: HWND,
    config_path: PathBuf,
    config: Config,
    snapshots: Vec<MonitorSnapshot>,
    popup_hwnd: HWND,
    individual_expanded: bool,
    tx: Sender<WorkerCmd>,
    tray: Option<TrayIcon>,
    registered_hotkeys: Vec<i32>,
}

thread_local! {
    static STATE: RefCell<Option<DaemonState>> = const { RefCell::new(None) };
    static TASKBAR_CREATED_MSG: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

static SNAPSHOT_LOCK: std::sync::Mutex<Option<Vec<MonitorSnapshot>>> = std::sync::Mutex::new(None);

pub fn run_daemon() -> i32 {
    let Some(_instance) = SingleInstance::acquire("Local\\DesktopUtils_DisplayController") else {
        return 0;
    };

    let (config_path, cfg_res) = load_config();
    let config = cfg_res.unwrap_or_default();

    let hinst = unsafe { GetModuleHandleW(null()) };
    let class_name = to_wide(WND_CLASS);
    let title = to_wide("Display Controller Daemon");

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

    let (tx, rx) = mpsc::channel::<WorkerCmd>();
    let worker_config = config.clone();
    let hwnd_raw = hwnd as usize;
    let worker_handle = thread::spawn(move || worker_loop(hwnd_raw, rx, worker_config));

    let icon = create_tray_icon(IconGlyph::Sliders);
    let tray = TrayIcon::new(hwnd, 1, icon, "Display Controller");

    let expand_default = config.expand_individual;
    let initial_snapshots = list_monitors();
    let mut state = DaemonState {
        hwnd,
        config_path,
        config,
        snapshots: initial_snapshots,
        popup_hwnd: null_mut(),
        individual_expanded: expand_default,
        tx: tx.clone(),
        tray: Some(tray),
        registered_hotkeys: Vec::new(),
    };
    register_all_hotkeys(&mut state);

    STATE.with(|s| *s.borrow_mut() = Some(state));

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    let _ = tx.send(WorkerCmd::Shutdown);
    let _ = worker_handle.join();
    0
}

fn refresh_tray() {
    STATE.with(|s| {
        if let Ok(mut borrow) = s.try_borrow_mut() {
            if let Some(state) = borrow.as_mut() {
                if let Some(tray) = state.tray.as_mut() {
                    tray.update(create_tray_icon(IconGlyph::Sliders), "Display Controller");
                }
            }
        }
    });
}

fn worker_loop(hwnd_raw: usize, rx: Receiver<WorkerCmd>, mut config: Config) {
    let mut pending_sets: HashMap<(usize, u8), u32> = HashMap::new();
    let mut pending_all: HashMap<u8, u32> = HashMap::new();
    let mut last_event: Option<Instant> = None;

    loop {
        let has_pending = !pending_sets.is_empty() || !pending_all.is_empty();
        let timeout = if !has_pending {
            Duration::from_secs(3600)
        } else {
            Duration::from_millis(50)
        };

        match rx.recv_timeout(timeout) {
            Ok(cmd) => match cmd {
                WorkerCmd::Shutdown => break,
                WorkerCmd::SetValue {
                    monitor_index,
                    kind,
                    value,
                } => {
                    let k = match kind {
                        ControlKind::Brightness => 0,
                        ControlKind::Contrast => 1,
                    };
                    pending_all.remove(&k);
                    pending_sets.insert((monitor_index, k), value);
                    last_event = Some(Instant::now());
                }
                WorkerCmd::SetAll { kind, value } => {
                    let k = match kind {
                        ControlKind::Brightness => 0,
                        ControlKind::Contrast => 1,
                    };
                    pending_sets.retain(|&(_, sk), _| sk != k);
                    pending_all.insert(k, value);
                    last_event = Some(Instant::now());
                }
                WorkerCmd::AdjustAll { kind, delta } => {
                    let (b, c) = match kind {
                        ControlKind::Brightness => (Some(ValueChange::Delta(delta)), None),
                        ControlKind::Contrast => (None, Some(ValueChange::Delta(delta))),
                    };
                    apply_monitor_changes(None, b, c);
                    publish_snapshot(hwnd_raw);
                }
                WorkerCmd::ApplyProfile { name } => {
                    if let Some(prof) = config.profiles.get(&name) {
                        apply_profile_config(prof);
                        publish_snapshot(hwnd_raw);
                    }
                }
                WorkerCmd::RefreshSnapshot => {
                    let (_, res) = load_config();
                    if let Ok(new_cfg) = res {
                        config = new_cfg;
                    }
                    publish_snapshot(hwnd_raw);
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if let Some(t) = last_event {
            if (!pending_sets.is_empty() || !pending_all.is_empty())
                && t.elapsed() >= Duration::from_millis(45)
            {
                let batch_all = std::mem::take(&mut pending_all);
                let batch_sets = std::mem::take(&mut pending_sets);

                let all_bri = batch_all.get(&0).copied().map(ValueChange::Set);
                let all_con = batch_all.get(&1).copied().map(ValueChange::Set);
                if all_bri.is_some() || all_con.is_some() {
                    apply_monitor_changes(None, all_bri, all_con);
                }

                for ((idx, k), val) in batch_sets {
                    match k {
                        0 => {
                            apply_monitor_changes(Some(idx), Some(ValueChange::Set(val)), None);
                        }
                        _ => {
                            apply_monitor_changes(Some(idx), None, Some(ValueChange::Set(val)));
                        }
                    }
                }

                last_event = None;
                publish_snapshot(hwnd_raw);
            }
        }
    }
}

pub fn apply_profile_config(prof: &crate::config::ProfileConfig) -> usize {
    let mut updated = apply_monitor_changes(
        None,
        prof.brightness.map(ValueChange::Set),
        prof.contrast.map(ValueChange::Set),
    );
    for (idx_str, ov) in &prof.monitors {
        if let Ok(idx) = idx_str.parse::<usize>() {
            updated += apply_monitor_changes(
                Some(idx),
                ov.brightness.map(ValueChange::Set),
                ov.contrast.map(ValueChange::Set),
            );
        }
    }
    updated
}

fn publish_snapshot(hwnd_raw: usize) {
    let snap = list_monitors();
    if let Ok(mut guard) = SNAPSHOT_LOCK.lock() {
        *guard = Some(snap);
    }
    unsafe {
        PostMessageW(hwnd_raw as HWND, WM_SNAPSHOT_READY, 0, 0);
    }
}

fn register_all_hotkeys(state: &mut DaemonState) {
    for id in state.registered_hotkeys.drain(..) {
        unsafe {
            UnregisterHotKey(state.hwnd, id);
        }
    }

    let bindings = [
        (HK_BRI_UP, &state.config.hotkeys.brightness_up),
        (HK_BRI_DOWN, &state.config.hotkeys.brightness_down),
        (HK_CON_UP, &state.config.hotkeys.contrast_up),
        (HK_CON_DOWN, &state.config.hotkeys.contrast_down),
        (HK_TOGGLE_POPUP, &state.config.hotkeys.toggle_popup),
    ];

    for (id, spec) in bindings {
        if spec.trim().is_empty() {
            continue;
        }
        if let Ok((mods, vk)) = parse_hotkey(spec) {
            let ok = unsafe { RegisterHotKey(state.hwnd, id, mods, vk) };
            if ok != 0 {
                state.registered_hotkeys.push(id);
            }
        }
    }
}

fn toggle_slider_popup() {
    let info = STATE.with(|s| {
        let Ok(mut borrow) = s.try_borrow_mut() else {
            return None;
        };
        let state = borrow.as_mut()?;
        let old = state.popup_hwnd;
        state.popup_hwnd = null_mut();
        let profiles: Vec<String> = state.config.profiles.keys().cloned().collect();
        Some((
            old,
            state.hwnd,
            state.snapshots.clone(),
            profiles,
            state.individual_expanded,
            state.tx.clone(),
        ))
    });

    let Some((old_popup, owner, snapshots, profiles, expanded, tx)) = info else {
        return;
    };

    if !old_popup.is_null() {
        unsafe {
            DestroyWindow(old_popup);
        }
        return;
    }

    let popup = open_popup(owner, &snapshots, &profiles, expanded, tx);
    STATE.with(|s| {
        if let Ok(mut borrow) = s.try_borrow_mut() {
            if let Some(state) = borrow.as_mut() {
                state.popup_hwnd = popup;
            }
        }
    });
}

fn show_context_menu() {
    let Some((hwnd, profiles, cfg_path, tx)) = STATE.with(|s| {
        let Ok(borrow) = s.try_borrow() else {
            return None;
        };
        borrow.as_ref().map(|state| {
            let names: Vec<String> = state.config.profiles.keys().cloned().collect();
            (state.hwnd, names, state.config_path.clone(), state.tx.clone())
        })
    }) else {
        return;
    };

    let profile_items: Vec<MenuItem> = profiles
        .iter()
        .enumerate()
        .map(|(i, name)| MenuItem::Action {
            id: CMD_PROFILE_BASE + i as u32,
            label: name.clone(),
            checked: false,
            enabled: true,
        })
        .collect();

    let mut menu = vec![MenuItem::Action {
        id: CMD_SLIDERS,
        label: "Sliders...".to_string(),
        checked: false,
        enabled: true,
    }];

    if !profile_items.is_empty() {
        menu.push(MenuItem::Submenu {
            label: "Apply Profile".to_string(),
            items: profile_items,
        });
    }

    menu.extend([
        MenuItem::Action {
            id: CMD_REFRESH,
            label: "Refresh Monitors".to_string(),
            checked: false,
            enabled: true,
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
    ]);

    if let Some(cmd) = show_popup_menu(hwnd, &menu) {
        match cmd {
            CMD_SLIDERS => toggle_slider_popup(),
            CMD_REFRESH => {
                let _ = tx.send(WorkerCmd::RefreshSnapshot);
            }
            CMD_RELOAD => {
                STATE.with(|s| {
                    if let Ok(mut borrow) = s.try_borrow_mut() {
                        if let Some(state) = borrow.as_mut() {
                            if let (_, Ok(new_cfg)) = load_config() {
                                state.config = new_cfg;
                                register_all_hotkeys(state);
                            }
                        }
                    }
                });
                let _ = tx.send(WorkerCmd::RefreshSnapshot);
            }
            CMD_OPEN_CFG => open_file_in_shell(&cfg_path),
            CMD_EXIT => unsafe {
                DestroyWindow(hwnd);
            },
            id if id >= CMD_PROFILE_BASE => {
                let idx = (id - CMD_PROFILE_BASE) as usize;
                if let Some(name) = profiles.get(idx) {
                    let _ = tx.send(WorkerCmd::ApplyProfile { name: name.clone() });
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
                toggle_slider_popup();
            } else if ev == WM_RBUTTONUP {
                show_context_menu();
            }
            0
        }
        WM_POPUP_CLOSED => {
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(state) = borrow.as_mut() {
                        state.popup_hwnd = null_mut();
                    }
                }
            });
            0
        }
        WM_POPUP_EXPAND_CHANGED => {
            let expanded = wparam != 0;
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(state) = borrow.as_mut() {
                        state.individual_expanded = expanded;
                    }
                }
            });
            0
        }
        WM_SNAPSHOT_READY => {
            if let Ok(mut guard) = SNAPSHOT_LOCK.lock() {
                if let Some(snap) = guard.take() {
                    let popup = STATE.with(|s| {
                        let Ok(mut borrow) = s.try_borrow_mut() else {
                            return null_mut();
                        };
                        if let Some(state) = borrow.as_mut() {
                            state.snapshots = snap.clone();
                            state.popup_hwnd
                        } else {
                            null_mut()
                        }
                    });
                    if !popup.is_null() {
                        sync_popup_snapshots(popup, &snap);
                    }
                }
            }
            0
        }
        WM_DISPLAYCHANGE => {
            STATE.with(|s| {
                if let Ok(borrow) = s.try_borrow() {
                    if let Some(state) = borrow.as_ref() {
                        let _ = state.tx.send(WorkerCmd::RefreshSnapshot);
                    }
                }
            });
            0
        }
        WM_HOTKEY => {
            let id = wparam as i32;
            if id == HK_TOGGLE_POPUP {
                toggle_slider_popup();
            } else {
                STATE.with(|s| {
                    if let Ok(borrow) = s.try_borrow() {
                        if let Some(state) = borrow.as_ref() {
                            let step = state.config.step.clamp(1, 100) as i32;
                            let cmd = match id {
                                HK_BRI_UP => Some(WorkerCmd::AdjustAll {
                                    kind: ControlKind::Brightness,
                                    delta: step,
                                }),
                                HK_BRI_DOWN => Some(WorkerCmd::AdjustAll {
                                    kind: ControlKind::Brightness,
                                    delta: -step,
                                }),
                                HK_CON_UP => Some(WorkerCmd::AdjustAll {
                                    kind: ControlKind::Contrast,
                                    delta: step,
                                }),
                                HK_CON_DOWN => Some(WorkerCmd::AdjustAll {
                                    kind: ControlKind::Contrast,
                                    delta: -step,
                                }),
                                _ => None,
                            };
                            if let Some(c) = cmd {
                                let _ = state.tx.send(c);
                            }
                        }
                    }
                });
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
            let taken = STATE.with(|s| s.borrow_mut().take());
            if let Some(mut state) = taken {
                if !state.popup_hwnd.is_null() {
                    unsafe {
                        DestroyWindow(state.popup_hwnd);
                    }
                }
                for id in state.registered_hotkeys.drain(..) {
                    unsafe {
                        UnregisterHotKey(hwnd, id);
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
