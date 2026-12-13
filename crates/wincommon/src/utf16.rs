use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

/// Converts a Rust string slice into a NUL-terminated UTF-16 buffer.
pub fn to_wide(s: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    wide.push(0);
    wide
}

/// Converts an `OsStr` into a NUL-terminated UTF-16 buffer.
pub fn os_to_wide(s: &OsStr) -> Vec<u16> {
    let mut wide: Vec<u16> = s.encode_wide().collect();
    wide.push(0);
    wide
}

/// Converts a NUL-terminated or raw UTF-16 slice into a Rust `String`.
pub fn from_wide_slice(slice: &[u16]) -> String {
    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..len])
}
