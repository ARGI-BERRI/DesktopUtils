use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VSC_TO_VK_EX, MapVirtualKeyExW, SendInput,
    ToUnicodeEx, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_MENU, VK_PROCESSKEY, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetWindowThreadProcessId, HHOOK, KBDLLHOOKSTRUCT,
    PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN,
    WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::rules::{ComposeTrie, StepResult};

pub const WM_COMPOSE_STATE: u32 = WM_APP + 30;
pub const WM_COMPOSE_EMIT: u32 = WM_APP + 31;
const INJECTED_TAG: usize = 0x5343_4350; // "SCCP"

thread_local! {
    static ENGINE: RefCell<Option<HookEngine>> = const { RefCell::new(None) };
    static HOOK_HANDLE: RefCell<HHOOK> = const { RefCell::new(null_mut()) };
    static PENDING_EMIT: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
}

pub struct HookEngine {
    notify_hwnd: HWND,
    enabled: bool,
    compose_vk: u32,
    timeout: Option<Duration>,
    beep_on_invalid: bool,
    trie: ComposeTrie,

    composing: bool,
    compose_key_held: bool,
    started_at: Option<Instant>,
    buffer: Vec<char>,
    swallowed_vks: [bool; 256],
}

impl HookEngine {
    pub fn new(
        notify_hwnd: HWND,
        enabled: bool,
        compose_vk: u32,
        timeout_ms: u64,
        beep_on_invalid: bool,
        trie: ComposeTrie,
    ) -> Self {
        Self {
            notify_hwnd,
            enabled,
            compose_vk,
            timeout: if timeout_ms > 0 {
                Some(Duration::from_millis(timeout_ms))
            } else {
                None
            },
            beep_on_invalid,
            trie,
            composing: false,
            compose_key_held: false,
            started_at: None,
            buffer: Vec::with_capacity(8),
            swallowed_vks: [false; 256],
        }
    }

    pub fn update_config(
        &mut self,
        compose_vk: u32,
        timeout_ms: u64,
        beep_on_invalid: bool,
        trie: ComposeTrie,
    ) {
        self.compose_vk = compose_vk;
        self.timeout = if timeout_ms > 0 {
            Some(Duration::from_millis(timeout_ms))
        } else {
            None
        };
        self.beep_on_invalid = beep_on_invalid;
        self.trie = trie;
        self.compose_key_held = false;
        self.reset_compose();
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.compose_key_held = false;
            self.reset_compose();
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn reset_compose(&mut self) {
        let was = self.composing;
        self.composing = false;
        self.started_at = None;
        self.buffer.clear();
        if was {
            self.post_state(false);
        }
    }

    fn enter_compose(&mut self) {
        self.composing = true;
        self.started_at = Some(Instant::now());
        self.buffer.clear();
        self.post_state(true);
    }

    fn post_state(&self, composing: bool) {
        if !self.notify_hwnd.is_null() {
            unsafe {
                PostMessageW(self.notify_hwnd, WM_COMPOSE_STATE, composing as usize, 0);
            }
        }
    }

    fn queue_emit(&self, text: String) {
        PENDING_EMIT.with(|q| q.borrow_mut().push_back(text));
        if !self.notify_hwnd.is_null() {
            unsafe {
                PostMessageW(self.notify_hwnd, WM_COMPOSE_EMIT, 0, 0);
            }
        }
    }

    fn check_timeout(&mut self) {
        if self.composing {
            if let (Some(limit), Some(started)) = (self.timeout, self.started_at) {
                if started.elapsed() > limit {
                    self.reset_compose();
                }
            }
        }
    }

    fn handle_key(&mut self, msg: u32, kb: &KBDLLHOOKSTRUCT) -> bool {
        // Only skip our own injected Unicode events (allows software key remappers to trigger compose).
        if kb.dwExtraInfo == INJECTED_TAG {
            return false;
        }

        let vk = kb.vkCode;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;

        if is_up {
            if vk == self.compose_vk {
                self.compose_key_held = false;
            }
            if (vk as usize) < 256 && self.swallowed_vks[vk as usize] {
                self.swallowed_vks[vk as usize] = false;
                return true;
            }
            return false;
        }

        if !is_down || !self.enabled {
            return false;
        }

        self.check_timeout();

        // Compose trigger key pressed
        if vk == self.compose_vk {
            if self.compose_key_held {
                // Ignore key auto-repeat while user holds the compose key.
                self.mark_swallowed(vk);
                return true;
            }
            self.compose_key_held = true;

            if !self.composing {
                self.enter_compose();
            } else if self.buffer.is_empty() {
                // Fresh second press cancels composing cleanly.
                self.reset_compose();
            }
            self.mark_swallowed(vk);
            return true;
        }

        if !self.composing {
            return false;
        }

        // Allow modifier keys to pass through without breaking the compose state.
        if is_modifier_vk(vk) {
            return false;
        }

        // Cancel compose if Ctrl or Win is held so OS shortcuts still work.
        if is_ctrl_or_win_down() {
            self.reset_compose();
            return false;
        }

        if vk == VK_ESCAPE as u32 {
            self.reset_compose();
            self.mark_swallowed(vk);
            return true;
        }

        if vk == VK_BACK as u32 {
            if self.buffer.pop().is_none() {
                self.reset_compose();
            } else {
                self.started_at = Some(Instant::now());
            }
            self.mark_swallowed(vk);
            return true;
        }

        let Some(ch) = translate_vk_to_char(vk, kb.scanCode) else {
            // Non-character key (arrows, etc.) cancels compose and passes through.
            self.reset_compose();
            return false;
        };

        self.buffer.push(ch);
        self.started_at = Some(Instant::now());

        let result = self.trie.lookup(&self.buffer);
        match result {
            StepResult::Prefix => {
                self.mark_swallowed(vk);
                true
            }
            StepResult::Match(out) => {
                let text = out.to_string();
                self.reset_compose();
                self.mark_swallowed(vk);
                // Defer SendInput out of the WH_KEYBOARD_LL callback so it cannot stall/timeout the hook.
                self.queue_emit(text);
                true
            }
            StepResult::Mismatch => {
                if self.beep_on_invalid {
                    unsafe {
                        MessageBeep(0);
                    }
                }
                self.reset_compose();
                self.mark_swallowed(vk);
                true
            }
        }
    }

    fn mark_swallowed(&mut self, vk: u32) {
        if (vk as usize) < 256 {
            self.swallowed_vks[vk as usize] = true;
        }
    }
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk as u16,
        VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
            | VK_CAPITAL
    )
}

fn is_async_key_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

fn is_ctrl_or_win_down() -> bool {
    is_async_key_down(VK_CONTROL)
        || is_async_key_down(VK_LCONTROL)
        || is_async_key_down(VK_RCONTROL)
        || is_async_key_down(VK_LWIN)
        || is_async_key_down(VK_RWIN)
}

fn translate_vk_to_char(raw_vk: u32, scan: u32) -> Option<char> {
    let mut state = [0u8; 256];
    if is_async_key_down(VK_SHIFT) || is_async_key_down(VK_LSHIFT) || is_async_key_down(VK_RSHIFT)
    {
        state[VK_SHIFT as usize] = 0x80;
    }
    if unsafe { (GetKeyState(VK_CAPITAL as i32) & 1) != 0 } {
        state[VK_CAPITAL as usize] = 0x01;
    }

    let mut buf = [0u16; 8];
    let rc = unsafe {
        let fg = GetForegroundWindow();
        let tid = if fg.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, null_mut())
        };
        let mut hkl = GetKeyboardLayout(tid);
        if hkl.is_null() {
            hkl = GetKeyboardLayout(0);
        }

        // When an IME (e.g. Japanese MS-IME) intercepts a key, vkCode is VK_PROCESSKEY (0xE5).
        // Recover the underlying virtual key from the hardware scan code.
        let vk = if raw_vk == VK_PROCESSKEY as u32 {
            let mapped = MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK_EX, hkl);
            if mapped != 0 { mapped } else { raw_vk }
        } else {
            raw_vk
        };

        // Flag 0x4: do not mutate keyboard dead-key state (Windows 10 1607+).
        ToUnicodeEx(
            vk,
            scan,
            state.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as i32,
            0x4,
            hkl,
        )
    };

    if rc == 1 {
        let ch = char::from_u32(buf[0] as u32)?;
        if ch.is_control() && ch != ' ' {
            None
        } else {
            Some(ch)
        }
    } else {
        None
    }
}

pub fn flush_pending_emits() {
    let items: Vec<String> = PENDING_EMIT.with(|q| q.borrow_mut().drain(..).collect());
    for text in items {
        send_unicode_text(&text);
    }
}

fn send_unicode_text(text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return;
    }

    let mut inputs = Vec::with_capacity(units.len() * 2);
    for unit in units {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: INJECTED_TAG,
                },
            },
        });
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: INJECTED_TAG,
                },
            },
        });
    }

    unsafe {
        SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32);
    }
}

pub fn install_hook(engine: HookEngine) -> bool {
    ENGINE.with(|e| *e.borrow_mut() = Some(engine));
    let hinst = unsafe { GetModuleHandleW(null()) };
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), hinst, 0) };
    if hook.is_null() {
        return false;
    }
    HOOK_HANDLE.with(|h| *h.borrow_mut() = hook);
    true
}

pub fn uninstall_hook() {
    HOOK_HANDLE.with(|h| {
        let hook = *h.borrow();
        if !hook.is_null() {
            unsafe {
                UnhookWindowsHookEx(hook);
            }
            *h.borrow_mut() = null_mut();
        }
    });
    ENGINE.with(|e| *e.borrow_mut() = None);
}

pub fn with_engine<F, R>(f: F) -> Option<R>
where
    F: FnOnce(&mut HookEngine) -> R,
{
    ENGINE.with(|e| e.borrow_mut().as_mut().map(f))
}

unsafe extern "system" fn ll_keyboard_proc(
    ncode: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if ncode >= 0 && lparam != 0 {
        let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let swallow = ENGINE.with(|e| {
            e.try_borrow_mut()
                .ok()
                .and_then(|mut opt| opt.as_mut().map(|eng| eng.handle_key(wparam as u32, kb)))
                .unwrap_or(false)
        });
        if swallow {
            return 1;
        }
    }
    let hhook = HOOK_HANDLE.with(|h| *h.borrow());
    unsafe { CallNextHookEx(hhook, ncode, wparam, lparam) }
}
