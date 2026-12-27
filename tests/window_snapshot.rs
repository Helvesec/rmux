#![cfg(unix)]

mod common;

use std::error::Error;
use std::ffi::OsStr;
use std::fs;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use common::{
    assert_success, output_under_cli_command_lock, stdout, wait_for_socket_directory_empty,
    CliHarness,
};
use rmux_proto::RmuxWindowSnapshot;

const SHUTDOWN_CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

// Snapshot commands share the CLI harness isolation policy.
fn snapshot_command(harness: &CliHarness, args: &[&str]) -> Command {
    let mut command = harness.base_command();
    command.args(args);
    for name in ["RMUX", "RMUX_PANE", "TMUX", "TMUX_PANE"] {
        command.env_remove(name);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn run_snapshot(harness: &CliHarness, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    Ok(output_under_cli_command_lock(
        snapshot_command(harness, args),
        harness.socket_path(),
    )?)
}

#[test]
fn snapshot_commands_explicitly_isolate_socket_and_environment() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("snapshot-command-isolation")?;
    // Inspect only: a broken isolation policy must fail before any CLI is spawned.
    for args in [
        vec!["new-session", "-d", "-s", "snapshot"],
        vec!["export-window-snapshot", "-t", "snapshot:0"],
        vec![
            "restore-window-snapshot",
            "-t",
            "snapshot:0",
            "snapshot.json",
        ],
        vec!["kill-server"],
    ] {
        let command = snapshot_command(&harness, &args);
        let actual: Vec<_> = command.get_args().collect();
        let mut expected = vec![OsStr::new("-S"), harness.socket_path().as_os_str()];
        expected.extend(args.iter().map(OsStr::new));
        assert_eq!(
            actual, expected,
            "snapshot CLI requires its explicit private socket"
        );
        for name in ["RMUX", "RMUX_PANE", "TMUX", "TMUX_PANE"] {
            assert!(
                command
                    .get_envs()
                    .any(|(key, value)| key == name && value.is_none()),
                "snapshot CLI must explicitly remove {name}"
            );
        }
    }
    Ok(())
}

fn export(harness: &CliHarness) -> Result<RmuxWindowSnapshot, Box<dyn Error>> {
    let output = run_snapshot(harness, &["export-window-snapshot", "-t", "snapshot:0"])?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    Ok(serde_json::from_str(&stdout(&output))?)
}

fn create(harness: &CliHarness) -> Result<(), Box<dyn Error>> {
    assert_success(&run_snapshot(
        harness,
        &[
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "snapshot",
            "-x",
            "120",
            "-y",
            "40",
        ],
    )?);
    Ok(())
}

#[test]
fn snapshot_rejects_respawned_pane_window_and_restarted_daemon() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("snapshot-runtime-birth")?;
    let _cleanup = harness.auto_start_cleanup()?;
    create(&harness)?;
    let snapshot = export(&harness)?;
    let path = harness.tmpdir().join("snapshot.json");
    fs::write(&path, serde_json::to_vec(&snapshot)?)?;
    let path = path.to_str().unwrap();
    for command in ["respawn-pane", "respawn-window"] {
        let runtime_before = stdout(&run_snapshot(
            &harness,
            &[
                "list-panes",
                "-t",
                "snapshot:0",
                "-F",
                "#{pane_id} #{pane_pid} #{pane_tty}",
            ],
        )?);
        assert_success(&run_snapshot(
            &harness,
            &[command, "-k", "-t", "snapshot:0"],
        )?);
        let before = export(&harness)?;
        assert_eq!(before.window_id, snapshot.window_id);
        assert_eq!(before.active_pane, snapshot.active_pane);
        assert_ne!(before.runtimes, snapshot.runtimes);
        let runtime_after = stdout(&run_snapshot(
            &harness,
            &[
                "list-panes",
                "-t",
                "snapshot:0",
                "-F",
                "#{pane_id} #{pane_pid} #{pane_tty}",
            ],
        )?);
        assert_ne!(runtime_before, runtime_after);
        let rejected = run_snapshot(
            &harness,
            &["restore-window-snapshot", "-t", "snapshot:0", path],
        )?;
        assert_eq!(rejected.status.code(), Some(1));
        assert_eq!(
            export(&harness)?,
            before,
            "rejection must preserve the new runtime state"
        );
    }
    assert_success(&run_snapshot(&harness, &["kill-server"])?);
    wait_for_socket_directory_empty(harness.socket_path(), SHUTDOWN_CLEANUP_TIMEOUT)?;
    create(&harness)?;
    let before = export(&harness)?;
    assert_eq!(before.session_id, snapshot.session_id);
    assert_eq!(before.window_id, snapshot.window_id);
    assert_eq!(before.active_pane, snapshot.active_pane);
    assert_ne!(before.runtimes, snapshot.runtimes);
    let rejected = run_snapshot(
        &harness,
        &["restore-window-snapshot", "-t", "snapshot:0", path],
    )?;
    assert_eq!(rejected.status.code(), Some(1));
    assert_eq!(export(&harness)?, before);
    Ok(())
}

#[test]
fn snapshot_runtime_guard_survives_linking_and_layout_restore() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("snapshot-linked-runtime")?;
    let _cleanup = harness.auto_start_cleanup()?;
    create(&harness)?;
    assert_success(&run_snapshot(
        &harness,
        &["split-window", "-d", "-t", "snapshot:0"],
    )?);
    let snapshot = export(&harness)?;
    assert_success(&run_snapshot(
        &harness,
        &["new-session", "-d", "-s", "alias"],
    )?);
    assert_success(&run_snapshot(
        &harness,
        &["link-window", "-s", "snapshot:0", "-t", "alias:1"],
    )?);
    assert_success(&run_snapshot(
        &harness,
        &["select-layout", "-t", "alias:1", "even-vertical"],
    )?);
    let path = harness.tmpdir().join("snapshot.json");
    fs::write(&path, serde_json::to_vec(&snapshot)?)?;
    assert_success(&run_snapshot(
        &harness,
        &[
            "restore-window-snapshot",
            "-t",
            "snapshot:0",
            path.to_str().unwrap(),
        ],
    )?);
    assert_eq!(export(&harness)?, snapshot);
    let alias = run_snapshot(&harness, &["export-window-snapshot", "-t", "alias:1"])?;
    assert!(
        alias.status.success(),
        "{}",
        String::from_utf8_lossy(&alias.stderr)
    );
    assert!(alias.stderr.is_empty());
    let alias: RmuxWindowSnapshot = serde_json::from_str(&stdout(&alias))?;
    assert_eq!(alias.runtimes, snapshot.runtimes);
    assert_eq!(alias.window_id, snapshot.window_id);
    Ok(())
}
