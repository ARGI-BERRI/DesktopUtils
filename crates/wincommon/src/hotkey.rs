use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_ADD, VK_BACK, VK_DELETE, VK_DOWN,
    VK_END, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_F10,
    VK_F11, VK_F12, VK_F13, VK_F14, VK_F15, VK_F16, VK_F17, VK_F18, VK_F19, VK_F20, VK_F21, VK_F22,
    VK_F23, VK_F24, VK_HOME, VK_INSERT, VK_LEFT, VK_NEXT, VK_OEM_COMMA, VK_OEM_MINUS,
    VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_SUBTRACT, VK_TAB,
    VK_UP,
};

/// Parses a hotkey string such as `"Win+Ctrl+Shift+L"` or `"Alt+Shift+Up"` into
/// `(modifiers_with_norepeat, virtual_key)`.
pub fn parse_hotkey(spec: &str) -> Result<(u32, u32), String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("empty hotkey specification".to_string());
    }

    let mut mods: u32 = MOD_NOREPEAT;
    let mut vk: Option<u32> = None;

    for raw_part in trimmed.split('+') {
        let part = raw_part.trim();
        if part.is_empty() {
            return Err(format!("invalid hotkey syntax: '{spec}'"));
        }
        let lower = part.to_ascii_lowercase();
        match lower.as_str() {
            "win" | "super" | "meta" | "lwin" | "rwin" => mods |= MOD_WIN,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            _ => {
                if vk.is_some() {
                    return Err(format!("multiple main keys in hotkey: '{spec}'"));
                }
                vk = Some(parse_key_name(&lower)?);
            }
        }
    }

    match vk {
        Some(key) => Ok((mods, key)),
        None => Err(format!("missing main key in hotkey: '{spec}'")),
    }
}

fn parse_key_name(lower: &str) -> Result<u32, String> {
    if lower.len() == 1 {
        let b = lower.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Ok(b.to_ascii_uppercase() as u32);
        }
        if b.is_ascii_digit() {
            return Ok(b as u32);
        }
        return match b {
            b'+' | b'=' => Ok(VK_OEM_PLUS as u32),
            b'-' => Ok(VK_OEM_MINUS as u32),
            b',' => Ok(VK_OEM_COMMA as u32),
            b'.' => Ok(VK_OEM_PERIOD as u32),
            _ => Err(format!("unsupported key '{lower}'")),
        };
    }

    let vk = match lower {
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "space" => VK_SPACE,
        "enter" | "return" => VK_RETURN,
        "tab" => VK_TAB,
        "esc" | "escape" => VK_ESCAPE,
        "backspace" | "back" => VK_BACK,
        "insert" | "ins" => VK_INSERT,
        "delete" | "del" => VK_DELETE,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "pgup" => VK_PRIOR,
        "pagedown" | "pgdn" => VK_NEXT,
        "plus" | "add" | "numpad+" => VK_ADD,
        "minus" | "subtract" | "numpad-" => VK_SUBTRACT,
        "f1" => VK_F1,
        "f2" => VK_F2,
        "f3" => VK_F3,
        "f4" => VK_F4,
        "f5" => VK_F5,
        "f6" => VK_F6,
        "f7" => VK_F7,
        "f8" => VK_F8,
        "f9" => VK_F9,
        "f10" => VK_F10,
        "f11" => VK_F11,
        "f12" => VK_F12,
        "f13" => VK_F13,
        "f14" => VK_F14,
        "f15" => VK_F15,
        "f16" => VK_F16,
        "f17" => VK_F17,
        "f18" => VK_F18,
        "f19" => VK_F19,
        "f20" => VK_F20,
        "f21" => VK_F21,
        "f22" => VK_F22,
        "f23" => VK_F23,
        "f24" => VK_F24,
        _ => return Err(format!("unknown key '{lower}'")),
    };
    Ok(vk as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_hotkeys() {
        let (mods, vk) = parse_hotkey("Win+Ctrl+Shift+L").unwrap();
        assert_eq!(mods, MOD_NOREPEAT | MOD_WIN | MOD_CONTROL | MOD_SHIFT);
        assert_eq!(vk, b'L' as u32);

        let (mods2, vk2) = parse_hotkey("alt + shift + Up").unwrap();
        assert_eq!(mods2, MOD_NOREPEAT | MOD_ALT | MOD_SHIFT);
        assert_eq!(vk2, VK_UP as u32);

        let (mods3, vk3) = parse_hotkey("Ctrl+Alt+F12").unwrap();
        assert_eq!(mods3, MOD_NOREPEAT | MOD_CONTROL | MOD_ALT);
        assert_eq!(vk3, VK_F12 as u32);
    }

    #[test]
    fn rejects_invalid_hotkeys() {
        assert!(parse_hotkey("").is_err());
        assert!(parse_hotkey("Ctrl+Shift").is_err());
        assert!(parse_hotkey("Ctrl+A+B").is_err());
        assert!(parse_hotkey("Ctrl+UnknownKey").is_err());
    }
}
