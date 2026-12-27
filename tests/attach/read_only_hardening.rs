//! 0.11.1 read-only hardening through the real binary and a real server.
//!
//! The server in this tree still sends detach-exec, lock and suspend orders to
//! read-only clients, exactly like a 0.11.0 server. Every full-CLI terminal
//! attach entry must therefore refuse them locally: `attach-session -r`,
//! `attach-session -f read-only` and `new-session -A -f read-only`. Ordinary
//! clients attached beside them still obey the same orders.
//!
//! Clients own their PTY as controlling terminal, as in a real terminal, so an
//! obeyed lock or detach-exec command really runs and leaves its marker.

use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::common::{
    assert_success, drain_attach_output, drain_attach_output_bytes, executable_fixture,
    prepare_canonical_termios, stdout, CliHarness, DaemonGuard,
};
use rmux_pty::{PtyPair, TerminalSize};
use rustix::termios::{tcgetattr, LocalModes};

const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// Long enough for a lock or detach command to have run had it been obeyed.
const OBEY_GRACE: Duration = Duration::from_millis(500);
const POLL_SLICE: Duration = Duration::from_millis(20);

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

#[test]
fn attach_dash_r_detaches_without_running_detach_exec_command() -> TestResult {
    let fixture = Fixture::start("ro-harden-attach-r")?;
    let mut ordinary = fixture.attach("ordinary", &["attach-session", "-t", "demo"])?;
    let mut hardened = fixture.attach("hardened", &["attach-session", "-r", "-t", "demo"])?;
    assert_eq!(fixture.client_field(&mut hardened, "client_readonly")?, "1");

    let refused = fixture.marker("hardened");
    fixture.detach_exec(&mut hardened, &refused)?;
    expect_clean_exit(&mut hardened, &mut [&mut ordinary])?;
    settle(&mut [&mut ordinary], OBEY_GRACE)?;
    assert!(!refused.exists(), "read-only client ran detach-client -E");

    let obeyed = fixture.marker("ordinary");
    fixture.detach_exec(&mut ordinary, &obeyed)?;
    expect_clean_exit(&mut ordinary, &mut [])?;
    assert!(obeyed.exists(), "ordinary client must still run -E");
    Ok(())
}

#[test]
fn attach_flag_read_only_ignores_lock_and_suspend_but_keeps_output() -> TestResult {
    let fixture = Fixture::start("ro-harden-attach-f")?;
    let mut ordinary = fixture.attach("ordinary", &["attach-session", "-t", "demo"])?;
    let mut hardened = fixture.attach(
        "hardened",
        &["attach-session", "-f", "read-only", "-t", "demo"],
    )?;
    assert_eq!(fixture.client_field(&mut hardened, "client_readonly")?, "1");
    let hardened_name = fixture.client_field(&mut hardened, "client_name")?;

    let refused = fixture.marker("hardened-lock");
    fixture.set_lock_command(&refused)?;
    fixture.rmux(&["lock-client", "-t", &hardened_name])?;
    expect_pane_output(&mut ordinary, &mut hardened, "LOCKED")?;
    assert!(!refused.exists(), "read-only client ran the lock command");

    fixture.rmux(&["suspend-client", "-t", &hardened_name])?;
    expect_pane_output(&mut ordinary, &mut hardened, "SUSPENDED")?;
    assert!(
        hardened.is_running()?,
        "read-only client must stay attached"
    );
    assert!(
        !fixture
            .client_field(&mut hardened, "client_flags")?
            .contains("suspended"),
        "read-only client must not stay suspended"
    );

    let obeyed = fixture.marker("ordinary-lock");
    fixture.set_lock_command(&obeyed)?;
    let ordinary_name = fixture.client_field(&mut ordinary, "client_name")?;
    fixture.rmux(&["lock-client", "-t", &ordinary_name])?;
    let deadline = Instant::now() + IO_TIMEOUT;
    while !obeyed.exists() {
        assert!(Instant::now() < deadline, "ordinary client must still lock");
        settle(&mut [&mut ordinary, &mut hardened], POLL_SLICE)?;
    }

    assert_success(&fixture.rmux(&["detach-client", "-t", &hardened_name])?);
    expect_clean_exit(&mut hardened, &mut [&mut ordinary])?;
    assert_success(&fixture.rmux(&["detach-client", "-t", &ordinary_name])?);
    expect_clean_exit(&mut ordinary, &mut [])?;
    assert!(!refused.exists(), "read-only client ran the lock command");
    Ok(())
}

#[test]
fn new_session_attach_read_only_detaches_without_running_detach_exec_command() -> TestResult {
    let fixture = Fixture::start("ro-harden-new-session-a")?;
    let mut ordinary = fixture.attach("ordinary", &["new-session", "-A", "-s", "demo"])?;
    let mut hardened = fixture.attach(
        "hardened",
        &["new-session", "-A", "-s", "demo", "-f", "read-only"],
    )?;
    assert_eq!(fixture.client_field(&mut hardened, "client_readonly")?, "1");

    let refused = fixture.marker("hardened");
    fixture.detach_exec(&mut hardened, &refused)?;
    expect_clean_exit(&mut hardened, &mut [&mut ordinary])?;
    settle(&mut [&mut ordinary], OBEY_GRACE)?;
    assert!(!refused.exists(), "read-only new-session -A ran -E");

    let obeyed = fixture.marker("ordinary");
    fixture.detach_exec(&mut ordinary, &obeyed)?;
    expect_clean_exit(&mut ordinary, &mut [])?;
    assert!(obeyed.exists(), "ordinary new-session -A must still run -E");
    Ok(())
}

/// A `tiny-cli` binary built without debug assertions; only such a binary has
/// the fast `attach-session` path, so T-tiny runs when this names one.
const TINY_BINARY_ENV: &str = "RMUX_TEST_TINY_BINARY";
/// The tiny dispatcher's override for its full CLI helper.
const FULL_HELPER_ENV: &str = "RMUX_FULL_BINARY_PATH";

#[test]
fn tiny_attach_dash_r_detaches_without_running_detach_exec_command() -> TestResult {
    let Some(tiny) = std::env::var_os(TINY_BINARY_ENV).map(PathBuf::from) else {
        eprintln!("T-tiny not run: {TINY_BINARY_ENV} names no tiny-cli binary");
        return Ok(());
    };
    let fixture = Fixture::start("ro-harden-tiny")?;
    let mut ordinary = fixture.attach("ordinary", &["attach-session", "-t", "demo"])?;
    // The tiny binary needs a helper path to connect, but any fallback to the
    // full CLI would run this decoy instead of attaching, and leave a marker.
    let decoy_ran = fixture.marker("full-helper-decoy-ran");
    let decoy = fixture.marker("full-helper-decoy");
    executable_fixture::write_executable(
        &decoy,
        format!("#!/bin/sh\ntouch '{}'\nexit 97\n", decoy_ran.display()),
        0o700,
    )?;
    let tiny = TinyBinary {
        binary: tiny,
        helper: decoy,
    };
    let mut hardened = Client::spawn(
        &fixture,
        "hardened",
        Some(&tiny),
        &["attach-session", "-r", "-t", "demo"],
    )?;
    read_until(&mut hardened, &mut [&mut ordinary], "[demo]")?;
    hardened.assert_raw_mode()?;
    assert_eq!(fixture.client_field(&mut hardened, "client_readonly")?, "1");

    let refused = fixture.marker("hardened");
    fixture.detach_exec(&mut hardened, &refused)?;
    expect_clean_exit(&mut hardened, &mut [&mut ordinary])?;
    settle(&mut [&mut ordinary], OBEY_GRACE)?;
    assert!(
        !refused.exists(),
        "tiny read-only client ran detach-client -E"
    );
    assert!(
        !decoy_ran.exists(),
        "tiny attach -r fell back to the full CLI"
    );

    let obeyed = fixture.marker("ordinary");
    fixture.detach_exec(&mut ordinary, &obeyed)?;
    expect_clean_exit(&mut ordinary, &mut [])?;
    assert!(obeyed.exists(), "ordinary client must still run -E");
    Ok(())
}

/// A tiny-cli binary and the full-helper path it is given.
struct TinyBinary {
    binary: PathBuf,
    helper: PathBuf,
}

/// A private server with one session `demo`, always addressed with `-S`.
///
/// Fields drop in order: the daemon stops before its harness directory goes.
struct Fixture {
    _daemon: DaemonGuard,
    harness: CliHarness,
    markers: PathBuf,
}

impl Fixture {
    fn start(label: &str) -> TestResult<Self> {
        let harness = CliHarness::new(label)?;
        let daemon = harness.start_hidden_daemon()?;
        let markers = harness.tmpdir().join("markers");
        std::fs::create_dir_all(&markers)?;
        let fixture = Self {
            _daemon: daemon,
            harness,
            markers,
        };
        assert_success(&fixture.rmux(&["new-session", "-d", "-s", "demo"])?);
        Ok(fixture)
    }

    fn marker(&self, label: &str) -> PathBuf {
        self.markers.join(label)
    }

    fn with_socket<'a>(&'a self, args: &[&'a str]) -> Vec<&'a str> {
        let socket = self
            .harness
            .socket_path()
            .to_str()
            .expect("harness socket path is UTF-8");
        let mut full = vec!["-S", socket];
        full.extend_from_slice(args);
        full
    }

    fn rmux(&self, args: &[&str]) -> TestResult<Output> {
        self.harness.run(&self.with_socket(args))
    }

    /// Spawns an attach client and waits for its first status line.
    fn attach(&self, label: &str, args: &[&str]) -> TestResult<Client> {
        let mut client = Client::spawn(self, label, None, args)?;
        read_until(&mut client, &mut [], "[demo]")?;
        client.assert_raw_mode()?;
        Ok(client)
    }

    fn client_field(&self, session: &mut Client, field: &str) -> TestResult<String> {
        let tty = session.tty()?;
        let format = format!("#{{client_tty}} #{{{field}}}");
        let listed = self.rmux(&["list-clients", "-F", &format])?;
        assert_eq!(listed.status.code(), Some(0), "list-clients: {listed:?}");
        stdout(&listed)
            .lines()
            .find_map(|line| {
                line.split_once(' ')
                    .filter(|(line_tty, _)| *line_tty == tty)
                    .map(|(_, value)| value.to_owned())
            })
            .ok_or_else(|| format!("client {tty} not listed for {field}").into())
    }

    /// Sends `detach-client -E` to one client; the caller's status belongs to
    /// the server lot and is not asserted here.
    fn detach_exec(&self, session: &mut Client, marker: &Path) -> TestResult<Output> {
        let name = self.client_field(session, "client_name")?;
        let command = format!("touch '{}'", marker.display());
        self.rmux(&["detach-client", "-t", &name, "-E", &command])
    }

    fn set_lock_command(&self, marker: &Path) -> TestResult {
        let command = format!("touch '{}'", marker.display());
        assert_success(&self.rmux(&["set-option", "-g", "lock-command", &command])?);
        Ok(())
    }
}

/// Runs the client under a session-leader `sh` so the client exits like a
/// process of a real terminal and the shell can record the terminal modes
/// before and after it, while the TTY is still valid.
const CLIENT_WRAPPER: &str = r#"tty > "$1"; stty -a > "$2"; after=$3; shift 3
"$@"; status=$?
stty -a > "$after"; exit $status"#;

/// An attached client whose PTY is the controlling terminal of its session.
///
/// A session's terminal output is drained on exit, so the master is always
/// read while waiting; the drop path kills the session, drains and closes.
struct Client {
    master: File,
    terminal: File,
    child: Child,
    files: ClientFiles,
}

struct ClientFiles {
    tty: PathBuf,
    modes_before: PathBuf,
    modes_after: PathBuf,
}

impl Client {
    /// `tiny` replaces the candidate binary for T-tiny.
    fn spawn(
        fixture: &Fixture,
        label: &str,
        tiny: Option<&TinyBinary>,
        args: &[&str],
    ) -> TestResult<Self> {
        let pty = PtyPair::open_with_size(TerminalSize::new(80, 24))?;
        let master = File::from(pty.master().try_clone()?.into_owned_fd()?);
        let terminal = File::from(pty.slave().try_clone()?.into_owned_fd());
        prepare_canonical_termios(&terminal)?;
        let files = ClientFiles {
            tty: fixture.marker(&format!("{label}.tty")),
            modes_before: fixture.marker(&format!("{label}.modes-before")),
            modes_after: fixture.marker(&format!("{label}.modes-after")),
        };

        let base = fixture.harness.base_command();
        let mut command = Command::new("/bin/sh");
        for (key, value) in base.get_envs() {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
        command
            .args(["-c", CLIENT_WRAPPER, "sh"])
            .args([&files.tty, &files.modes_before, &files.modes_after])
            .env_remove(FULL_HELPER_ENV)
            .arg(tiny.map_or(base.get_program(), |tiny| tiny.binary.as_os_str()))
            .args(fixture.with_socket(args))
            .stdin(Stdio::from(pty.slave().try_clone()?.into_owned_fd()))
            .stdout(Stdio::from(pty.slave().try_clone()?.into_owned_fd()))
            .stderr(Stdio::from(pty.slave().try_clone()?.into_owned_fd()));
        if let Some(tiny) = tiny {
            command.env(FULL_HELPER_ENV, &tiny.helper);
        }
        // SAFETY: only async-signal-safe syscalls run between fork and exec.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        drop(pty);
        let child = command.spawn()?;
        Ok(Self {
            master,
            terminal,
            child,
            files,
        })
    }

    fn assert_raw_mode(&self) -> TestResult {
        let modes = tcgetattr(&self.terminal)?.local_modes;
        assert!(!modes.contains(LocalModes::ICANON), "{modes:?}");
        Ok(())
    }

    fn tty(&self) -> TestResult<String> {
        Ok(std::fs::read_to_string(&self.files.tty)?.trim().to_owned())
    }

    fn send_bytes(&mut self, bytes: &[u8]) -> TestResult {
        self.master.write_all(bytes)?;
        self.master.flush()?;
        Ok(())
    }

    fn is_running(&mut self) -> TestResult<bool> {
        Ok(self.child.try_wait()?.is_none())
    }

    /// The terminal modes after the client must equal those before it.
    fn assert_restored(&self) -> TestResult {
        let comparable = |path: &Path| -> TestResult<Vec<String>> {
            let mut modes: Vec<String> = std::fs::read_to_string(path)?
                .split_whitespace()
                // macOS sets `pendin` on re-entering canonical mode.
                .filter(|token| token.trim_start_matches('-') != "pendin")
                .map(str::to_owned)
                .collect();
            modes.sort();
            Ok(modes)
        };
        let before = comparable(&self.files.modes_before)?;
        let after = comparable(&self.files.modes_after)?;
        assert!(after.iter().any(|token| token == "icanon"), "{after:?}");
        assert_eq!(before, after, "attach client left terminal modes changed");
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            if let Ok(pid) = libc::pid_t::try_from(self.child.id()) {
                // SAFETY: signals only the unreaped session this test created.
                unsafe { libc::kill(-pid, libc::SIGKILL) };
            }
        }
        let deadline = Instant::now() + IO_TIMEOUT;
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            let _ = drain_attach_output(&mut self.master);
            thread::sleep(POLL_SLICE);
        }
    }
}

/// Drains every client for `duration` so no client blocks on a full PTY.
fn settle(sessions: &mut [&mut Client], duration: Duration) -> TestResult {
    let deadline = Instant::now() + duration;
    loop {
        for session in sessions.iter_mut() {
            drain_attach_output(&mut session.master)?;
        }
        if Instant::now() >= deadline {
            return Ok(());
        }
        thread::sleep(POLL_SLICE);
    }
}

/// Reads `target` until `needle` appears, draining the other clients.
fn read_until(target: &mut Client, others: &mut [&mut Client], needle: &str) -> TestResult<String> {
    let deadline = Instant::now() + IO_TIMEOUT;
    let mut seen = Vec::new();
    loop {
        seen.extend(drain_attach_output_bytes(&mut target.master)?);
        let text = String::from_utf8_lossy(&seen).into_owned();
        if text.contains(needle) {
            return Ok(text);
        }
        if Instant::now() >= deadline {
            return Err(format!("timed out waiting for {needle:?}: {text:?}").into());
        }
        settle(others, POLL_SLICE)?;
    }
}

/// Proves the spectator still renders pane output after a refused order:
/// the ordinary client types a command whose output alone contains `word`.
fn expect_pane_output(typist: &mut Client, spectator: &mut Client, word: &str) -> TestResult {
    settle(&mut [&mut *typist, &mut *spectator], OBEY_GRACE)?;
    let (head, tail) = word.split_at(1);
    typist.send_bytes(format!("printf '{head}%s\\n' {tail}\r").as_bytes())?;
    read_until(spectator, &mut [typist], word)?;
    Ok(())
}

/// Waits for a detached client: exit status 0 and its termios restored.
fn expect_clean_exit(session: &mut Client, others: &mut [&mut Client]) -> TestResult {
    let deadline = Instant::now() + IO_TIMEOUT;
    let mut output = Vec::new();
    let status = loop {
        output.extend(drain_attach_output_bytes(&mut session.master)?);
        if let Some(status) = session.child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            return Err("attached client did not exit".into());
        }
        settle(others, POLL_SLICE)?;
    };
    assert_eq!(
        status.code(),
        Some(0),
        "client output: {:?}",
        String::from_utf8_lossy(&output)
    );
    session.assert_restored()?;
    Ok(())
}
