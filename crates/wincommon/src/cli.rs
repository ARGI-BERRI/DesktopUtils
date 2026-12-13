use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, GetFileType, WriteFile};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE,
    STD_OUTPUT_HANDLE, WriteConsoleW,
};

/// Attaches to the parent console if the GUI-subsystem process was launched from a terminal.
/// Returns `true` if a console or redirected stdio handle is available.
pub fn attach_parent_console() -> bool {
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            return true;
        }
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        !out.is_null() && out != (-1isize as HANDLE)
    }
}

pub fn cli_println(msg: &str) {
    write_std(STD_OUTPUT_HANDLE, msg);
}

pub fn cli_eprintln(msg: &str) {
    write_std(STD_ERROR_HANDLE, msg);
}

fn write_std(std_handle_id: u32, msg: &str) {
    unsafe {
        let handle = GetStdHandle(std_handle_id);
        if handle.is_null() || handle == (-1isize as HANDLE) {
            return;
        }

        let mut line = String::with_capacity(msg.len() + 2);
        line.push_str(msg);
        line.push_str("\r\n");

        let mut mode: u32 = 0;
        let is_console =
            GetFileType(handle) == FILE_TYPE_CHAR && GetConsoleMode(handle, &mut mode) != 0;

        if is_console {
            let wide: Vec<u16> = line.encode_utf16().collect();
            let mut written: u32 = 0;
            let _ = WriteConsoleW(
                handle,
                wide.as_ptr(),
                wide.len() as u32,
                &mut written,
                null_mut(),
            );
        } else {
            let bytes = line.as_bytes();
            let mut written: u32 = 0;
            let _ = WriteFile(
                handle,
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut written,
                null_mut(),
            );
        }
    }
}
