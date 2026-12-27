use std::io;
use std::os::windows::io::{FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_FUNCTION, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Console::{AttachConsole, FreeConsole, SetConsoleCtrlHandler};

use super::last_os_error;
use crate::ProcessId;

pub(super) fn attach_to_process_console(process_id: ProcessId) -> io::Result<ConsoleAttachment> {
    attach_console_with_detach_retry(
        || {
            if try_attach_console(process_id.as_u32()) {
                Ok(())
            } else {
                Err(last_os_error())
            }
        },
        || unsafe {
            // SAFETY: FreeConsole only detaches the current process. The caller
            // holds CONSOLE_ATTACH_LOCK throughout this attachment transition.
            FreeConsole();
        },
    )?;
    ConsoleAttachment::protect_current_process()
}

fn attach_console_with_detach_retry(
    mut attach: impl FnMut() -> io::Result<()>,
    detach: impl FnOnce(),
) -> io::Result<()> {
    match attach() {
        Ok(()) => Ok(()),
        Err(error)
            if matches!(error.raw_os_error(), Some(code)
                if code == ERROR_ACCESS_DENIED as i32 || code == ERROR_INVALID_FUNCTION as i32) =>
        {
            // ConPTY can reject attachment with ERROR_INVALID_FUNCTION until
            // the caller detaches, even while the target console remains live.
            // No key record or control event has been injected at this point.
            detach();
            attach()
        }
        Err(error) => Err(error),
    }
}

fn try_attach_console(process_id: u32) -> bool {
    let ok = unsafe {
        // SAFETY: AttachConsole validates the process id. On success, the
        // current process is attached until FreeConsole is called.
        AttachConsole(process_id)
    };
    ok != 0
}

pub(super) fn open_console_input() -> io::Result<OwnedHandle> {
    const CONIN: [u16; 7] = [
        b'C' as u16,
        b'O' as u16,
        b'N' as u16,
        b'I' as u16,
        b'N' as u16,
        b'$' as u16,
        0,
    ];
    let handle = unsafe {
        // SAFETY: `CONIN` is a NUL-terminated UTF-16 device name and all other
        // pointer arguments are null by design.
        CreateFileW(
            CONIN.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(last_os_error());
    }
    let handle = unsafe {
        // SAFETY: CreateFileW returned a non-null owned handle that is
        // transferred exactly once into OwnedHandle.
        OwnedHandle::from_raw_handle(handle as _)
    };
    Ok(handle)
}

pub(super) struct ConsoleAttachment {
    // This field is deliberately retained until after `FreeConsole` runs in
    // `Drop`. Console-control delivery is asynchronous, so removing the ignore
    // handler while RMUX is still attached creates a window where the pane's
    // CTRL_C_EVENT can terminate the daemon itself.
    _ignore_console_control: ConsoleControlIgnoreGuard,
}

impl ConsoleAttachment {
    fn protect_current_process() -> io::Result<Self> {
        match ConsoleControlIgnoreGuard::install() {
            Ok(ignore_console_control) => Ok(Self {
                _ignore_console_control: ignore_console_control,
            }),
            Err(error) => {
                let _ = unsafe {
                    // SAFETY: AttachConsole just succeeded, so this rolls back
                    // that process-wide attachment before returning the error.
                    FreeConsole()
                };
                Err(error)
            }
        }
    }
}

impl Drop for ConsoleAttachment {
    fn drop(&mut self) {
        let _ = unsafe {
            // SAFETY: This releases any console attachment owned by the current process.
            FreeConsole()
        };
        // Struct fields are dropped after this method returns, so the ignore
        // guard remains installed through the detach above.
    }
}

struct ConsoleControlIgnoreGuard;

impl ConsoleControlIgnoreGuard {
    fn install() -> io::Result<Self> {
        let ok = unsafe {
            // SAFETY: The handler is a static function with the required ABI.
            // The lock above serializes the short process-wide window.
            SetConsoleCtrlHandler(Some(ignore_console_control_event), 1)
        };
        if ok == 0 {
            return Err(last_os_error());
        }
        Ok(Self)
    }
}

impl Drop for ConsoleControlIgnoreGuard {
    fn drop(&mut self) {
        let _ = unsafe {
            // SAFETY: This removes the process control handler installed by
            // `install`; failure during drop is not recoverable here.
            SetConsoleCtrlHandler(Some(ignore_console_control_event), 0)
        };
    }
}

unsafe extern "system" fn ignore_console_control_event(_control_type: u32) -> i32 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn detaches_before_retrying_invalid_function_and_access_denied() {
        for code in [ERROR_INVALID_FUNCTION, ERROR_ACCESS_DENIED] {
            let calls = RefCell::new(Vec::new());
            let attempts = Cell::new(0);
            attach_console_with_detach_retry(
                || {
                    calls.borrow_mut().push("attach");
                    attempts.set(attempts.get() + 1);
                    if attempts.get() == 1 {
                        Err(io::Error::from_raw_os_error(code as i32))
                    } else {
                        Ok(())
                    }
                },
                || calls.borrow_mut().push("detach"),
            )
            .expect("detaching must permit a fresh attachment attempt");
            assert_eq!(*calls.borrow(), ["attach", "detach", "attach"]);
        }
    }

    #[test]
    fn unrelated_attach_errors_do_not_detach_or_retry() {
        for code in [6, 31, 87] {
            let attempts = Cell::new(0);
            let error = attach_console_with_detach_retry(
                || {
                    attempts.set(attempts.get() + 1);
                    Err(io::Error::from_raw_os_error(code))
                },
                || panic!("unrelated errors must preserve the current attachment"),
            )
            .expect_err("the original native failure must be returned");
            assert_eq!(error.raw_os_error(), Some(code));
            assert_eq!(attempts.get(), 1);
        }
    }

    #[test]
    fn failed_reattachment_returns_its_native_error_without_looping() {
        let attempts = Cell::new(0);
        let detaches = Cell::new(0);
        let error = attach_console_with_detach_retry(
            || {
                attempts.set(attempts.get() + 1);
                Err(io::Error::from_raw_os_error(if attempts.get() == 1 {
                    ERROR_INVALID_FUNCTION as i32
                } else {
                    6
                }))
            },
            || detaches.set(detaches.get() + 1),
        )
        .expect_err("an unavailable target must still report its native failure");
        assert_eq!(error.raw_os_error(), Some(6));
        assert_eq!(attempts.get(), 2);
        assert_eq!(detaches.get(), 1);
    }
}
