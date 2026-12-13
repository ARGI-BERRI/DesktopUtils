use std::cell::RefCell;
use std::mem::size_of;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND, DWMWCP_ROUNDSMALL,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, EnumWindows, GA_ROOT, GetAncestor, GetClassNameW,
    GetWindowThreadProcessId, IsWindowVisible, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};
use windows_sys::core::BOOL;

use wincommon::utf16::from_wide_slice;

use crate::config::{Config, CornerPreference};

const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const OBJID_WINDOW: i32 = 0;

thread_local! {
    static HOOK_CONFIG: RefCell<Option<Config>> = const { RefCell::new(None) };
    static HOOK_ENABLED: RefCell<bool> = const { RefCell::new(true) };
    static EVENT_HOOKS: RefCell<Vec<HWINEVENTHOOK>> = const { RefCell::new(Vec::new()) };
}

pub fn set_hook_state(enabled: bool, config: Config) {
    HOOK_ENABLED.with(|e| *e.borrow_mut() = enabled);
    HOOK_CONFIG.with(|c| *c.borrow_mut() = Some(config));
}

fn pref_to_dwm(pref: CornerPreference) -> i32 {
    match pref {
        CornerPreference::DoNotRound => DWMWCP_DONOTROUND,
        CornerPreference::Small => DWMWCP_ROUNDSMALL,
    }
}

fn should_skip_window(hwnd: HWND, cfg: &Config) -> bool {
    if hwnd.is_null() {
        return true;
    }
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return true;
        }
        if GetAncestor(hwnd, GA_ROOT) != hwnd {
            return true;
        }
    }

    if !cfg.exclude_classes.is_empty() {
        let mut cls_buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32) };
        if len > 0 {
            let cls = from_wide_slice(&cls_buf[..len as usize]);
            if cfg.exclude_classes.iter().any(|c| c == &cls) {
                return true;
            }
        }
    }

    if !cfg.exclude_processes.is_empty() {
        if let Some(exe_name) = window_process_basename(hwnd) {
            if cfg
                .exclude_processes
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&exe_name))
            {
                return true;
            }
        }
    }

    false
}

fn window_process_basename(hwnd: HWND) -> Option<String> {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc_handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(proc_handle);
        if ok == 0 || len == 0 {
            return None;
        }
        let full = from_wide_slice(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .and_then(|s| s.to_str())
            .map(ToString::to_string)
    }
}

fn set_window_corner(hwnd: HWND, dwm_pref: i32) {
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &dwm_pref as *const i32 as *const _,
            size_of::<i32>() as u32,
        );
    }
}

pub fn apply_to_window(hwnd: HWND, cfg: &Config, enabled: bool) {
    if should_skip_window(hwnd, cfg) {
        return;
    }
    let val = if enabled {
        pref_to_dwm(cfg.preference)
    } else {
        DWMWCP_DEFAULT
    };
    set_window_corner(hwnd, val);
}

struct EnumCtx<'a> {
    cfg: &'a Config,
    enabled: bool,
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &*(lparam as *const EnumCtx<'_>) };
    apply_to_window(hwnd, ctx.cfg, ctx.enabled);
    1
}

pub fn apply_to_all(cfg: &Config, enabled: bool) {
    let ctx = EnumCtx { cfg, enabled };
    unsafe {
        EnumWindows(Some(enum_windows_proc), &ctx as *const EnumCtx<'_> as LPARAM);
    }
}

pub fn install_hooks() -> bool {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let ranges = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW),
        (EVENT_OBJECT_UNCLOAKED, EVENT_OBJECT_UNCLOAKED),
    ];

    let mut hooks = Vec::with_capacity(ranges.len());
    for (min_ev, max_ev) in ranges {
        let h = unsafe {
            SetWinEventHook(
                min_ev,
                max_ev,
                null_mut(),
                Some(win_event_proc),
                0,
                0,
                flags,
            )
        };
        if !h.is_null() {
            hooks.push(h);
        }
    }

    let ok = !hooks.is_empty();
    EVENT_HOOKS.with(|list| *list.borrow_mut() = hooks);
    ok
}

pub fn uninstall_hooks() {
    EVENT_HOOKS.with(|list| {
        for h in list.borrow_mut().drain(..) {
            unsafe {
                UnhookWinEvent(h);
            }
        }
    });
}

unsafe extern "system" fn win_event_proc(
    _hwineventhook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    if id_object != OBJID_WINDOW || id_child != 0 || hwnd.is_null() {
        return;
    }
    let enabled = HOOK_ENABLED.with(|e| *e.borrow());
    if !enabled {
        return;
    }
    HOOK_CONFIG.with(|c| {
        if let Some(cfg) = c.borrow().as_ref() {
            apply_to_window(hwnd, cfg, true);
        }
    });
}
