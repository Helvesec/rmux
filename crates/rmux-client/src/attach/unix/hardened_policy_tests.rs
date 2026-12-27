//! Test 9 of the 0.11.1 read-only hardening, Unix client side.
//!
//! A fake server sends every terminal order a real 0.11.0 server can still
//! send to a read-only client. Under the hardened policy nothing may run and
//! nothing may stop: lock and suspend are answered with `Unlock` while output
//! keeps flowing, and detach-exec ends the attach with `Ok(())` and a restored
//! terminal. Ordinary neighbours prove the same harness sees obedience.
//!
//! Each case runs in a child owning a controlling TTY, so an obeyed order acts
//! for real (lock commands run, `SIGTSTP` is delivered, detach-exec exits).

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rmux_proto::{encode_attach_message, AttachFrameDecoder, AttachMessage, AttachShellCommand};
use rustix::termios::{tcgetattr, LocalModes, Termios};

use crate::ClientError;

use super::tests::{
    run_selected_test_with_controlling_tty, spawn_selected_test_with_controlling_tty,
    CONTROLLING_TTY_CASE_ENV,
};
use super::{
    attach_with_terminal_with_initial_bytes, fallback_attach_stop_sequence, AttachTerminalOptions,
    AttachTerminalPolicy,
};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const HARDENED_CASE: &str = "hardened-server-orders";
const ORDINARY_ORDERS_CASE: &str = "ordinary-server-orders";
const ORDINARY_DETACH_EXEC_CASE: &str = "ordinary-detach-exec:";
const ORDINARY_DETACH_EXEC_STATUS: i32 = 7;
const FRAME_TIMEOUT: Duration = Duration::from_secs(5);

static SIGTSTP_DELIVERIES: AtomicUsize = AtomicUsize::new(0);

extern "C" fn count_sigtstp(_signal: libc::c_int) {
    SIGTSTP_DELIVERIES.fetch_add(1, Ordering::SeqCst);
}

/// A handled `SIGTSTP` is delivered even in the child's orphaned process
/// group, so an obeyed `Suspend` becomes observable instead of discarded.
fn count_sigtstp_deliveries() {
    let handler = count_sigtstp as extern "C" fn(libc::c_int);
    // SAFETY: the handler only touches an atomic counter.
    let previous = unsafe { libc::signal(libc::SIGTSTP, handler as libc::sighandler_t) };
    assert_ne!(previous, libc::SIG_ERR, "install SIGTSTP counter");
}

fn controlling_tty_case() -> Option<String> {
    std::env::var(CONTROLLING_TTY_CASE_ENV).ok()
}

#[test]
fn hardened_client_refuses_every_terminal_order_from_an_old_server() -> TestResult {
    if controlling_tty_case().as_deref() != Some(HARDENED_CASE) {
        // The bare detach-exec case writes the attach-stop cleanup to the
        // TTY, so libtest's `ok` may share a line with escape sequences.
        let (test_name, status, output) = spawn_selected_test_with_controlling_tty(
            module_path!(),
            "hardened_client_refuses_every_terminal_order_from_an_old_server",
            HARDENED_CASE,
        )?;
        let output = String::from_utf8_lossy(&output);
        let passed = output
            .lines()
            .filter(|line| line.starts_with("test result: ok. 1 passed; 0 failed;"))
            .count();
        assert!(
            status.success() && passed == 1 && output.contains(&test_name),
            "{test_name} failed with {status}: {output}"
        );
        eprintln!("controlling-TTY child {test_name}: {status}\n{output}");
        return Ok(());
    }

    count_sigtstp_deliveries();
    let markers = MarkerDir::create("hardened")?;
    let original = tcgetattr(io::stdin())?;
    let hardened = AttachTerminalPolicy::hardened();
    let mut violations = Vec::new();

    for (label, order) in lock_and_suspend_orders(&markers) {
        eprintln!("{label}: starting attach");
        let mut attach = FakeAttach::start(hardened)?;
        attach.expect_output_after(AttachMessage::Data(b"before\r\n".to_vec()), b"before")?;
        attach.send(order)?;
        attach
            .wait_for_unlock()
            .map_err(|error| format!("{label}: {error}"))?;
        let after = format!("after-{label}\r\n").into_bytes();
        attach.expect_output_after(AttachMessage::Data(after.clone()), &after)?;
        eprintln!("{label}: output received; detaching");
        attach.finish_with_plain_detach()?;
        if markers.exists(label) {
            violations.push(format!("{label}: ran the server lock command"));
        }
    }
    if SIGTSTP_DELIVERIES.load(Ordering::SeqCst) != 0 {
        violations.push("suspend: stopped itself with SIGTSTP".to_owned());
    }
    if !violations.is_empty() {
        // Reported before detach-exec, which ends an obeying process.
        eprintln!("hardened lock/suspend violations: {violations:?}");
    }

    for (label, order, sends_stop_sequence) in detach_exec_orders(&markers) {
        eprintln!("{label}: starting attach");
        let mut attach = FakeAttach::start(hardened)?;
        attach.expect_output_after(AttachMessage::Data(b"before\r\n".to_vec()), b"before")?;
        if sends_stop_sequence {
            attach.send(AttachMessage::Data(attach_stop_payload()))?;
        }
        attach.send(order)?;
        attach
            .join()
            .map_err(|error| format!("{label}: hardened detach must succeed: {error}"))?;
        if markers.exists(label) {
            violations.push(format!("{label}: ran the detach-exec command"));
        }
        assert_terminal_restored(&original, label)?;
    }
    assert!(
        violations.is_empty(),
        "hardened client obeyed: {violations:?}"
    );
    Ok(())
}

#[test]
fn ordinary_client_still_obeys_lock_and_suspend_orders() -> TestResult {
    if controlling_tty_case().as_deref() != Some(ORDINARY_ORDERS_CASE) {
        return run_selected_test_with_controlling_tty(
            module_path!(),
            "ordinary_client_still_obeys_lock_and_suspend_orders",
            ORDINARY_ORDERS_CASE,
        );
    }

    count_sigtstp_deliveries();
    let markers = MarkerDir::create("ordinary")?;
    for (label, order) in lock_and_suspend_orders(&markers) {
        let mut attach = FakeAttach::start(AttachTerminalPolicy::ordinary())?;
        attach.send(order)?;
        attach
            .wait_for_unlock()
            .map_err(|error| format!("{label}: {error}"))?;
        attach.finish_with_plain_detach()?;
        if label != "suspend" {
            assert!(markers.exists(label), "{label}: ordinary lock must run");
        }
    }
    assert_eq!(
        SIGTSTP_DELIVERIES.load(Ordering::SeqCst),
        1,
        "an ordinary client must still suspend itself"
    );
    Ok(())
}

#[test]
fn ordinary_client_still_runs_detach_exec_and_exits_with_its_status() -> TestResult {
    if let Some(marker) = controlling_tty_case()
        .as_deref()
        .and_then(|case| case.strip_prefix(ORDINARY_DETACH_EXEC_CASE))
    {
        let cwd = Path::new(marker)
            .parent()
            .ok_or("marker has a parent")?
            .to_string_lossy()
            .into_owned();
        let command = format!(
            "touch '{marker}'; exit {ORDINARY_DETACH_EXEC_STATUS}",
            marker = marker
        );
        let mut attach = FakeAttach::start(AttachTerminalPolicy::ordinary())?;
        attach.send(AttachMessage::Data(attach_stop_payload()))?;
        attach.send(AttachMessage::DetachExecShellCommand(
            AttachShellCommand::new(command, "/bin/sh".to_owned(), cwd),
        ))?;
        // The obeyed order exits this child with the command status.
        let _ = attach.join();
        return Err("ordinary detach-exec returned instead of exiting".into());
    }

    let markers = MarkerDir::create("ordinary-detach-exec")?;
    let marker = markers.path("detach-exec-shell");
    let case = format!("{ORDINARY_DETACH_EXEC_CASE}{}", marker.display());
    let (test_name, status, output) = spawn_selected_test_with_controlling_tty(
        module_path!(),
        "ordinary_client_still_runs_detach_exec_and_exits_with_its_status",
        &case,
    )?;
    assert_eq!(
        status.code(),
        Some(ORDINARY_DETACH_EXEC_STATUS),
        "{test_name}: {}",
        String::from_utf8_lossy(&output)
    );
    assert!(marker.exists(), "ordinary detach-exec must run its command");
    Ok(())
}

fn lock_and_suspend_orders(markers: &MarkerDir) -> [(&'static str, AttachMessage); 3] {
    [
        ("lock", AttachMessage::Lock(markers.touch_command("lock"))),
        (
            "lock-shell",
            AttachMessage::LockShellCommand(markers.shell_command("lock-shell")),
        ),
        ("suspend", AttachMessage::Suspend),
    ]
}

fn detach_exec_orders(markers: &MarkerDir) -> [(&'static str, AttachMessage, bool); 2] {
    [
        // A current server stops the attach screen before the order.
        (
            "detach-exec-shell",
            AttachMessage::DetachExecShellCommand(markers.shell_command("detach-exec-shell")),
            true,
        ),
        // A legacy or misbehaving server may send the bare order.
        (
            "detach-exec",
            AttachMessage::DetachExec(markers.touch_command("detach-exec")),
            false,
        ),
    ]
}

fn attach_stop_payload() -> Vec<u8> {
    let mut payload = fallback_attach_stop_sequence("xterm-256color");
    payload.extend_from_slice(b"[detached (from session demo)]\r\n");
    payload
}

fn assert_terminal_restored(original: &Termios, label: &str) -> TestResult {
    let current = tcgetattr(io::stdin())?;
    assert_eq!(
        comparable_local_modes(current.local_modes),
        comparable_local_modes(original.local_modes),
        "{label}: local modes must be restored"
    );
    assert_eq!(
        current.input_modes, original.input_modes,
        "{label}: input modes must be restored"
    );
    assert!(
        current
            .local_modes
            .contains(LocalModes::ICANON | LocalModes::ECHO),
        "{label}: terminal left in raw mode"
    );
    Ok(())
}

/// The kernel sets `PENDIN` on macOS when canonical mode is re-entered with
/// unread input; it is not part of what the client restores.
fn comparable_local_modes(mut modes: LocalModes) -> LocalModes {
    modes.remove(LocalModes::PENDIN);
    modes
}

struct MarkerDir {
    root: PathBuf,
}

impl MarkerDir {
    fn create(label: &str) -> TestResult<Self> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root = std::env::temp_dir().join(format!(
            "rmux-hardened-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    fn path(&self, label: &str) -> PathBuf {
        self.root.join(label)
    }

    fn exists(&self, label: &str) -> bool {
        self.path(label).exists()
    }

    fn touch_command(&self, label: &str) -> String {
        format!("touch '{}'", self.path(label).display())
    }

    fn shell_command(&self, label: &str) -> AttachShellCommand {
        AttachShellCommand::new(
            self.touch_command(label),
            "/bin/sh".to_owned(),
            self.root.to_string_lossy().into_owned(),
        )
    }
}

impl Drop for MarkerDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// The server half of an attach stream driven by a real terminal client.
struct FakeAttach {
    server: UnixStream,
    decoder: AttachFrameDecoder,
    output: UnixStream,
    client: thread::JoinHandle<Result<(), ClientError>>,
}

impl FakeAttach {
    fn start(policy: AttachTerminalPolicy) -> TestResult<Self> {
        let (client_stream, server) = UnixStream::pair()?;
        server.set_read_timeout(Some(FRAME_TIMEOUT))?;
        let terminal = File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let input = terminal.try_clone()?;
        let (output, output_writer) = UnixStream::pair()?;
        output.set_read_timeout(Some(FRAME_TIMEOUT))?;
        let options = AttachTerminalOptions::new().with_policy(policy);
        let client = thread::spawn(move || {
            attach_with_terminal_with_initial_bytes(
                client_stream,
                Vec::new(),
                &terminal,
                input,
                output_writer,
                options,
            )
        });
        Ok(Self {
            server,
            decoder: AttachFrameDecoder::new(),
            output,
            client,
        })
    }

    fn send(&mut self, message: AttachMessage) -> TestResult {
        self.server.write_all(&encode_attach_message(&message)?)?;
        Ok(())
    }

    fn expect_output_after(&mut self, message: AttachMessage, needle: &[u8]) -> TestResult {
        self.send(message)?;
        let mut seen = Vec::new();
        let mut buffer = [0_u8; 1024];
        while !seen.windows(needle.len()).any(|window| window == needle) {
            let read = self.output.read(&mut buffer).map_err(|error| {
                format!(
                    "output waiting for {needle:?}, seen {seen:?}, client finished={}: {error}",
                    self.client.is_finished()
                )
            })?;
            if read == 0 {
                return Err(format!("client output closed before {needle:?}").into());
            }
            seen.extend_from_slice(&buffer[..read]);
        }
        Ok(())
    }

    /// Reads client frames (resizes are expected) until `Unlock` arrives.
    fn wait_for_unlock(&mut self) -> TestResult {
        let mut buffer = [0_u8; 1024];
        loop {
            while let Some(message) = self.decoder.next_message()? {
                if message == AttachMessage::Unlock {
                    return Ok(());
                }
            }
            let read = self.server.read(&mut buffer)?;
            if read == 0 {
                return Err("client closed the stream instead of unlocking".into());
            }
            self.decoder.push_bytes(&buffer[..read]);
        }
    }

    /// Ends the attach the way a server detach does: stop sequence, then EOF.
    fn finish_with_plain_detach(mut self) -> TestResult {
        self.send(AttachMessage::Data(attach_stop_payload()))?;
        self.server.shutdown(std::net::Shutdown::Write)?;
        self.join()
    }

    /// Waits for the client to finish the attach on its own.
    fn join(self) -> TestResult {
        let result = self
            .client
            .join()
            .map_err(|_| "attach client thread panicked")?;
        drop(self.server);
        result?;
        Ok(())
    }
}
