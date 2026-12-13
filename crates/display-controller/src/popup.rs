use std::cell::RefCell;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::mpsc::Sender;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect, FrameRect, HFONT,
    InvalidateRect, PAINTSTRUCT, PS_SOLID, RoundRect, SRCCOPY, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect,
    GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IDC_HAND, LoadCursorW, PostMessageW,
    RegisterClassExW, SPI_GETWORKAREA, SW_SHOW, SWP_NOACTIVATE, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, WA_INACTIVE, WM_ACTIVATE,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use wincommon::utf16::to_wide;

use crate::ddcci::MonitorSnapshot;

const POPUP_CLASS: &str = "DesktopUtils_DisplayController_Flyout";
pub const WM_POPUP_CLOSED: u32 = WM_APP + 20;
pub const WM_POPUP_EXPAND_CHANGED: u32 = WM_APP + 22;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    Brightness,
    Contrast,
}

#[derive(Debug, Clone)]
pub enum WorkerCmd {
    SetValue {
        monitor_index: usize,
        kind: ControlKind,
        value: u32,
    },
    SetAll {
        kind: ControlKind,
        value: u32,
    },
    AdjustAll {
        kind: ControlKind,
        delta: i32,
    },
    ApplyProfile {
        name: String,
    },
    RefreshSnapshot,
    Shutdown,
}

#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    card: u32,
    card_sync: u32,
    border: u32,
    border_sync: u32,
    text: u32,
    text_muted: u32,
    track_bg: u32,
    accent_bri: u32,
    accent_con: u32,
    thumb: u32,
    thumb_border: u32,
    btn_bg: u32,
    btn_hover: u32,
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn dark_palette() -> Palette {
    Palette {
        bg: rgb(28, 28, 32),
        card: rgb(40, 40, 46),
        card_sync: rgb(42, 46, 56),
        border: rgb(62, 62, 70),
        border_sync: rgb(88, 128, 196),
        text: rgb(242, 242, 246),
        text_muted: rgb(162, 162, 174),
        track_bg: rgb(66, 66, 76),
        accent_bri: rgb(245, 184, 65),
        accent_con: rgb(92, 168, 255),
        thumb: rgb(250, 250, 252),
        thumb_border: rgb(130, 130, 145),
        btn_bg: rgb(52, 52, 60),
        btn_hover: rgb(70, 70, 82),
    }
}

fn light_palette() -> Palette {
    Palette {
        bg: rgb(242, 243, 247),
        card: rgb(255, 255, 255),
        card_sync: rgb(244, 248, 255),
        border: rgb(216, 218, 226),
        border_sync: rgb(120, 168, 232),
        text: rgb(26, 26, 32),
        text_muted: rgb(104, 106, 118),
        track_bg: rgb(212, 214, 222),
        accent_bri: rgb(224, 142, 0),
        accent_con: rgb(0, 103, 192),
        thumb: rgb(255, 255, 255),
        thumb_border: rgb(132, 136, 148),
        btn_bg: rgb(228, 230, 238),
        btn_hover: rgb(210, 214, 224),
    }
}

fn is_windows_dark_theme() -> bool {
    let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let mut hkey: HKEY = null_mut();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if status != ERROR_SUCCESS {
        return true;
    }
    let name = to_wide("AppsUseLightTheme");
    let mut ty: u32 = 0;
    let mut val: u32 = 0;
    let mut size: u32 = size_of::<u32>() as u32;
    let q = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            null(),
            &mut ty,
            &mut val as *mut u32 as *mut u8,
            &mut size,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    if q == ERROR_SUCCESS && ty == REG_DWORD {
        val == 0
    } else {
        true
    }
}

#[derive(Clone, Copy)]
enum TargetScope {
    All,
    Monitor(usize),
}

struct SliderItem {
    scope: TargetScope,
    kind: ControlKind,
    label: &'static str,
    value: u32,
    row_rect: RECT,
    track_rect: RECT,
}

struct CardBlock {
    title: String,
    is_sync: bool,
    rect: RECT,
    sliders: Vec<usize>,
}

enum ButtonAction {
    Profile(String),
    Refresh,
}

struct HeaderButton {
    label: String,
    rect: RECT,
    action: ButtonAction,
}

struct FlyoutState {
    owner: HWND,
    tx: Sender<WorkerCmd>,
    dpi: u32,
    palette: Palette,
    font_title: HFONT,
    font_bold: HFONT,
    font_regular: HFONT,
    snapshots: Vec<MonitorSnapshot>,
    individual_expanded: bool,
    width: i32,
    height: i32,
    header_rect: RECT,
    buttons: Vec<HeaderButton>,
    toggle_rect: Option<RECT>,
    toggle_count: usize,
    cards: Vec<CardBlock>,
    sliders: Vec<SliderItem>,
    dragging_slider: Option<usize>,
    hover_slider: Option<usize>,
    hover_button: Option<usize>,
    hover_toggle: bool,
    empty_message: Option<String>,
}

thread_local! {
    static CLASS_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

fn ensure_class() {
    CLASS_REGISTERED.with(|reg| {
        if !*reg.borrow() {
            let hinst = unsafe { GetModuleHandleW(null()) };
            let class_name = to_wide(POPUP_CLASS);
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(popup_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: null_mut(),
            };
            unsafe {
                RegisterClassExW(&wc);
            }
            *reg.borrow_mut() = true;
        }
    });
}

fn scale(val: i32, dpi: u32) -> i32 {
    (val * dpi as i32 + 48) / 96
}

fn make_rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn pt_in_rect(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn make_font(height: i32, weight: i32) -> HFONT {
    let face = to_wide("Segoe UI");
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            5, // CLEARTYPE_QUALITY
            0,
            face.as_ptr(),
        )
    }
}

fn reposition_window(hwnd: HWND, width: i32, height: i32, dpi: u32) {
    let mut work_area = make_rect(0, 0, 1280, 720);
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work_area as *mut _ as *mut _, 0);
        let x = work_area.right - width - scale(12, dpi);
        let y_pos = work_area.bottom - height - scale(12, dpi);
        SetWindowPos(hwnd, HWND_TOPMOST, x, y_pos, width, height, SWP_NOACTIVATE);
    }
}

/// Creates and shows the double-buffered pure-GDI flyout popup (0 MB VRAM).
pub fn open_popup(
    owner: HWND,
    snapshots: &[MonitorSnapshot],
    profiles: &[String],
    individual_expanded: bool,
    tx: Sender<WorkerCmd>,
) -> HWND {
    ensure_class();

    let hinst = unsafe { GetModuleHandleW(null()) };
    let class_name = to_wide(POPUP_CLASS);
    let title = to_wide("Display Controller");

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            380,
            200,
            owner,
            null_mut(),
            hinst,
            null(),
        )
    };

    if hwnd.is_null() {
        return null_mut();
    }

    let dark = is_windows_dark_theme();
    let dark_val: i32 = i32::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const i32 as *const _,
            size_of::<i32>() as u32,
        );
    }

    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d == 0 { 96 } else { d }
    };
    let palette = if dark {
        dark_palette()
    } else {
        light_palette()
    };

    let mut state = build_initial_state(
        owner,
        tx,
        dpi,
        palette,
        snapshots,
        profiles,
        individual_expanded,
    );
    rebuild_cards_and_size(&mut state);
    let width = state.width;
    let height = state.height;

    unsafe {
        SetWindowLongPtrW(
            hwnd,
            -21, /* GWLP_USERDATA */
            Box::into_raw(state) as isize,
        );
    }

    reposition_window(hwnd, width, height, dpi);
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }

    hwnd
}

/// Updates slider values in an already-open popup after a background refresh/profile apply.
pub fn sync_popup_snapshots(hwnd: HWND, snapshots: &[MonitorSnapshot]) {
    if hwnd.is_null() {
        return;
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, -21) } as *mut FlyoutState;
    if ptr.is_null() {
        return;
    }
    let state = unsafe { &mut *ptr };
    if state.dragging_slider.is_some() {
        return;
    }

    state.snapshots = snapshots.to_vec();

    let ddcci: Vec<&MonitorSnapshot> = state
        .snapshots
        .iter()
        .filter(|m| m.brightness.is_some() || m.contrast.is_some())
        .collect();

    for slider in &mut state.sliders {
        match slider.scope {
            TargetScope::Monitor(idx) => {
                if let Some(m) = ddcci.iter().find(|m| m.index == idx)
                    && let Some(v) = match slider.kind {
                        ControlKind::Brightness => m.brightness,
                        ControlKind::Contrast => m.contrast,
                    }
                {
                    slider.value = v.min(100);
                }
            }
            TargetScope::All => {
                if let Some(avg) = average_kind(&ddcci, slider.kind) {
                    slider.value = avg;
                }
            }
        }
    }

    unsafe {
        InvalidateRect(hwnd, null(), 0);
    }
}

fn average_kind(monitors: &[&MonitorSnapshot], kind: ControlKind) -> Option<u32> {
    let mut sum = 0u32;
    let mut count = 0u32;
    for m in monitors {
        let val = match kind {
            ControlKind::Brightness => m.brightness,
            ControlKind::Contrast => m.contrast,
        };
        if let Some(v) = val {
            sum += v;
            count += 1;
        }
    }
    (sum + count / 2).checked_div(count)
}

fn build_initial_state(
    owner: HWND,
    tx: Sender<WorkerCmd>,
    dpi: u32,
    palette: Palette,
    snapshots: &[MonitorSnapshot],
    profiles: &[String],
    individual_expanded: bool,
) -> Box<FlyoutState> {
    let width = scale(390, dpi);
    let outer_pad = scale(14, dpi);
    let header_h = scale(30, dpi);
    let header_rect = make_rect(
        outer_pad,
        outer_pad,
        width - outer_pad,
        outer_pad + header_h,
    );

    let mut buttons = Vec::new();
    let mut bx = header_rect.right;
    let btn_h = scale(24, dpi);
    let btn_y = header_rect.top + (header_h - btn_h) / 2;
    let btn_gap = scale(6, dpi);

    let refresh_w = scale(58, dpi);
    bx -= refresh_w;
    buttons.push(HeaderButton {
        label: "Refresh".to_string(),
        rect: make_rect(bx, btn_y, bx + refresh_w, btn_y + btn_h),
        action: ButtonAction::Refresh,
    });

    for prof in profiles.iter().take(3).rev() {
        let bw = scale(48, dpi);
        bx -= btn_gap + bw;
        buttons.push(HeaderButton {
            label: prof.clone(),
            rect: make_rect(bx, btn_y, bx + bw, btn_y + btn_h),
            action: ButtonAction::Profile(prof.clone()),
        });
    }
    buttons.reverse();

    Box::new(FlyoutState {
        owner,
        tx,
        dpi,
        palette,
        font_title: make_font(scale(16, dpi), 600),
        font_bold: make_font(scale(13, dpi), 600),
        font_regular: make_font(scale(13, dpi), 400),
        snapshots: snapshots.to_vec(),
        individual_expanded,
        width,
        height: 120,
        header_rect,
        buttons,
        toggle_rect: None,
        toggle_count: 0,
        cards: Vec::new(),
        sliders: Vec::new(),
        dragging_slider: None,
        hover_slider: None,
        hover_button: None,
        hover_toggle: false,
        empty_message: None,
    })
}

fn rebuild_cards_and_size(state: &mut FlyoutState) {
    let dpi = state.dpi;
    let width = state.width;
    let outer_pad = scale(14, dpi);
    let card_pad_x = scale(12, dpi);
    let card_pad_y = scale(10, dpi);
    let gap = scale(10, dpi);
    let title_h = scale(20, dpi);
    let row_h = scale(28, dpi);
    let row_gap = scale(4, dpi);
    let label_w = scale(72, dpi);
    let val_w = scale(38, dpi);

    let ddcci: Vec<&MonitorSnapshot> = state
        .snapshots
        .iter()
        .filter(|m| m.brightness.is_some() || m.contrast.is_some())
        .collect();

    let mut y = state.header_rect.bottom + gap;
    let mut cards = Vec::new();
    let mut sliders = Vec::new();
    let mut toggle_rect = None;
    let mut toggle_count = 0usize;

    let mut add_card = |title: String,
                        is_sync: bool,
                        scope: TargetScope,
                        bri: Option<u32>,
                        con: Option<u32>,
                        y_cursor: &mut i32| {
        let rows = usize::from(bri.is_some()) + usize::from(con.is_some());
        if rows == 0 {
            return;
        }
        let card_left = outer_pad;
        let card_right = width - outer_pad;
        let card_top = *y_cursor;
        let card_h = card_pad_y * 2
            + title_h
            + scale(6, dpi)
            + (rows as i32) * row_h
            + ((rows as i32 - 1).max(0)) * row_gap;
        let card_bottom = card_top + card_h;

        let mut ry = card_top + card_pad_y + title_h + scale(6, dpi);
        let mut card_slider_indices = Vec::new();

        for (kind, label, val_opt) in [
            (ControlKind::Brightness, "Brightness", bri),
            (ControlKind::Contrast, "Contrast", con),
        ] {
            if let Some(val) = val_opt {
                let row_rect = make_rect(
                    card_left + card_pad_x,
                    ry,
                    card_right - card_pad_x,
                    ry + row_h,
                );
                let track_rect = make_rect(
                    row_rect.left + label_w,
                    ry,
                    row_rect.right - val_w - scale(6, dpi),
                    ry + row_h,
                );
                let idx = sliders.len();
                sliders.push(SliderItem {
                    scope,
                    kind,
                    label,
                    value: val.min(100),
                    row_rect,
                    track_rect,
                });
                card_slider_indices.push(idx);
                ry += row_h + row_gap;
            }
        }

        cards.push(CardBlock {
            title,
            is_sync,
            rect: make_rect(card_left, card_top, card_right, card_bottom),
            sliders: card_slider_indices,
        });
        *y_cursor = card_bottom + gap;
    };

    let empty_message = if ddcci.is_empty() {
        y += scale(48, dpi);
        Some("No DDC/CI monitors detected".to_string())
    } else if ddcci.len() == 1 {
        let mon = ddcci[0];
        add_card(
            format!("[{}] {}", mon.index, mon.description),
            false,
            TargetScope::Monitor(mon.index),
            mon.brightness,
            mon.contrast,
            &mut y,
        );
        None
    } else {
        let avg_b = average_kind(&ddcci, ControlKind::Brightness);
        let avg_c = average_kind(&ddcci, ControlKind::Contrast);
        add_card(
            format!("All Displays ({} Sync)", ddcci.len()),
            true,
            TargetScope::All,
            avg_b,
            avg_c,
            &mut y,
        );

        let bar_h = scale(26, dpi);
        toggle_rect = Some(make_rect(outer_pad, y, width - outer_pad, y + bar_h));
        toggle_count = ddcci.len();
        y += bar_h + gap;

        if state.individual_expanded {
            for mon in &ddcci {
                add_card(
                    format!("[{}] {}", mon.index, mon.description),
                    false,
                    TargetScope::Monitor(mon.index),
                    mon.brightness,
                    mon.contrast,
                    &mut y,
                );
            }
        }
        None
    };

    state.cards = cards;
    state.sliders = sliders;
    state.toggle_rect = toggle_rect;
    state.toggle_count = toggle_count;
    state.empty_message = empty_message;
    state.height = y - gap + outer_pad;
    state.hover_slider = None;
}

fn slider_value_from_x(track: &RECT, x: i32, dpi: u32) -> u32 {
    let thumb_r = scale(7, dpi);
    let start = track.left + thumb_r;
    let end = track.right - thumb_r;
    if end <= start {
        return 0;
    }
    let clamped = x.clamp(start, end);
    let pct = ((clamped - start) as i64 * 100 + (end - start) as i64 / 2) / (end - start) as i64;
    pct.clamp(0, 100) as u32
}

fn apply_slider_value(state: &mut FlyoutState, slider_idx: usize, new_val: u32) {
    let val = new_val.min(100);
    let (scope, kind) = {
        let s = &mut state.sliders[slider_idx];
        s.value = val;
        (s.scope, s.kind)
    };

    match scope {
        TargetScope::All => {
            for s in &mut state.sliders {
                if s.kind == kind {
                    s.value = val;
                }
            }
            for m in &mut state.snapshots {
                match kind {
                    ControlKind::Brightness if m.brightness.is_some() => m.brightness = Some(val),
                    ControlKind::Contrast if m.contrast.is_some() => m.contrast = Some(val),
                    _ => {}
                }
            }
            let _ = state.tx.send(WorkerCmd::SetAll { kind, value: val });
        }
        TargetScope::Monitor(monitor_index) => {
            for m in &mut state.snapshots {
                if m.index == monitor_index {
                    match kind {
                        ControlKind::Brightness if m.brightness.is_some() => {
                            m.brightness = Some(val);
                        }
                        ControlKind::Contrast if m.contrast.is_some() => {
                            m.contrast = Some(val);
                        }
                        _ => {}
                    }
                }
            }

            let ddcci: Vec<&MonitorSnapshot> = state
                .snapshots
                .iter()
                .filter(|m| m.brightness.is_some() || m.contrast.is_some())
                .collect();
            if let Some(avg) = average_kind(&ddcci, kind) {
                for s in &mut state.sliders {
                    if matches!(s.scope, TargetScope::All) && s.kind == kind {
                        s.value = avg;
                    }
                }
            }
            let _ = state.tx.send(WorkerCmd::SetValue {
                monitor_index,
                kind,
                value: val,
            });
        }
    }
}

fn paint_flyout(hwnd: HWND, state: &FlyoutState) {
    let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    let hdc_screen = unsafe { BeginPaint(hwnd, &mut ps) };
    if hdc_screen.is_null() {
        return;
    }

    let mut client = make_rect(0, 0, state.width, state.height);
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    let cw = (client.right - client.left).max(1);
    let ch = (client.bottom - client.top).max(1);

    unsafe {
        let mem_dc = CreateCompatibleDC(hdc_screen);
        let mem_bmp = CreateCompatibleBitmap(hdc_screen, cw, ch);
        let old_bmp = SelectObject(mem_dc, mem_bmp as _);
        SetBkMode(mem_dc, TRANSPARENT as i32);

        let p = state.palette;
        let bg_brush = CreateSolidBrush(p.bg);
        FillRect(mem_dc, &client, bg_brush);
        DeleteObject(bg_brush as _);

        let border_brush = CreateSolidBrush(p.border);
        FrameRect(mem_dc, &client, border_brush);
        DeleteObject(border_brush as _);

        // Header title
        let old_font = SelectObject(mem_dc, state.font_title as _);
        SetTextColor(mem_dc, p.text);
        let mut title_r = state.header_rect;
        if let Some(first_btn) = state.buttons.first() {
            title_r.right = (first_btn.rect.left - scale(8, state.dpi)).max(title_r.left);
        }
        let title_w = to_wide("Display Controller");
        DrawTextW(
            mem_dc,
            title_w.as_ptr(),
            -1,
            &mut title_r,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        // Header pill buttons
        SelectObject(mem_dc, state.font_regular as _);
        for (idx, btn) in state.buttons.iter().enumerate() {
            let hovered = state.hover_button == Some(idx);
            let fill = if hovered { p.btn_hover } else { p.btn_bg };
            let b_brush = CreateSolidBrush(fill);
            let b_pen = CreatePen(PS_SOLID, 1, p.border);
            let old_p = SelectObject(mem_dc, b_pen as _);
            let old_b = SelectObject(mem_dc, b_brush as _);
            let rad = scale(6, state.dpi);
            RoundRect(
                mem_dc,
                btn.rect.left,
                btn.rect.top,
                btn.rect.right,
                btn.rect.bottom,
                rad,
                rad,
            );
            SelectObject(mem_dc, old_b);
            SelectObject(mem_dc, old_p);
            DeleteObject(b_brush as _);
            DeleteObject(b_pen as _);

            SetTextColor(mem_dc, p.text);
            let mut tr = btn.rect;
            let lw = to_wide(&btn.label);
            DrawTextW(
                mem_dc,
                lw.as_ptr(),
                -1,
                &mut tr,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        if let Some(ref msg) = state.empty_message {
            SetTextColor(mem_dc, p.text_muted);
            let mut mr = make_rect(
                scale(16, state.dpi),
                state.header_rect.bottom + scale(12, state.dpi),
                cw - scale(16, state.dpi),
                ch - scale(12, state.dpi),
            );
            let mw = to_wide(msg);
            DrawTextW(
                mem_dc,
                mw.as_ptr(),
                -1,
                &mut mr,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        // Cards
        let card_rad = scale(8, state.dpi);
        let pad_x = scale(12, state.dpi);
        let pad_y = scale(10, state.dpi);
        let title_h = scale(20, state.dpi);

        for (card_idx, card) in state.cards.iter().enumerate() {
            let fill = if card.is_sync { p.card_sync } else { p.card };
            let bdr = if card.is_sync {
                p.border_sync
            } else {
                p.border
            };
            let c_brush = CreateSolidBrush(fill);
            let c_pen = CreatePen(PS_SOLID, 1, bdr);
            let old_p = SelectObject(mem_dc, c_pen as _);
            let old_b = SelectObject(mem_dc, c_brush as _);
            RoundRect(
                mem_dc,
                card.rect.left,
                card.rect.top,
                card.rect.right,
                card.rect.bottom,
                card_rad,
                card_rad,
            );
            SelectObject(mem_dc, old_b);
            SelectObject(mem_dc, old_p);
            DeleteObject(c_brush as _);
            DeleteObject(c_pen as _);

            SelectObject(mem_dc, state.font_bold as _);
            SetTextColor(mem_dc, p.text);
            let mut tr = make_rect(
                card.rect.left + pad_x,
                card.rect.top + pad_y,
                card.rect.right - pad_x,
                card.rect.top + pad_y + title_h,
            );
            let tw = to_wide(&card.title);
            DrawTextW(
                mem_dc,
                tw.as_ptr(),
                -1,
                &mut tr,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );

            // Sliders inside card
            for &s_idx in &card.sliders {
                let s = &state.sliders[s_idx];
                SelectObject(mem_dc, state.font_regular as _);
                SetTextColor(mem_dc, p.text_muted);
                let mut lr = make_rect(
                    s.row_rect.left,
                    s.row_rect.top,
                    s.track_rect.left - scale(4, state.dpi),
                    s.row_rect.bottom,
                );
                let lw = to_wide(s.label);
                DrawTextW(
                    mem_dc,
                    lw.as_ptr(),
                    -1,
                    &mut lr,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );

                let thumb_r =
                    if state.dragging_slider == Some(s_idx) || state.hover_slider == Some(s_idx) {
                        scale(8, state.dpi)
                    } else {
                        scale(7, state.dpi)
                    };
                let bar_h = scale(4, state.dpi).max(2);
                let cy = (s.track_rect.top + s.track_rect.bottom) / 2;
                let bar_top = cy - bar_h / 2;
                let bar_bottom = bar_top + bar_h;
                let start_x = s.track_rect.left + thumb_r;
                let end_x = s.track_rect.right - thumb_r;
                let span = (end_x - start_x).max(1);
                let fill_x = start_x + (span * s.value as i32) / 100;

                let track_brush = CreateSolidBrush(p.track_bg);
                let track_pen = CreatePen(PS_SOLID, 1, p.track_bg);
                let op = SelectObject(mem_dc, track_pen as _);
                let ob = SelectObject(mem_dc, track_brush as _);
                RoundRect(mem_dc, start_x, bar_top, end_x, bar_bottom, bar_h, bar_h);
                SelectObject(mem_dc, ob);
                SelectObject(mem_dc, op);
                DeleteObject(track_brush as _);
                DeleteObject(track_pen as _);

                let accent = match s.kind {
                    ControlKind::Brightness => p.accent_bri,
                    ControlKind::Contrast => p.accent_con,
                };
                if fill_x > start_x {
                    let acc_brush = CreateSolidBrush(accent);
                    let acc_pen = CreatePen(PS_SOLID, 1, accent);
                    let op = SelectObject(mem_dc, acc_pen as _);
                    let ob = SelectObject(mem_dc, acc_brush as _);
                    RoundRect(mem_dc, start_x, bar_top, fill_x, bar_bottom, bar_h, bar_h);
                    SelectObject(mem_dc, ob);
                    SelectObject(mem_dc, op);
                    DeleteObject(acc_brush as _);
                    DeleteObject(acc_pen as _);
                }

                let th_brush = CreateSolidBrush(p.thumb);
                let th_pen = CreatePen(PS_SOLID, 1, p.thumb_border);
                let op = SelectObject(mem_dc, th_pen as _);
                let ob = SelectObject(mem_dc, th_brush as _);
                Ellipse(
                    mem_dc,
                    fill_x - thumb_r,
                    cy - thumb_r,
                    fill_x + thumb_r,
                    cy + thumb_r,
                );
                SelectObject(mem_dc, ob);
                SelectObject(mem_dc, op);
                DeleteObject(th_brush as _);
                DeleteObject(th_pen as _);

                let dot_r = (thumb_r / 2).max(2);
                let dot_brush = CreateSolidBrush(accent);
                let dot_pen = CreatePen(PS_SOLID, 1, accent);
                let op = SelectObject(mem_dc, dot_pen as _);
                let ob = SelectObject(mem_dc, dot_brush as _);
                Ellipse(
                    mem_dc,
                    fill_x - dot_r,
                    cy - dot_r,
                    fill_x + dot_r,
                    cy + dot_r,
                );
                SelectObject(mem_dc, ob);
                SelectObject(mem_dc, op);
                DeleteObject(dot_brush as _);
                DeleteObject(dot_pen as _);

                SetTextColor(mem_dc, p.text);
                let mut vr = make_rect(
                    s.track_rect.right + scale(4, state.dpi),
                    s.row_rect.top,
                    s.row_rect.right,
                    s.row_rect.bottom,
                );
                let vw = to_wide(&format!("{}%", s.value));
                DrawTextW(
                    mem_dc,
                    vw.as_ptr(),
                    -1,
                    &mut vr,
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                );
            }

            // Draw the collapsible Individual Displays bar right after the Sync card (card_idx == 0)
            if card_idx == 0
                && let Some(t_rect) = state.toggle_rect
            {
                let fill = if state.hover_toggle {
                    p.btn_hover
                } else {
                    p.btn_bg
                };
                let t_brush = CreateSolidBrush(fill);
                let t_pen = CreatePen(PS_SOLID, 1, p.border);
                let op = SelectObject(mem_dc, t_pen as _);
                let ob = SelectObject(mem_dc, t_brush as _);
                let rad = scale(6, state.dpi);
                RoundRect(
                    mem_dc,
                    t_rect.left,
                    t_rect.top,
                    t_rect.right,
                    t_rect.bottom,
                    rad,
                    rad,
                );
                SelectObject(mem_dc, ob);
                SelectObject(mem_dc, op);
                DeleteObject(t_brush as _);
                DeleteObject(t_pen as _);

                SelectObject(mem_dc, state.font_regular as _);
                SetTextColor(mem_dc, p.text_muted);
                let arrow = if state.individual_expanded {
                    "▾"
                } else {
                    "▸"
                };
                let mut tr = make_rect(
                    t_rect.left + scale(10, state.dpi),
                    t_rect.top,
                    t_rect.right - scale(10, state.dpi),
                    t_rect.bottom,
                );
                let tw = to_wide(&format!(
                    "{arrow} Individual Displays ({})",
                    state.toggle_count
                ));
                DrawTextW(
                    mem_dc,
                    tw.as_ptr(),
                    -1,
                    &mut tr,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
            }
        }

        SelectObject(mem_dc, old_font);
        BitBlt(hdc_screen, 0, 0, cw, ch, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        DeleteObject(mem_bmp as _);
        DeleteDC(mem_dc);
        EndPaint(hwnd, &ps);
    }
}

fn lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam as u32 & 0xFFFF) as i16 as i32;
    let y = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn popup_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe {
        GetWindowLongPtrW(hwnd, -21 /* GWLP_USERDATA */)
    } as *mut FlyoutState;

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            if !ptr.is_null() {
                let state = unsafe { &*ptr };
                paint_flyout(hwnd, state);
                return 0;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETCURSOR => {
            if !ptr.is_null() {
                let state = unsafe { &*ptr };
                let mut pt = POINT { x: 0, y: 0 };
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
                    windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
                }
                let over_interactive = state
                    .buttons
                    .iter()
                    .any(|b| pt_in_rect(&b.rect, pt.x, pt.y))
                    || state
                        .toggle_rect
                        .as_ref()
                        .is_some_and(|r| pt_in_rect(r, pt.x, pt.y))
                    || state
                        .sliders
                        .iter()
                        .any(|s| pt_in_rect(&s.track_rect, pt.x, pt.y));
                let cur = unsafe {
                    LoadCursorW(
                        null_mut(),
                        if over_interactive {
                            IDC_HAND
                        } else {
                            IDC_ARROW
                        },
                    )
                };
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::SetCursor(cur);
                }
                return 1;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let (x, y) = lparam_xy(lparam);

                if let Some(btn) = state.buttons.iter().find(|b| pt_in_rect(&b.rect, x, y)) {
                    match &btn.action {
                        ButtonAction::Profile(name) => {
                            let _ = state
                                .tx
                                .send(WorkerCmd::ApplyProfile { name: name.clone() });
                        }
                        ButtonAction::Refresh => {
                            let _ = state.tx.send(WorkerCmd::RefreshSnapshot);
                        }
                    }
                    return 0;
                }

                if state
                    .toggle_rect
                    .as_ref()
                    .is_some_and(|r| pt_in_rect(r, x, y))
                {
                    state.individual_expanded = !state.individual_expanded;
                    rebuild_cards_and_size(state);
                    reposition_window(hwnd, state.width, state.height, state.dpi);
                    unsafe {
                        InvalidateRect(hwnd, null(), 0);
                        if !state.owner.is_null() {
                            PostMessageW(
                                state.owner,
                                WM_POPUP_EXPAND_CHANGED,
                                state.individual_expanded as usize,
                                0,
                            );
                        }
                    }
                    return 0;
                }

                if let Some(idx) = state
                    .sliders
                    .iter()
                    .position(|s| pt_in_rect(&s.track_rect, x, y))
                {
                    let val = slider_value_from_x(&state.sliders[idx].track_rect, x, state.dpi);
                    state.dragging_slider = Some(idx);
                    apply_slider_value(state, idx, val);
                    unsafe {
                        SetCapture(hwnd);
                        InvalidateRect(hwnd, null(), 0);
                    }
                    return 0;
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let (x, y) = lparam_xy(lparam);
                if let Some(idx) = state.dragging_slider {
                    let val = slider_value_from_x(&state.sliders[idx].track_rect, x, state.dpi);
                    if state.sliders[idx].value != val {
                        apply_slider_value(state, idx, val);
                        unsafe {
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                } else {
                    let new_btn = state.buttons.iter().position(|b| pt_in_rect(&b.rect, x, y));
                    let new_tgl = state
                        .toggle_rect
                        .as_ref()
                        .is_some_and(|r| pt_in_rect(r, x, y));
                    let new_sld = state
                        .sliders
                        .iter()
                        .position(|s| pt_in_rect(&s.track_rect, x, y));
                    if new_btn != state.hover_button
                        || new_tgl != state.hover_toggle
                        || new_sld != state.hover_slider
                    {
                        state.hover_button = new_btn;
                        state.hover_toggle = new_tgl;
                        state.hover_slider = new_sld;
                        unsafe {
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                if state.dragging_slider.is_some() {
                    state.dragging_slider = None;
                    unsafe {
                        ReleaseCapture();
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            if !ptr.is_null() {
                let state = unsafe { &mut *ptr };
                let sx = (lparam as u32 & 0xFFFF) as i16 as i32;
                let sy = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
                let mut pt = POINT { x: sx, y: sy };
                unsafe {
                    windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
                }
                if let Some(idx) = state
                    .sliders
                    .iter()
                    .position(|s| pt_in_rect(&s.row_rect, pt.x, pt.y))
                {
                    let delta_raw = ((wparam as u32 >> 16) as u16) as i16;
                    let step = if delta_raw > 0 { 5i32 } else { -5i32 };
                    let next = (state.sliders[idx].value as i32 + step).clamp(0, 100) as u32;
                    apply_slider_value(state, idx, next);
                    unsafe {
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            }
            0
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) == WA_INACTIVE as usize {
                unsafe {
                    DestroyWindow(hwnd);
                }
            }
            0
        }
        WM_KEYDOWN => {
            if wparam == VK_ESCAPE as usize {
                unsafe {
                    DestroyWindow(hwnd);
                }
                return 0;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            if !ptr.is_null() {
                unsafe {
                    SetWindowLongPtrW(hwnd, -21, 0);
                    let state = Box::from_raw(ptr);
                    if !state.font_title.is_null() {
                        DeleteObject(state.font_title as _);
                    }
                    if !state.font_bold.is_null() {
                        DeleteObject(state.font_bold as _);
                    }
                    if !state.font_regular.is_null() {
                        DeleteObject(state.font_regular as _);
                    }
                    if !state.owner.is_null() {
                        PostMessageW(state.owner, WM_POPUP_CLOSED, 0, 0);
                    }
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
