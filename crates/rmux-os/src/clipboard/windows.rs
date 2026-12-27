use std::io;
use windows_sys::Win32::{
    Foundation::GlobalFree,
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
    },
    UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE},
};

pub(super) fn write_text(text: &str) -> io::Result<()> {
    if text.contains('\0') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // A real owner window is required: OpenClipboard(NULL) followed by
    // EmptyClipboard would leave SetClipboardData without an owner.
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let data: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `class` and `data` are NUL-terminated and remain live during the calls.
    // Successful allocation/lock results give a writable, nonoverlapping buffer for
    // `data.len()` UTF-16 units. Handles/pointers are checked before use; memory is
    // freed on failure and transferred to the clipboard on SetClipboardData success.
    unsafe {
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        let result = (|| {
            let memory = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
            if memory.is_null() {
                return Err(io::Error::last_os_error());
            }
            let result = (|| {
                let buffer = GlobalLock(memory);
                if buffer.is_null() {
                    return Err(io::Error::last_os_error());
                }
                std::ptr::copy_nonoverlapping(data.as_ptr(), buffer.cast::<u16>(), data.len());
                GlobalUnlock(memory);
                if OpenClipboard(window) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let result = if EmptyClipboard() != 0 && !SetClipboardData(13, memory).is_null() {
                    Ok(()) // CF_UNICODETEXT; ownership of memory passed to the OS.
                } else {
                    Err(io::Error::last_os_error())
                };
                CloseClipboard();
                result
            })();
            if result.is_err() {
                GlobalFree(memory);
            }
            result
        })();
        DestroyWindow(window);
        result
    }
}
