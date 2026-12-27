//! Checked teardown for the Windows attach tests, including early returns.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rmux_pty::{ChildCommand, SpawnedPty, TerminalSize};
use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

use super::{private_endpoint, EXIT_TIMEOUT};

pub(super) fn cleanup_failed(message: String) {
    if thread::panicking() {
        // The test has already failed. A second panic would abort libtest.
        eprintln!("{message}");
    } else {
        panic!("{message}");
    }
}

pub(super) struct RmuxServerGuard<'a> {
    binary: &'a Path,
    label: String,
}

impl<'a> RmuxServerGuard<'a> {
    pub(super) fn new(binary: &'a Path, label: String) -> Self {
        Self { binary, label }
    }

    fn kill_server(&self, endpoint: &Path) -> Result<(), String> {
        let mut child = Command::new(self.binary)
            .arg("-S")
            .arg(endpoint)
            .arg("-L")
            .arg(&self.label)
            .arg("kill-server")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("kill-server spawn: {error}"))?;
        let status = child
            .wait()
            .map_err(|error| format!("kill-server wait (client PID={}): {error}", child.id()))?;
        if !status.success() {
            return Err(format!(
                "kill-server exit (client PID={}): {status}",
                child.id()
            ));
        }
        Ok(())
    }
}

// A rejected new-session or a natural last-pane exit may leave no server.
// Check *before* spawning: a failed kill-server must never count as success
// just because the pipe disappeared afterwards.
fn server_pid(endpoint: &rmux_ipc::LocalEndpoint) -> io::Result<Option<u32>> {
    let stream = match rmux_ipc::connect_blocking(endpoint, EXIT_TIMEOUT) {
        Ok(stream) => stream,
        Err(error) if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => return Ok(None),
        Err(error) => return Err(error),
    };
    let (pipe, _runtime) = stream.into_async_parts();
    let mut pid = 0;
    // SAFETY: the verified client owns the pipe through this query.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(pid))
}

impl Drop for RmuxServerGuard<'_> {
    fn drop(&mut self) {
        // A label can rotate across repeated session exits. Resolve its current
        // generation once and use exactly that pipe for both lookup and shutdown.
        let endpoint = match rmux_ipc::endpoint_for_label(&self.label) {
            Ok(endpoint) => endpoint,
            Err(error) => {
                cleanup_failed(format!(
                    "test PID={} endpoint=-L/{} resolve: {error}",
                    std::process::id(),
                    self.label
                ));
                return;
            }
        };
        let path = endpoint.as_path();
        let identity = match server_pid(&endpoint) {
            Ok(None) => return,
            Ok(Some(pid)) => format!("server PID={pid} endpoint={}", path.display()),
            Err(error) => {
                // Still attempt shutdown, preserving both failures if necessary.
                let shutdown = self.kill_server(path);
                cleanup_failed(format!(
                    "test PID={} endpoint={} lookup server PID: {error}, shutdown={shutdown:?}",
                    std::process::id(),
                    path.display()
                ));
                return;
            }
        };
        if let Err(error) = self.kill_server(path) {
            cleanup_failed(format!("{identity} {error}"));
        }
    }
}

pub(super) struct PtyGuard {
    pub(super) pty: SpawnedPty,
    endpoint: String,
    cleaned: bool,
}

impl PtyGuard {
    pub(super) fn attach(binary: &Path, label: &str, session: &str) -> rmux_pty::Result<Self> {
        let endpoint = private_endpoint::socket_path(label);
        let command = ChildCommand::new(binary)
            .args([
                "-L",
                label,
                "-S",
                &endpoint,
                "attach-session",
                "-t",
                session,
            ])
            .size(TerminalSize::new(100, 30));
        Self::spawn(command, endpoint)
    }

    pub(super) fn spawn(command: ChildCommand, endpoint: String) -> rmux_pty::Result<Self> {
        Ok(Self {
            pty: command.spawn()?,
            endpoint,
            cleaned: false,
        })
    }

    fn identity(&self) -> String {
        format!(
            "ConPTY PID={} endpoint={}",
            self.pty.child().pid().as_u32(),
            self.endpoint
        )
    }

    pub(super) fn exited(&mut self) -> io::Result<bool> {
        self.pty
            .child_mut()
            .try_wait()
            .map(|status| status.is_some())
            .map_err(|error| io::Error::other(format!("{} try_wait: {error}", self.identity())))
    }

    pub(super) fn terminate(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        let stop = self.pty.child().terminate_forcefully();
        // Always account for the wait, even if termination failed. Never
        // block forever waiting for a child that could still be running.
        let deadline = Instant::now() + EXIT_TIMEOUT;
        let wait = loop {
            match self.pty.child_mut().try_wait_for_process_tree_exit() {
                Ok(Some(_)) => break Ok(()),
                Err(error) => break Err(error.to_string()),
                Ok(None) if Instant::now() >= deadline => break Err("timed out".to_owned()),
                Ok(None) => thread::sleep(Duration::from_millis(5)),
            }
        };
        if stop.is_err() || wait.is_err() {
            cleanup_failed(format!(
                "{} terminate_forcefully={stop:?} wait={wait:?}",
                self.identity()
            ));
        }
    }
}

impl Drop for PtyGuard {
    fn drop(&mut self) {
        self.terminate();
    }
}
