#![cfg(unix)]

mod common;

use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::{
    assert_success, cli_command_lock_owner, output_under_cli_command_lock, stderr, stdout,
    CliHarness, CLI_COMMAND_LOCK_LONG_WAIT,
};

fn wait_until(
    what: &str,
    timeout: Duration,
    mut condition: impl FnMut() -> bool,
) -> Result<(), Box<dyn Error>> {
    let deadline = Instant::now() + timeout;
    while !condition() {
        if Instant::now() >= deadline {
            return Err(format!("timed out after {timeout:?} waiting until {what}").into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn lock_held_here() -> bool {
    cli_command_lock_owner() == Some(std::process::id())
}

#[test]
fn long_cli_wait_lets_another_cli_command_run() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("cli-lock-long-wait")?;
    let _daemon = harness.start_hidden_daemon()?;
    assert_success(&harness.run(&["new-session", "-d", "-s", "alpha", "cat"])?);

    thread::scope(|scope| -> Result<(), Box<dyn Error>> {
        // The wait can only succeed through the second command below; with
        // the lock held for the whole wait, that command queues behind it
        // until the wait times out.
        let waiter = scope.spawn(|| {
            harness
                .run(&[
                    "wait-pane",
                    "-t",
                    "alpha:0.0",
                    "--text",
                    "LOCK_RELEASED",
                    "--timeout",
                    "10s",
                ])
                .map_err(|error| error.to_string())
        });
        wait_until(
            "the waiting command holds the CLI lock",
            Duration::from_secs(5),
            lock_held_here,
        )?;

        let release = harness.run(&["send-keys", "-t", "alpha:0.0", "LOCK_RELEASED", "Enter"]);
        let waited = waiter.join().map_err(|_| "waiting CLI thread panicked")??;
        assert_success(&release?);
        assert_eq!(
            waited.status.code(),
            Some(0),
            "the wait must end through a CLI command run while it waited\nstdout:\n{}\nstderr:\n{}",
            stdout(&waited),
            stderr(&waited)
        );
        Ok(())
    })
}

#[test]
fn cli_lock_stays_held_until_the_daemon_socket_exists() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("cli-lock-startup")?;
    let socket = harness.tmpdir().join("late-daemon.sock");
    let release = harness.tmpdir().join("release");
    // Bounded so a failed assertion cannot leave the command running forever.
    let script = format!(
        "i=0; while [ ! -e '{}' ] && [ $i -lt 1000 ]; do sleep 0.01; i=$((i+1)); done",
        release.display()
    );
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    thread::scope(|scope| -> Result<(), Box<dyn Error>> {
        let runner = scope.spawn(|| output_under_cli_command_lock(command, &socket));
        // Declared after `runner`, so it releases the command before the
        // scope joins it, even when an assertion below panics.
        let release_guard = ReleaseOnDrop(&release);
        wait_until(
            "the command holds the CLI lock",
            Duration::from_secs(5),
            lock_held_here,
        )?;
        thread::sleep(CLI_COMMAND_LOCK_LONG_WAIT * 3);
        assert!(
            lock_held_here() && !runner.is_finished(),
            "a long command must keep the lock while its daemon socket is absent"
        );

        fs::write(&socket, b"")?;
        wait_until(
            "the long wait releases the CLI lock",
            Duration::from_secs(5),
            || !lock_held_here(),
        )?;
        assert!(
            !runner.is_finished(),
            "the lock must be released while the command is still waiting"
        );
        drop(release_guard);
        let output = runner.join().map_err(|_| "lock runner panicked")??;
        assert_eq!(output.status.code(), Some(0));
        Ok(())
    })
}

#[test]
fn command_window_keeps_other_cli_commands_out_until_it_closes() -> Result<(), Box<dyn Error>> {
    let mut harness = CliHarness::new("cli-lock-window")?;
    let _daemon = harness.start_hidden_daemon()?;
    let socket = harness.socket_path().to_owned();
    let window = harness.command_window()?;
    let mut outsider = Command::new("/bin/sh");
    outsider
        .args(["-c", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    thread::scope(|scope| -> Result<(), Box<dyn Error>> {
        let competitor = scope.spawn(|| output_under_cli_command_lock(outsider, &socket));
        // A per-command lock is free between two commands, so the competitor
        // would take it there and the next command would queue behind it.
        for args in [
            &["new-session", "-d", "-s", "alpha", "cat"][..],
            &["rename-session", "-t", "alpha", "beta"][..],
        ] {
            assert_success(&window.run(args)?);
            thread::sleep(CLI_COMMAND_LOCK_LONG_WAIT);
            assert!(
                lock_held_here() && !competitor.is_finished(),
                "a command window must hold the CLI lock between its commands"
            );
        }

        drop(window);
        let output = competitor
            .join()
            .map_err(|_| "competing CLI thread panicked")??;
        assert_eq!(output.status.code(), Some(0));
        Ok(())
    })
}

struct ReleaseOnDrop<'a>(&'a Path);

impl Drop for ReleaseOnDrop<'_> {
    fn drop(&mut self) {
        let _ = fs::write(self.0, b"");
    }
}

// Inspect before spawning: the red regression must never touch a default socket.
fn assert_cli_isolation(command: &Command, socket: &Path) {
    let args: Vec<_> = command.get_args().collect();
    assert_eq!(args.first().copied(), Some(std::ffi::OsStr::new("-S")));
    assert_eq!(args.get(1).copied(), Some(socket.as_os_str()));
}

fn assert_clean_multiplexer_environment(command: &Command) {
    let environment: std::collections::BTreeMap<_, _> = command.get_envs().collect();
    for name in ["RMUX", "RMUX_PANE", "TMUX", "TMUX_PANE"] {
        assert_eq!(
            environment.get(std::ffi::OsStr::new(name)),
            Some(&None),
            "{name} must be explicitly removed before a test launch"
        );
    }
}

#[test]
fn cli_isolation_base_command_pins_socket() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("cli-isolation-base")?;
    assert_cli_isolation(&harness.base_command(), harness.socket_path());
    Ok(())
}

#[test]
fn cli_isolation_removes_all_inherited_multiplexer_hints() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("cli-isolation-env")?;
    assert_clean_multiplexer_environment(&harness.base_command());
    assert_clean_multiplexer_environment(&harness.hidden_daemon_command());
    Ok(())
}

#[test]
fn cli_isolation_command_window_pins_socket() -> Result<(), Box<dyn Error>> {
    let mut harness = CliHarness::new("cli-isolation-window")?;
    let socket = harness.socket_path().to_owned();
    let window = harness.command_window()?;
    assert_cli_isolation(&window.base_command(), &socket);
    assert_clean_multiplexer_environment(&window.base_command());
    Ok(())
}

#[test]
fn cli_isolation_socket_resolution_is_an_explicit_exception() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::for_socket_resolution("cli-resolution-exception")?;
    let command = harness.base_command();
    assert_eq!(command.get_args().count(), 0);
    assert_clean_multiplexer_environment(&command);
    let daemon = harness.hidden_daemon_command();
    assert_eq!(
        daemon.get_args().next(),
        Some(std::ffi::OsStr::new(rmux_client::INTERNAL_DAEMON_FLAG))
    );
    assert_clean_multiplexer_environment(&daemon);
    Ok(())
}

#[test]
fn cli_isolation_sibling_entry_paths_keep_the_selected_socket() -> Result<(), Box<dyn Error>> {
    let mut harness = CliHarness::new("cli-isolation-siblings")?;
    let socket = harness.socket_path().to_owned();
    assert_cli_isolation(&harness.base_command(), &socket);
    let _daemon = harness.start_hidden_daemon()?;
    let missing_root = harness.tmpdir().join("missing-root");
    let configure = |command: &mut Command| {
        assert_cli_isolation(command, &socket);
        assert_clean_multiplexer_environment(command);
        // A missing default root would make the product fall back to /tmp.
        // The explicit socket must remain authoritative on every public path.
        command.env("RMUX_TMPDIR", &missing_root);
    };
    assert_success(&harness.run_with(&["new-session", "-d", "-s", "isolated", "cat"], configure)?);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    assert_success(&runtime.block_on(harness.run_async(&["has-session", "-t", "isolated"]))?);
    assert_success(
        &runtime.block_on(harness.run_async_with(&["has-session", "-t", "isolated"], configure))?,
    );
    {
        let window = harness.command_window()?;
        let mut command = window.base_command();
        configure(&mut command);
        assert_success(&command.args(["has-session", "-t", "isolated"]).output()?);
        assert_success(&window.run(&["has-session", "-t", "isolated"])?);
    }
    let mut attached = common::AttachedSession::spawn_command_configured(
        &harness,
        &["attach-session", "-t", "isolated"],
        rmux_pty::TerminalSize::new(80, 24),
        configure,
    )?;
    attached.wait_for_raw_mode(Duration::from_secs(5))?;
    assert_success(&harness.run(&["detach-client"])?);
    assert!(attached.wait_for_exit(Duration::from_secs(5))?.success());
    attached.assert_restored()?;

    // Caller-supplied -S must select its endpoint without a duplicate prefix.
    let other = harness.tmpdir().join("absent.sock");
    let other_arg = other.to_str().ok_or("UTF-8 test socket")?;
    let absent = harness.run(&["-S", other_arg, "list-sessions"])?;
    assert_eq!(absent.status.code(), Some(1));
    assert!(stderr(&absent).contains(other_arg), "{}", stderr(&absent));
    assert_success(&harness.run(&[
        "-S",
        socket.to_str().unwrap(),
        "has-session",
        "-t",
        "isolated",
    ])?);
    assert_success(&harness.run(&["kill-server"])?);
    Ok(())
}

#[test]
fn cli_isolation_preserves_explicit_socket_and_command_flag_boundaries(
) -> Result<(), Box<dyn Error>> {
    let mut harness = CliHarness::new("cli-isolation-flags")?;
    let other = harness.tmpdir().join("other.sock");
    let socket = other.to_str().unwrap();
    let joined = format!("-S{socket}");
    for args in [
        vec!["-S", socket, "list-sessions"],
        vec![joined.as_str(), "list-sessions"],
    ] {
        let command = harness.command(&args);
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            args.iter().map(std::ffi::OsStr::new).collect::<Vec<_>>()
        );
        assert_clean_multiplexer_environment(&command);
    }
    let signal_args = ["wait-for", "-S", "channel"];
    let signal = harness.command(&signal_args);
    assert_cli_isolation(&signal, harness.socket_path());
    assert_eq!(
        signal.get_args().skip(2).collect::<Vec<_>>(),
        signal_args.map(std::ffi::OsStr::new)
    );
    let daemon = harness.hidden_daemon_command_at(&other);
    assert_eq!(
        daemon.get_args().collect::<Vec<_>>(),
        [
            std::ffi::OsStr::new(rmux_client::INTERNAL_DAEMON_FLAG),
            other.as_os_str()
        ]
    );
    assert_clean_multiplexer_environment(&daemon);
    let window = harness.command_window()?;
    let explicit = window.command_on_socket(&other);
    assert_cli_isolation(&explicit, &other);
    assert_clean_multiplexer_environment(&explicit);
    Ok(())
}
