//! Linux terminal recovery using an authenticated peer process and its tty.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::OFlags;
use rustix::process::{pidfd_open, Pid, PidfdFlags};
use rustix::termios::{tcgetattr, tcsetattr, LocalModes, OptionalActions, Termios};

/// Captured tty and process identity for recovery after client death.
pub struct TerminalRecovery {
    process: OwnedFd,
    terminal: File,
    original: Termios,
}

impl TerminalRecovery {
    /// Captures the peer's tty before it enters raw mode.
    pub fn capture(pid: u32) -> io::Result<Option<Self>> {
        Self::try_capture(pid).map(Some)
    }

    fn try_capture(pid: u32) -> io::Result<Self> {
        let pid_handle = Pid::from_raw(i32::try_from(pid).map_err(io::Error::other)?)
            .ok_or_else(|| io::Error::other("invalid attach peer pid"))?;
        let process = pidfd_open(pid_handle, PidfdFlags::empty())?;
        // Open the authenticated peer's descriptor before raw mode, retaining
        // the actual tty across death and avoiding a later tty-path reopen.
        // A separate open description keeps NONBLOCK away from the client.
        let terminal = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(
                i32::try_from((OFlags::NOCTTY | OFlags::NONBLOCK).bits())
                    .map_err(io::Error::other)?,
            )
            .open(format!("/proc/{pid}/fd/0"))?;
        let original = tcgetattr(&terminal)?;
        let mut fds = [PollFd::new(&process, PollFlags::IN)];
        let zero = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if poll(&mut fds, Some(&zero))? != 0 {
            return Err(io::Error::other("attach peer exited during tty capture"));
        }
        Ok(Self {
            process,
            terminal,
            original,
        })
    }

    /// Restores a dead peer's raw tty and writes stop bytes with a bounded wait.
    ///
    /// This blocks for process notification and tty drainage; async callers
    /// must run it outside their runtime worker threads.
    pub fn restore_if_abandoned(&self, stop: &[u8]) {
        // EOF can precede the kernel's pidfd exit notification during SIGKILL.
        // Wait briefly for that exact process, never infer death from EOF or
        // poll a potentially recycled numeric PID. A live detach/lock/suspend
        // keeps terminal ownership and receives no recovery writes.
        let Ok(process) = self.process.try_clone() else {
            return;
        };
        let exited = {
            let mut fds = [PollFd::new(&process, PollFlags::IN)];
            let timeout = Timespec {
                tv_sec: 0,
                tv_nsec: 100_000_000,
            };
            poll(&mut fds, Some(&timeout)).map(|_| fds[0].revents().contains(PollFlags::IN))
        };
        if !matches!(exited, Ok(true)) {
            return;
        }
        let Ok(current) = tcgetattr(&self.terminal) else {
            return;
        };
        // Graceful detach and catchable signals restore termios themselves.
        // Do not emit another screen reset after the client has handed back
        // the terminal (including detach-and-exec and lock shell paths).
        if current
            .local_modes
            .intersects(LocalModes::ICANON | LocalModes::ECHO)
        {
            return;
        }
        let _ = tcsetattr(&self.terminal, OptionalActions::Now, &self.original);
        let Ok(terminal) = self.terminal.try_clone() else {
            return;
        };
        // A temporarily full PTY must retain the stop bytes until drainage.
        // Poll off the runtime threads, with a fixed deadline even if the
        // reader never returns. No flush: queued output precedes the stop.
        let _ = write_stop(&terminal, stop);
    }
}

fn write_stop(mut terminal: &File, mut stop: &[u8]) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(1);
    while !stop.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match terminal.write(stop) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => {
                stop = &stop[written..];
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error),
        }
        let mut fds = [PollFd::new(terminal, PollFlags::OUT)];
        let timeout = Timespec::try_from(remaining).map_err(io::Error::other)?;
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => return Err(io::ErrorKind::TimedOut.into()),
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        }
        if fds[0]
            .revents()
            .intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL)
        {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
    }
    Ok(())
}
