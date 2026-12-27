use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::time::{Duration, Instant};

use crate::common::{
    assert_success, drain_attach_output_bytes, read_until_contains, AttachedSession, CliHarness,
};
use rmux_pty::TerminalSize;
use rustix::process::{kill_process, Pid, Signal};

#[test]
fn server_restores_live_terminal_after_client_sigkill() -> Result<(), Box<dyn Error>> {
    restore_after_sigkill(None, true, false)
}

#[test]
fn server_restores_saturated_terminal_after_client_sigkill() -> Result<(), Box<dyn Error>> {
    restore_after_sigkill(Some(Duration::from_millis(300)), true, false)
}

#[test]
fn server_bounds_recovery_when_terminal_stays_saturated() -> Result<(), Box<dyn Error>> {
    restore_after_sigkill(Some(Duration::from_millis(1300)), false, false)
}

#[test]
fn server_bounds_recovery_when_scheduling_starts_after_stall() -> Result<(), Box<dyn Error>> {
    restore_after_sigkill(Some(Duration::from_millis(1300)), false, true)
}

fn restore_after_sigkill(
    stall: Option<Duration>,
    expect_stop: bool,
    delay_recovery: bool,
) -> Result<(), Box<dyn Error>> {
    // Existing attach, attach-or-create, and a newly created attached session
    // all use the same server recovery ownership boundary.
    for args in [
        vec!["attach-session", "-t", "alpha"],
        vec!["new-session", "-A", "-s", "alpha"],
        vec!["new-session", "-s", "beta"],
    ] {
        let harness = CliHarness::new("attach-sigkill-restore")?;
        let _daemon = harness.start_hidden_daemon()?;
        let socket = harness.socket_path().to_str().ok_or("non-UTF8 socket")?;
        assert_success(&harness.run(&["-S", socket, "new-session", "-d", "-s", "alpha"])?);
        let mut explicit_args = vec!["-S", socket];
        explicit_args.extend(args);
        let mut attach = AttachedSession::spawn_command_configured(
            &harness,
            &explicit_args,
            TerminalSize::new(80, 24),
            |command| {
                command.env("TERM", "xterm-256color");
            },
        )?;
        attach.wait_for_raw_mode(Duration::from_secs(5))?;
        read_until_contains(attach.master_mut(), "\x1b[?2004h", Duration::from_secs(5))?;
        let child = attach.child_mut();
        let pid = child.id();
        let proc = format!("/proc/{pid}");
        let stat = fs::read_to_string(format!("{proc}/stat"))?;
        let birth = stat
            .rsplit_once(") ")
            .ok_or("bad proc stat")?
            .1
            .split_whitespace()
            .nth(19)
            .ok_or("missing process birth")?
            .to_owned();
        let argv = fs::read(format!("{proc}/cmdline"))?;
        eprintln!("owned client pid={pid} birth={birth} argv={argv:?}");
        let tty = fs::read_link(format!("{proc}/fd/0"))?;
        let server_pid = harness.run(&["-S", socket, "display-message", "-p", "#{pid}"])?;
        assert!(server_pid.status.success());
        let server_pid = String::from_utf8(server_pid.stdout)?
            .trim()
            .parse::<u32>()?;
        assert!(
            fs::read_dir(format!("/proc/{server_pid}/fd"))?.any(|fd| {
                fd.ok()
                    .and_then(|fd| fs::read_link(fd.path()).ok())
                    .as_ref()
                    == Some(&tty)
            }),
            "daemon must hold the captured tty before client death"
        );
        if stall.is_some() {
            // A separate nonblocking description leaves the client's flags
            // unchanged. Hold the master undrained through death and recovery.
            let mut filler = OpenOptions::new()
                .write(true)
                .custom_flags(
                    (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY).bits() as i32,
                )
                .open(format!("{proc}/fd/0"))?;
            let deadline = Instant::now() + Duration::from_millis(300);
            let mut admitted = 0;
            let mut blocked = false;
            while Instant::now() < deadline {
                match filler.write(&[b'X'; 4096]) {
                    Ok(n) => admitted += n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        blocked = true;
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            assert!(admitted > 0 && blocked, "PTY must reach EAGAIN");
            eprintln!("saturated PTY admitted={admitted}");
        }
        assert!(attach.child_mut().try_wait()?.is_none());
        let stat = fs::read_to_string(format!("{proc}/stat"))?;
        assert_eq!(
            stat.rsplit_once(") ").unwrap().1.split_whitespace().nth(19),
            Some(birth.as_str())
        );
        assert_eq!(fs::read(format!("{proc}/cmdline"))?, argv);
        // Model a daemon that cannot schedule recovery until after the old
        // wall-clock stall. Only this harness's recorded daemon is paused.
        let mut paused = delay_recovery
            .then(|| PausedServer::pause(server_pid))
            .transpose()?;
        kill_process(
            Pid::from_raw(i32::try_from(pid)?).ok_or("bad pid")?,
            Signal::KILL,
        )?;
        if let Some(stall) = stall {
            assert_eq!(attach.child_mut().wait()?.signal(), Some(9));
            std::thread::sleep(stall);
            if let Some(paused) = paused.as_mut() {
                paused.resume()?;
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while !rustix::termios::tcgetattr(attach.master_mut())?
                .local_modes
                .contains(rustix::termios::LocalModes::ICANON)
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            attach.assert_restored()?;
            // Recovery may wait for this PTY, but must not hold the daemon's
            // dispatch/mutation locks or block unrelated requests.
            let started = Instant::now();
            assert!(harness
                .run(&["-S", socket, "display-message", "-p", "#{pid}"])?
                .status
                .success());
            assert!(started.elapsed() < Duration::from_millis(500));
        }
        if !expect_stop {
            // The one-second write deadline starts when the blocking recovery
            // task runs, not when the client dies. Draining after a fixed sleep
            // can unblock a late-starting task and manufacture stop bytes.
            // Observe completion without reading the master, with a finite bound.
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let mut owns_recovery = false;
                for fd in fs::read_dir(format!("/proc/{server_pid}/fd"))? {
                    if let Ok(target) = fs::read_link(fd?.path()) {
                        owns_recovery |=
                            target == tty || target.to_str() == Some("anon_inode:[pidfd]");
                    }
                }
                if !owns_recovery {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "undrained recovery must release its handles"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let (status, mut output) = attach.wait_for_exit_with_output(Duration::from_secs(5))?;
        assert_eq!(status.signal(), Some(9));
        if !expect_stop {
            assert!(!output.windows(8).any(|bytes| bytes == b"\x1b[?1049l"));
            for fd in fs::read_dir(format!("/proc/{server_pid}/fd"))? {
                if let Ok(target) = fs::read_link(fd?.path()) {
                    assert_ne!(target, tty, "timed-out recovery must release the tty");
                    assert_ne!(target.to_str(), Some("anon_inode:[pidfd]"));
                }
            }
            attach.assert_restored()?;
            continue;
        }
        // Client exit and the server's cleanup are independent events. Keep the
        // PTY master alive and drain it until the server emits its stop bytes.
        let deadline = Instant::now() + Duration::from_secs(2);
        while !output.windows(8).any(|bytes| bytes == b"\x1b[?1049l") && Instant::now() < deadline {
            output.extend(drain_attach_output_bytes(attach.master_mut())?);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            output.windows(8).any(|bytes| bytes == b"\x1b[?1049l"),
            "server must exit the alternate screen after client death: {output:?}"
        );
        assert!(output.windows(8).any(|bytes| bytes == b"\x1b[?2004l"));
        assert!(output.ends_with(b"\x1b[?25h"));
        attach.assert_restored()?;
    }
    Ok(())
}

// Keep cleanup safe even when an assertion fails with the daemon paused.
struct PausedServer {
    pid: u32,
    stat_birth: String,
    argv: Vec<u8>,
    paused: bool,
}

impl PausedServer {
    fn pause(pid: u32) -> Result<Self, Box<dyn Error>> {
        let (stat_birth, argv) = Self::identity(pid)?;
        eprintln!("owned delayed daemon pid={pid} birth={stat_birth} argv={argv:?}");
        let mut server = Self {
            pid,
            stat_birth,
            argv,
            paused: false,
        };
        server.signal(Signal::STOP)?;
        server.paused = true;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !fs::read_to_string(format!("/proc/{pid}/stat"))?
            .rsplit_once(") ")
            .ok_or("bad daemon stat")?
            .1
            .starts_with("T ")
        {
            assert!(
                Instant::now() < deadline,
                "owned daemon must stop before client death"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(server)
    }

    fn identity(pid: u32) -> Result<(String, Vec<u8>), Box<dyn Error>> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
        let birth = stat
            .rsplit_once(") ")
            .ok_or("bad daemon stat")?
            .1
            .split_whitespace()
            .nth(19)
            .ok_or("missing daemon birth")?
            .to_owned();
        Ok((birth, fs::read(format!("/proc/{pid}/cmdline"))?))
    }

    fn signal(&self, signal: Signal) -> Result<(), Box<dyn Error>> {
        assert_eq!(
            Self::identity(self.pid)?,
            (self.stat_birth.clone(), self.argv.clone())
        );
        kill_process(
            Pid::from_raw(i32::try_from(self.pid)?).ok_or("bad daemon pid")?,
            signal,
        )?;
        Ok(())
    }

    fn resume(&mut self) -> Result<(), Box<dyn Error>> {
        self.signal(Signal::CONT)?;
        self.paused = false;
        Ok(())
    }
}

impl Drop for PausedServer {
    fn drop(&mut self) {
        if self.paused {
            let _ = self.resume();
        }
    }
}
