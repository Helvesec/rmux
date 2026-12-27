use std::error::Error;
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::{Command, Stdio};
use std::ptr::null;

use rmux_pty::{ChildCommand, ProcessId, TerminalSize, WindowsConsoleKeyEvent};
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Console::{
    GetConsoleCP, GetStdHandle, ReadConsoleInputW, SetConsoleMode, INPUT_RECORD, KEY_EVENT,
    STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, WaitForSingleObject, INFINITE, PROCESS_INFORMATION,
    STARTUPINFOW,
};

use super::{
    lock_windows_console_test, wait_for_needle_or_error, wide_null, PtyGuard, EXIT_LATENCY_TIMEOUT,
    RAW_CONSOLE_PROBE_READY_TIMEOUT,
};

const CASE: &str = "windows_key::preserves_test_output";
const ROLE: &str = "RMUX_TEST_CONSOLE_ROLE";

// AttachConsole and FreeConsole affect the entire process, including
// libtest's reporter and the handles inherited by kill-server. Only the
// disposable injector may change consoles. Require a distinct exit code
// so matching zero tests cannot silently count as a successful injection.
const INJECTED: i32 = 73;

pub(super) fn write_windows_console_key(
    pid: ProcessId,
    key: WindowsConsoleKeyEvent,
) -> io::Result<()> {
    let letter = if key == WindowsConsoleKeyEvent::ctrl_c() {
        "C"
    } else if key == WindowsConsoleKeyEvent::ctrl_d() {
        "D"
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unexpected console key",
        ));
    };
    let output = Command::new(std::env::current_exe()?)
        .args(["--exact", CASE, "--test-threads=1", "--nocapture"])
        .env(ROLE, "inject")
        .env("RMUX_TEST_KEY", letter)
        .env("RMUX_TEST_TARGET", pid.as_u32().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()?;
    if output.status.code() != Some(INJECTED) {
        return Err(io::Error::other(format!(
            "Ctrl-{letter} injector for {pid:?}: {output:?}"
        )));
    }
    Ok(())
}

fn inject() -> Result<(), Box<dyn Error>> {
    let pid = ProcessId::new(std::env::var("RMUX_TEST_TARGET")?.parse()?)?;
    let key = match std::env::var("RMUX_TEST_KEY")?.as_str() {
        "C" => WindowsConsoleKeyEvent::ctrl_c(),
        "D" => WindowsConsoleKeyEvent::ctrl_d(),
        _ => return Err(io::Error::other("invalid console key").into()),
    };
    rmux_pty::write_windows_console_key(pid, key)?;
    std::process::exit(INJECTED)
}

// The parent owns the suite mutex. Neither the captured libtest nor its
// ConPTY target may acquire it again. No daemon, shell or Python required.
#[test]
fn preserves_test_output() -> Result<(), Box<dyn Error>> {
    match std::env::var(ROLE).as_deref() {
        Ok("inject") => return inject(),
        Ok("target") => return receive_keys(),
        Ok("relay") => std::process::exit(run_inherited_probe()? as i32),
        Ok("probe") => return exercise_keys(),
        Err(std::env::VarError::NotPresent) => {}
        _ => return Err(io::Error::other("invalid console test role").into()),
    }
    let _serial = lock_windows_console_test();
    check_output("relay")?;
    check_output("probe")
}

fn check_output(role: &str) -> Result<(), Box<dyn Error>> {
    let output = Command::new(std::env::current_exe()?)
        .args(["--exact", CASE, "--test-threads=1", "--color=never"])
        .env(ROLE, role)
        .output()?;
    let out = String::from_utf8_lossy(&output.stdout);
    let err = String::from_utf8_lossy(&output.stderr);
    for phase in ["before", "after-C", "after-D"] {
        assert!(
            out.contains(&format!("out-{phase}")) && err.contains(&format!("err-{phase}")),
            "{role}: missing {phase} marker: {output:?}"
        );
    }
    assert!(
        output.status.success() && out.matches("test result: ok. 1 passed").count() == 1,
        "{role}: expected one successful libtest result: {output:?}"
    );
    Ok(())
}

// Command::output sets STARTF_USESTDHANDLES, which can mask the loss of
// stdout/stderr. In this dedicated relay, pass the same pipes to libtest
// by inheritance alone and forward its exit code without a second report.
fn run_inherited_probe() -> io::Result<u32> {
    std::env::set_var(ROLE, "probe");
    let exe: Vec<u16> = std::env::current_exe()?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mut args = wide_null(&format!(
        "windows_attach_exit --exact {CASE} --test-threads=1 --color=never"
    ));
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut child = PROCESS_INFORMATION::default();
    // SAFETY: both strings are NUL-terminated, args is writable and the
    // startup and process records live through the call.
    let created = unsafe {
        CreateProcessW(
            exe.as_ptr(),
            args.as_mut_ptr(),
            null(),
            null(),
            1,
            0,
            null(),
            null(),
            &startup,
            &mut child,
        )
    };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateProcessW returned two owned handles. Keep the process
    // handle alive until its wait and exit-code query have completed.
    let process = unsafe { OwnedHandle::from_raw_handle(child.hProcess) };
    let _thread = unsafe { OwnedHandle::from_raw_handle(child.hThread) };
    let mut code = 0;
    if unsafe { WaitForSingleObject(process.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0
        || unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(code)
}

fn mark(phase: &str) -> io::Result<()> {
    // Bypass Rust's per-test print capture, just like the harness reporter.
    writeln!(io::stdout(), "out-{phase}")?;
    writeln!(io::stderr(), "err-{phase}")
}

fn console_state() -> (usize, usize, usize, u32) {
    // SAFETY: query only; the borrowed standard handles are never closed.
    unsafe {
        (
            GetStdHandle(STD_INPUT_HANDLE) as usize,
            GetStdHandle(STD_OUTPUT_HANDLE) as usize,
            GetStdHandle(STD_ERROR_HANDLE) as usize,
            GetConsoleCP(),
        )
    }
}

fn exercise_keys() -> Result<(), Box<dyn Error>> {
    let mut target = PtyGuard::spawn(
        ChildCommand::new(std::env::current_exe()?)
            .args(["--exact", CASE, "--nocapture", "--test-threads=1"])
            .env(ROLE, "target")
            .size(TerminalSize::new(100, 30)),
        "ConPTY/windows_key".to_owned(),
    )?;
    wait_for_needle_or_error(&mut target, b"KEY_READY", RAW_CONSOLE_PROBE_READY_TIMEOUT)?;
    let before = console_state();
    mark("before")?;
    for (key, phase, expected) in [
        (WindowsConsoleKeyEvent::ctrl_c(), "after-C", b"KEY_0003"),
        (WindowsConsoleKeyEvent::ctrl_d(), "after-D", b"KEY_0004"),
    ] {
        write_windows_console_key(target.pty.child().pid(), key)?;
        wait_for_needle_or_error(&mut target, expected, EXIT_LATENCY_TIMEOUT)?;
        mark(phase)?;
        if console_state() != before {
            return Err(io::Error::other(format!("libtest console changed {phase}")).into());
        }
    }
    // Probe inherited stdin separately from the real kill-server test.
    let probe = Command::new(std::env::current_exe()?)
        .arg("--list")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !probe.success() {
        return Err(io::Error::other(format!("inherited stdin probe: {probe}")).into());
    }
    Ok(())
}

fn receive_keys() -> Result<(), Box<dyn Error>> {
    // SAFETY: this child owns a fresh ConPTY. Disable processed input so
    // Ctrl-C is read as a character instead of terminating the test.
    let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    if unsafe { SetConsoleMode(input, 0) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    println!("KEY_READY");
    loop {
        let mut record = INPUT_RECORD::default();
        let mut count = 0;
        // SAFETY: one writable record. Only inspect the matching union arm.
        if unsafe { ReadConsoleInputW(input, &mut record, 1, &mut count) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        if count == 1 && record.EventType == KEY_EVENT as u16 {
            let event = unsafe { record.Event.KeyEvent };
            if event.bKeyDown != 0 {
                println!("KEY_{:04X}", unsafe { event.uChar.UnicodeChar });
            }
        }
    }
}
