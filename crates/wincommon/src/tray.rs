use std::mem::size_of;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HINSTANCE, HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, HBITMAP,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreateIconIndirect, CreatePopupMenu, DestroyIcon,
    DestroyMenu, GetCursorPos, GetSystemMetrics, HICON, HMENU, ICONINFO, LoadIconW, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSGFLT_ALLOW, PostMessageW,
    RegisterWindowMessageW, SM_CXSMICON, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_NULL,
};

use crate::icon_art::render_rgba;
pub use crate::icon_art::{IconGlyph, IconSurface};
use crate::utf16::{from_wide_slice, to_wide};

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;

const PERSONALIZE_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

/// Registers the `TaskbarCreated` broadcast message so tray icons can be restored
/// whenever `explorer.exe` restarts.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn register_taskbar_created(hwnd: HWND) -> u32 {
    let msg_name = to_wide("TaskbarCreated");
    unsafe {
        let msg = RegisterWindowMessageW(msg_name.as_ptr());
        if msg != 0 && !hwnd.is_null() {
            let _ = ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, null_mut());
        }
        msg
    }
}

/// Returns `true` when Windows 11 system/taskbar UI uses Light theme (`SystemUsesLightTheme != 0`).
pub fn is_system_light_theme() -> bool {
    let subkey = to_wide(PERSONALIZE_SUBKEY);
    let mut hkey: HKEY = null_mut();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if status != ERROR_SUCCESS {
        return false;
    }

    let wname = to_wide("SystemUsesLightTheme");
    let mut ty: u32 = 0;
    let mut val: u32 = 0;
    let mut size: u32 = size_of::<u32>() as u32;
    let qstatus = unsafe {
        RegQueryValueExW(
            hkey,
            wname.as_ptr(),
            null(),
            &mut ty,
            &mut val as *mut u32 as *mut u8,
            &mut size,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }

    qstatus == ERROR_SUCCESS && ty == REG_DWORD && val != 0
}

/// Returns the appropriate `IconSurface` matching the current Windows taskbar theme.
pub fn current_tray_surface() -> IconSurface {
    if is_system_light_theme() {
        IconSurface::LightTaskbar
    } else {
        IconSurface::DarkTaskbar
    }
}

/// Safely checks whether a `WM_SETTINGCHANGE` `lparam` represents `"ImmersiveColorSet"` (or null).
pub fn is_immersive_color_change(lparam: isize) -> bool {
    if lparam == 0 {
        return true;
    }
    let ptr = lparam as *const u16;
    let mut len = 0usize;
    unsafe {
        while len < 64 && *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        from_wide_slice(slice) == "ImmersiveColorSet"
    }
}

/// Returns the native small icon dimension (`SM_CXSMICON`), clamped to `16..=64`.
pub fn system_tray_icon_size() -> u32 {
    let raw = unsafe { GetSystemMetrics(SM_CXSMICON) };
    if raw <= 0 {
        32
    } else {
        (raw as u32).clamp(16, 64)
    }
}

/// Loads the embedded executable icon resource (`ID = 1`) for `WNDCLASSEXW.hIcon` / `hIconSm`.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn load_embedded_app_icon(hinstance: HINSTANCE) -> HICON {
    unsafe { LoadIconW(hinstance, std::ptr::without_provenance::<u16>(1)) }
}

/// Creates a DPI-scaled, anti-aliased tray `HICON` adapting to the current Windows taskbar theme.
pub fn create_tray_icon(glyph: IconGlyph) -> HICON {
    create_tray_icon_for_surface(glyph, current_tray_surface())
}

/// Creates a DPI-scaled, anti-aliased tray `HICON` for an explicit `IconSurface`.
pub fn create_tray_icon_for_surface(glyph: IconGlyph, surface: IconSurface) -> HICON {
    let size = system_tray_icon_size();
    create_icon_from_rgba(glyph, surface, size)
}

fn create_icon_from_rgba(glyph: IconGlyph, surface: IconSurface, size: u32) -> HICON {
    let rgba = render_rgba(glyph, surface, size);

    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = size as i32;
    bmi.bmiHeader.biHeight = size as i32; // positive = bottom-up DIB
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut dib_bits: *mut core::ffi::c_void = null_mut();
    let hbm_color: HBITMAP = unsafe {
        CreateDIBSection(
            null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut dib_bits,
            null_mut(),
            0,
        )
    };
    if hbm_color.is_null() || dib_bits.is_null() {
        if !hbm_color.is_null() {
            unsafe {
                DeleteObject(hbm_color);
            }
        }
        return null_mut();
    }

    // Write bottom-up BGRA pixels into the DIB section.
    let dst =
        unsafe { std::slice::from_raw_parts_mut(dib_bits as *mut u8, (size * size * 4) as usize) };
    for y in 0..size {
        let src_y = size - 1 - y;
        for x in 0..size {
            let src_idx = ((src_y * size + x) * 4) as usize;
            let dst_idx = ((y * size + x) * 4) as usize;
            dst[dst_idx] = rgba[src_idx + 2];
            dst[dst_idx + 1] = rgba[src_idx + 1];
            dst[dst_idx + 2] = rgba[src_idx];
            dst[dst_idx + 3] = rgba[src_idx + 3];
        }
    }

    // CreateBitmap uses top-down rows with WORD (2-byte) stride alignment.
    let mask_stride = (size.div_ceil(16) * 2) as usize;
    let mut mask_bits = vec![0u8; mask_stride * (size as usize)];
    for y in 0..size {
        let row_start = (y as usize) * mask_stride;
        for x in 0..size {
            let src_idx = ((y * size + x) * 4) as usize;
            if rgba[src_idx + 3] == 0 {
                mask_bits[row_start + (x / 8) as usize] |= 1u8 << (7 - (x % 8));
            }
        }
    }

    let hbm_mask: HBITMAP =
        unsafe { CreateBitmap(size as i32, size as i32, 1, 1, mask_bits.as_ptr().cast()) };
    if hbm_mask.is_null() {
        unsafe {
            DeleteObject(hbm_color);
        }
        return null_mut();
    }

    let ii = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let hicon = unsafe { CreateIconIndirect(&ii) };

    unsafe {
        DeleteObject(hbm_color);
        DeleteObject(hbm_mask);
    }

    hicon
}

/// RAII wrapper for a shell notification icon.
pub struct TrayIcon {
    hwnd: HWND,
    id: u32,
    hicon: HICON,
    tooltip: String,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, id: u32, hicon: HICON, tooltip: &str) -> Self {
        let tray = Self {
            hwnd,
            id,
            hicon,
            tooltip: tooltip.to_string(),
        };
        tray.re_add();
        tray
    }

    /// Re-registers the icon with the shell (e.g. after `explorer.exe` restarts).
    pub fn re_add(&self) {
        let mut nid = Self::base_nid(self.hwnd, self.id);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.hIcon = self.hicon;
        Self::write_tip(&mut nid.szTip, &self.tooltip);

        unsafe {
            Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    pub fn update(&mut self, new_hicon: HICON, tooltip: &str) {
        let mut nid = Self::base_nid(self.hwnd, self.id);
        nid.uFlags = NIF_ICON | NIF_TIP;
        nid.hIcon = new_hicon;
        Self::write_tip(&mut nid.szTip, tooltip);

        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
            if !self.hicon.is_null() && self.hicon != new_hicon {
                DestroyIcon(self.hicon);
            }
        }
        self.hicon = new_hicon;
        self.tooltip = tooltip.to_string();
    }

    fn base_nid(hwnd: HWND, id: u32) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = id;
        nid
    }

    fn write_tip(dst: &mut [u16; 128], text: &str) {
        dst.fill(0);
        for (i, unit) in text.encode_utf16().take(127).enumerate() {
            dst[i] = unit;
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let nid = Self::base_nid(self.hwnd, self.id);
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.hicon.is_null() {
                DestroyIcon(self.hicon);
            }
        }
    }
}

pub enum MenuItem {
    Action {
        id: u32,
        label: String,
        checked: bool,
        enabled: bool,
    },
    Submenu {
        label: String,
        items: Vec<MenuItem>,
    },
    Separator,
}

/// Shows a Win32 context menu at the cursor position and returns the chosen action ID.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn show_popup_menu(hwnd: HWND, items: &[MenuItem]) -> Option<u32> {
    unsafe {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return None;
        }
        populate_menu(hmenu, items);

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);

        let cmd = TrackPopupMenu(
            hmenu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );

        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(hmenu);

        if cmd > 0 { Some(cmd as u32) } else { None }
    }
}

unsafe fn populate_menu(hmenu: HMENU, items: &[MenuItem]) {
    for item in items {
        match item {
            MenuItem::Separator => unsafe {
                AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
            },
            MenuItem::Action {
                id,
                label,
                checked,
                enabled,
            } => {
                let wide = to_wide(label);
                let mut flags = MF_STRING;
                if *checked {
                    flags |= MF_CHECKED;
                }
                if !*enabled {
                    flags |= MF_GRAYED;
                }
                unsafe {
                    AppendMenuW(hmenu, flags, *id as usize, wide.as_ptr());
                }
            }
            MenuItem::Submenu { label, items } => unsafe {
                let sub = CreatePopupMenu();
                if !sub.is_null() {
                    populate_menu(sub, items);
                    let wide = to_wide(label);
                    AppendMenuW(hmenu, MF_POPUP, sub as usize, wide.as_ptr());
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icon_art::{EXE_ICON_SIZES, encode_ico};

    const ALL_GLYPHS: &[IconGlyph] = &[
        IconGlyph::Sliders,
        IconGlyph::Sun,
        IconGlyph::Moon,
        IconGlyph::Compose,
        IconGlyph::ComposeActive,
        IconGlyph::ComposeDisabled,
        IconGlyph::SharpCorners,
        IconGlyph::SharpCornersDisabled,
    ];

    #[test]
    fn renders_all_glyphs_with_aa_and_frameless_margins() {
        for &glyph in ALL_GLYPHS {
            for &surface in &[
                IconSurface::DarkTaskbar,
                IconSurface::LightTaskbar,
                IconSurface::AppExecutable,
            ] {
                for &size in &[16u32, 24, 32, 48, 128] {
                    let rgba = render_rgba(glyph, surface, size);
                    assert_eq!(rgba.len(), (size * size * 4) as usize);

                    let mut opaque = 0usize;
                    let mut semi = 0usize;
                    for px in rgba.as_chunks::<4>().0 {
                        if px[3] == 255 {
                            opaque += 1;
                        } else if px[3] > 0 {
                            semi += 1;
                        }
                    }
                    assert!(opaque > 0, "{glyph:?} at {size}px has no opaque pixels");
                    assert!(
                        semi > 0,
                        "{glyph:?} at {size}px lacks anti-aliased edge pixels"
                    );

                    // Corners should remain transparent (frameless design).
                    let tl = rgba[3];
                    let tr = rgba[((size - 1) * 4 + 3) as usize];
                    let bl = rgba[((size - 1) * size * 4 + 3) as usize];
                    let br = rgba[((size * size - 1) * 4 + 3) as usize];
                    assert_eq!(
                        (tl, tr, bl, br),
                        (0, 0, 0, 0),
                        "{glyph:?} corners not transparent"
                    );
                }
            }
        }
    }

    #[test]
    fn encodes_valid_multi_size_ico() {
        for &glyph in ALL_GLYPHS {
            let ico = encode_ico(glyph, IconSurface::AppExecutable, EXE_ICON_SIZES);
            assert!(ico.len() > 6 + EXE_ICON_SIZES.len() * 16);
            assert_eq!(u16::from_le_bytes([ico[0], ico[1]]), 0);
            assert_eq!(u16::from_le_bytes([ico[2], ico[3]]), 1);
            assert_eq!(
                u16::from_le_bytes([ico[4], ico[5]]) as usize,
                EXE_ICON_SIZES.len()
            );

            let mut expected_offset = 6 + EXE_ICON_SIZES.len() * 16;
            for (idx, &s) in EXE_ICON_SIZES.iter().enumerate() {
                let entry = &ico[6 + idx * 16..6 + (idx + 1) * 16];
                let dim = if s >= 256 { 0 } else { s as u8 };
                assert_eq!(entry[0], dim);
                assert_eq!(entry[1], dim);
                assert_eq!(u16::from_le_bytes([entry[4], entry[5]]), 1);
                assert_eq!(u16::from_le_bytes([entry[6], entry[7]]), 32);

                let bytes_in_res =
                    u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
                let offset =
                    u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
                assert_eq!(offset, expected_offset);

                let and_stride = (s.div_ceil(32) * 4) as usize;
                let expected_dib_len = 40 + (s * s * 4) as usize + and_stride * (s as usize);
                assert_eq!(bytes_in_res, expected_dib_len);

                let dib = &ico[offset..offset + bytes_in_res];
                assert_eq!(u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]), 40);
                assert_eq!(
                    i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]),
                    s as i32
                );
                assert_eq!(
                    i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]),
                    (s * 2) as i32
                );

                expected_offset += bytes_in_res;
            }
            assert_eq!(expected_offset, ico.len());
        }
    }

    #[test]
    fn creates_and_destroys_hicon_on_win32() {
        for &glyph in ALL_GLYPHS {
            let hicon = create_tray_icon_for_surface(glyph, IconSurface::DarkTaskbar);
            assert!(!hicon.is_null(), "failed to create HICON for {glyph:?}");
            unsafe {
                assert_ne!(DestroyIcon(hicon), 0);
            }
        }
    }
}
