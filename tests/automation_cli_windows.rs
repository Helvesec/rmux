#![cfg(windows)]

#[path = "support/private_endpoint.rs"]
mod private_endpoint;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

#[path = "support/windows_cli_serial.rs"]
mod windows_cli_serial;

#[test]
fn windows_socket_label_is_ascii_case_insensitive_end_to_end() -> Result<(), Box<dyn Error>> {
    let _serial_guard = windows_cli_serial::acquire("windows-socket-label-case")?;
    let base_label = unique_label("windows-socket-label-case")?;
    let start_label = base_label.to_ascii_uppercase();
    let lower_label = base_label.to_ascii_lowercase();
    let mixed_label = alternating_ascii_case(&base_label, true);
    let kill_label = alternating_ascii_case(&base_label, false);
    let _server = ForegroundServerGuard::start(start_label.clone())?;
    let session = "label-case";

    assert_success(
        rmux_command(&start_label)
            .args([
                "new-session",
                "-d",
                "-s",
                session,
                "cmd.exe",
                "/D",
                "/Q",
                "/K",
            ])
            .stdin(Stdio::null())
            .output()?,
        "start daemon under uppercase socket label",
    )?;
    assert_success(
        rmux_command(&lower_label)
            .args(["has-session", "-t", session])
            .stdin(Stdio::null())
            .output()?,
        "find session under lowercase socket label",
    )?;
    let sessions = assert_success(
        rmux_command(&mixed_label)
            .arg("list-sessions")
            .stdin(Stdio::null())
            .output()?,
        "list sessions under mixed-case socket label",
    )?;
    assert!(
        String::from_utf8(sessions.stdout)?
            .lines()
            .any(|line| line.starts_with(&format!("{session}:"))),
        "list-sessions did not report {session}"
    );
    assert_success(
        rmux_command(&kill_label)
            .arg("kill-server")
            .stdin(Stdio::null())
            .output()?,
        "kill server under another socket-label case",
    )?;
    Ok(())
}

#[test]
fn windows_automation_wait_snapshot_and_locator_work_end_to_end() -> Result<(), Box<dyn Error>> {
    let _serial_guard = windows_cli_serial::acquire("automation-cli-windows")?;
    let label = unique_label("automation-cli-windows")?;
    let _server = ServerGuard::new(label.clone());

    assert_success(
        rmux_command(&label)
            .args([
                "new-session",
                "-d",
                "-s",
                "alpha",
                "-x",
                "80",
                "-y",
                "24",
                "cmd.exe",
                "/D",
                "/K",
            ])
            .stdin(Stdio::null())
            .output()?,
        "create automation session",
    )?;
    assert_success(
        rmux_command(&label)
            .args([
                "send-keys",
                "-t",
                "alpha:0.0",
                "echo AUTOMATION_READY",
                "Enter",
            ])
            .stdin(Stdio::null())
            .output()?,
        "send automation marker",
    )?;

    let waited = run_json(
        &label,
        &[
            "wait-pane",
            "-t",
            "alpha:0.0",
            "--text",
            "AUTOMATION_READY",
            "--timeout",
            "5s",
            "--json",
        ],
    )?;
    assert_eq!(waited["schema_version"], 1);
    assert_eq!(waited["ok"], true);

    let snapshot = run_json(&label, &["pane-snapshot", "-t", "alpha:0.0", "--json"])?;
    assert_eq!(snapshot["schema_version"], 1);
    assert_eq!(snapshot["ok"], true);
    assert!(
        snapshot["text"]
            .as_str()
            .expect("snapshot text")
            .contains("AUTOMATION_READY"),
        "snapshot should expose rendered visible text: {snapshot}"
    );

    let locator = run_json(
        &label,
        &[
            "locator",
            "-t",
            "alpha:0.0",
            "--get-by-text",
            "AUTOMATION_READY",
            "--json",
        ],
    )?;
    assert_eq!(locator["schema_version"], 1);
    assert_eq!(locator["ok"], true);
    assert!(locator["count"].as_u64().unwrap_or_default() >= 1);

    assert_success(
        rmux_command(&label)
            .args([
                "expect-pane",
                "-t",
                "alpha:0.0",
                "--get-by-text",
                "AUTOMATION_READY",
                "--visible",
            ])
            .stdin(Stdio::null())
            .output()?,
        "expect automation marker",
    )?;
    Ok(())
}

#[test]
fn windows_nonzero_pane_base_index_preserves_targeted_automation_and_percent_resize(
) -> Result<(), Box<dyn Error>> {
    let _serial_guard = windows_cli_serial::acquire("automation-cli-windows-pane-base-index")?;
    let label = unique_label("automation-cli-windows-pane-base-index")?;
    let _server = ServerGuard::new(label.clone());

    assert_success(
        rmux_command(&label)
            .args([
                "new-session",
                "-d",
                "-s",
                "alpha",
                "-x",
                "80",
                "-y",
                "24",
                "cmd.exe",
                "/D",
                "/K",
            ])
            .stdin(Stdio::null())
            .output()?,
        "create pane-base-index session",
    )?;
    assert_success(
        rmux_command(&label)
            .args(["set-window-option", "-t", "alpha:0", "pane-base-index", "1"])
            .stdin(Stdio::null())
            .output()?,
        "set pane-base-index",
    )?;
    assert_success(
        rmux_command(&label)
            .args(["split-window", "-h", "-t", "alpha:0.1"])
            .stdin(Stdio::null())
            .output()?,
        "split second visible pane",
    )?;

    assert_success(
        rmux_command(&label)
            .args([
                "send-keys",
                "-t",
                "alpha:0.1",
                "echo PANE_ONE_MARKER",
                "Enter",
            ])
            .stdin(Stdio::null())
            .output()?,
        "write first pane marker",
    )?;
    assert_success(
        rmux_command(&label)
            .args([
                "wait-pane",
                "-t",
                "alpha:0.1",
                "--text",
                "PANE_ONE_MARKER",
                "--timeout",
                "8s",
            ])
            .stdin(Stdio::null())
            .output()?,
        "wait for first pane marker",
    )?;
    assert_success(
        rmux_command(&label)
            .args([
                "send-keys",
                "-t",
                "alpha:0.2",
                "--wait-next-text",
                "PANE_TWO_MARKER",
                "--timeout",
                "8s",
                "--",
                "echo PANE_TWO_MARKER",
                "Enter",
            ])
            .stdin(Stdio::null())
            .output()?,
        "write and wait for second pane marker",
    )?;

    let pane_one = run_json(&label, &["pane-snapshot", "-t", "alpha:0.1", "--json"])?;
    let pane_two = run_json(&label, &["pane-snapshot", "-t", "alpha:0.2", "--json"])?;
    let pane_one_text = pane_one["text"].as_str().expect("pane one snapshot text");
    let pane_two_text = pane_two["text"].as_str().expect("pane two snapshot text");
    assert!(pane_one_text.contains("PANE_ONE_MARKER"), "{pane_one}");
    assert!(!pane_one_text.contains("PANE_TWO_MARKER"), "{pane_one}");
    assert!(pane_two_text.contains("PANE_TWO_MARKER"), "{pane_two}");
    assert!(!pane_two_text.contains("PANE_ONE_MARKER"), "{pane_two}");

    assert_success(
        rmux_command(&label)
            .args(["resize-pane", "-t", "alpha:0.1", "-x", "60%"])
            .stdin(Stdio::null())
            .output()?,
        "percentage resize first visible pane",
    )?;
    let panes = rmux_command(&label)
        .args([
            "list-panes",
            "-t",
            "alpha:0",
            "-F",
            "#{pane_index}:#{pane_width}",
        ])
        .stdin(Stdio::null())
        .output()?;
    if !panes.status.success() {
        return Err(format!(
            "list pane widths failed: status={:?}\nstdout={}\nstderr={}",
            panes.status.code(),
            String::from_utf8_lossy(&panes.stdout),
            String::from_utf8_lossy(&panes.stderr)
        )
        .into());
    }
    let panes = String::from_utf8(panes.stdout)?;
    let pane_one_width = pane_width(&panes, 1)?;
    let pane_two_width = pane_width(&panes, 2)?;
    assert_eq!(pane_one_width, 48, "unexpected pane widths: {panes:?}");
    assert_ne!(pane_two_width, 48, "resize targeted wrong pane: {panes:?}");

    Ok(())
}

/// Regression guard for automation targets under `base-index 1` +
/// `pane-base-index 1`, natively on Windows.
///
/// The sibling above pins `pane-base-index` alone, leaves `base-index` at 0 and
/// only ever names a `session:window.pane` slot, so the reported configuration
/// was never exercised on this platform. This one shifts both indices and
/// drives the same two panes through the three spellings the slot lookup has to
/// normalise: an explicit slot, a `%id`, and a bare session target — which must
/// land on the ACTIVE pane rather than on display index 0, which does not exist
/// under `pane-base-index 1`.
///
/// Only `pane-base-index` puts internal and display pane space out of step;
/// `base-index` renumbers windows server-side and is pinned here as combined
/// coverage for a non-zero window index, not as a second cause.
///
/// The consumers asserted below — `pane-snapshot`, `wait-pane`, `locator` and
/// `expect-pane` — each make the resolved pane observable from their own
/// output. `stream-pane` shares the same resolver but is not driven here, so
/// this test claims no coverage for it.
#[test]
fn windows_base_index_one_resolves_every_automation_target_spelling() -> Result<(), Box<dyn Error>>
{
    let _serial_guard = windows_cli_serial::acquire("automation-cli-windows-base-index-one")?;
    let label = unique_label("automation-cli-windows-base-index-one")?;
    let _server = ForegroundServerGuard::start(label.clone())?;

    assert_success(
        rmux_command(&label)
            .args(["set-option", "-g", "base-index", "1"])
            .stdin(Stdio::null())
            .output()?,
        "set base-index",
    )?;
    assert_success(
        rmux_command(&label)
            .args(["set-window-option", "-g", "pane-base-index", "1"])
            .stdin(Stdio::null())
            .output()?,
        "set pane-base-index",
    )?;
    assert_success(
        rmux_command(&label)
            .args([
                "new-session",
                "-d",
                "-s",
                "alpha",
                "-x",
                "80",
                "-y",
                "24",
                "cmd.exe",
                "/D",
                "/K",
            ])
            .stdin(Stdio::null())
            .output()?,
        "create combined-index session",
    )?;

    // Both indices must actually be shifted, otherwise the matrix below would
    // pass vacuously against the zero-based layout.
    let listed = assert_success(
        rmux_command(&label)
            .args([
                "list-panes",
                "-a",
                "-F",
                "#{session_name}:#{window_index}.#{pane_index}",
            ])
            .stdin(Stdio::null())
            .output()?,
        "list combined-index panes",
    )?;
    assert_eq!(String::from_utf8(listed.stdout)?.trim(), "alpha:1.1");

    assert_success(
        rmux_command(&label)
            .args(["split-window", "-h", "-t", "alpha:1.1"])
            .stdin(Stdio::null())
            .output()?,
        "split second visible pane",
    )?;

    for (target, marker) in [
        ("alpha:1.1", "PANE_ONE_MARKER"),
        ("alpha:1.2", "PANE_TWO_MARKER"),
    ] {
        let keys = format!("echo {marker}");
        assert_success(
            rmux_command(&label)
                .args([
                    "send-keys",
                    "-t",
                    target,
                    "--wait-next-text",
                    marker,
                    "--timeout",
                    "15s",
                    "--",
                    keys.as_str(),
                    "Enter",
                ])
                .stdin(Stdio::null())
                .output()?,
            format!("write {marker}"),
        )?;
    }

    let pane_one_id = pane_id(&label, "alpha:1", 1)?;
    let pane_two_id = pane_id(&label, "alpha:1", 2)?;

    for (target, expected, unexpected) in [
        ("alpha:1.1", "PANE_ONE_MARKER", "PANE_TWO_MARKER"),
        ("alpha:1.2", "PANE_TWO_MARKER", "PANE_ONE_MARKER"),
        (pane_one_id.as_str(), "PANE_ONE_MARKER", "PANE_TWO_MARKER"),
        (pane_two_id.as_str(), "PANE_TWO_MARKER", "PANE_ONE_MARKER"),
        // `split-window -h` leaves the new pane active, so a bare session
        // target must resolve to pane 2.
        ("alpha", "PANE_TWO_MARKER", "PANE_ONE_MARKER"),
    ] {
        let snapshot = run_json(&label, &["pane-snapshot", "-t", target, "--json"])?;
        assert_eq!(
            snapshot["ok"], true,
            "pane-snapshot -t {target}: {snapshot}"
        );
        let text = snapshot["text"]
            .as_str()
            .ok_or_else(|| format!("pane-snapshot -t {target} returned no text: {snapshot}"))?;
        assert!(
            text.contains(expected),
            "pane-snapshot -t {target}: {text:?}"
        );
        assert!(
            !text.contains(unexpected),
            "pane-snapshot -t {target} addressed the wrong pane: {text:?}"
        );

        let waited = run_json(
            &label,
            &[
                "wait-pane",
                "-t",
                target,
                "--text",
                expected,
                "--timeout",
                "15s",
                "--json",
            ],
        )?;
        assert_eq!(waited["ok"], true, "wait-pane -t {target}: {waited}");

        let located = run_json(
            &label,
            &["locator", "-t", target, "--get-by-text", expected, "--json"],
        )?;
        assert_eq!(located["ok"], true, "locator -t {target}: {located}");
        assert!(
            located["count"].as_u64().unwrap_or_default() >= 1,
            "locator -t {target}: {located}"
        );

        assert_success(
            rmux_command(&label)
                .args([
                    "expect-pane",
                    "-t",
                    target,
                    "--get-by-text",
                    expected,
                    "--visible",
                ])
                .stdin(Stdio::null())
                .output()?,
            format!("expect-pane -t {target}"),
        )?;
    }

    Ok(())
}

#[test]
fn windows_send_keys_wait_pane_exit_preserves_full_process_status() -> Result<(), Box<dyn Error>> {
    let _serial_guard = windows_cli_serial::acquire("automation-cli-windows-exit-status")?;
    let label = unique_label("automation-cli-windows-exit-status")?;
    let _server = ServerGuard::new(label.clone());

    for exit_status in [0, 7, 513] {
        let session = format!("exit-{exit_status}");
        assert_success(
            rmux_command(&label)
                .args([
                    "new-session",
                    "-d",
                    "-s",
                    &session,
                    "cmd.exe",
                    "/D",
                    "/Q",
                    "/K",
                ])
                .stdin(Stdio::null())
                .output()?,
            format!("create {session}"),
        )?;
        assert_success(
            rmux_command(&label)
                .args([
                    "set-window-option",
                    "-t",
                    &format!("{session}:0"),
                    "remain-on-exit",
                    "on",
                ])
                .stdin(Stdio::null())
                .output()?,
            format!("enable remain-on-exit for {session}"),
        )?;

        let output = rmux_command(&label)
            .args([
                "send-keys",
                "-t",
                &format!("{session}:0.0"),
                "--wait-pane-exit",
                "--timeout",
                "8s",
                "--",
                &format!("exit {exit_status}"),
                "Enter",
            ])
            .stdin(Stdio::null())
            .output()?;
        assert_eq!(
            output.status.code(),
            Some(exit_status),
            "Windows process status must cross the CLI without 8-bit truncation\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    Ok(())
}

#[test]
fn windows_cmd_c_tail_preserves_quoted_executables_across_spawn_paths() -> Result<(), Box<dyn Error>>
{
    let _serial_guard = windows_cli_serial::acquire("windows-cmd-c-tail")?;
    let label = unique_label("windows-cmd-c-tail")?;
    let _server = ForegroundServerGuard::start(label.clone())?;
    let root = TestRoot::new("rmux cmd tail quoted executable")?;
    let executable = root.path().join("where probe.exe");
    let system_root = std::env::var_os("SystemRoot").ok_or("SystemRoot is not set")?;
    fs::copy(
        PathBuf::from(system_root).join("System32/where.exe"),
        &executable,
    )?;

    assert_success(
        rmux_command(&label)
            .args(["set-option", "-g", "default-shell", "cmd.exe"])
            .output()?,
        "set cmd default shell",
    )?;

    let run_shell_marker = root.path().join("run shell.txt");
    let run_shell = quoted_probe_command(&executable, &run_shell_marker);
    assert_success(
        rmux_command(&label)
            .args(["run-shell", &run_shell])
            .output()?,
        "run-shell quoted executable",
    )?;
    wait_for_file(&run_shell_marker)?;

    let startup_marker = root.path().join("startup shell.txt");
    let startup = quoted_probe_command(&executable, &startup_marker);
    assert_success(
        rmux_command(&label).args(["-c", &startup]).output()?,
        "top-level shell-command quoted executable",
    )?;
    wait_for_file(&startup_marker)?;

    assert_success(
        rmux_command(&label)
            .args(["new-session", "-d", "-s", "cmd-tail", "cmd.exe", "/D", "/K"])
            .output()?,
        "create cmd tail session",
    )?;
    let conpty_marker = root.path().join("conpty shell.txt");
    let conpty = quoted_probe_command(&executable, &conpty_marker);
    assert_success(
        rmux_command(&label)
            .args(["new-window", "-d", "-t", "cmd-tail", &conpty])
            .output()?,
        "ConPTY quoted executable",
    )?;
    wait_for_file(&conpty_marker)?;

    Ok(())
}

fn quoted_probe_command(executable: &Path, output: &Path) -> String {
    format!(
        r#""{}" cmd.exe > "{}""#,
        executable.display(),
        output.display()
    )
}

fn wait_for_file(path: &Path) -> Result<(), Box<dyn Error>> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if path.is_file() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    Err(format!("timed out waiting for '{}'", path.display()).into())
}

fn run_json(label: &str, args: &[&str]) -> Result<Value, Box<dyn Error>> {
    let output = rmux_command(label)
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    assert_success(output, args.join(" ")).and_then(|output| {
        serde_json::from_slice::<Value>(&output.stdout)
            .map_err(|error| format!("invalid JSON output for {args:?}: {error}").into())
    })
}

/// Looks up the stable `%id` of a pane by its *display* index in `window`.
fn pane_id(label: &str, window: &str, pane_index: u32) -> Result<String, Box<dyn Error>> {
    let output = assert_success(
        rmux_command(label)
            .args(["list-panes", "-t", window, "-F", "#{pane_index} #{pane_id}"])
            .stdin(Stdio::null())
            .output()?,
        format!("list pane ids for {window}"),
    )?;
    let output = String::from_utf8(output.stdout)?;
    let prefix = format!("{pane_index} ");
    output
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .map(str::to_owned)
        .ok_or_else(|| format!("pane {pane_index} missing from {output:?}").into())
}

fn pane_width(output: &str, pane_index: u32) -> Result<u16, Box<dyn Error>> {
    let prefix = format!("{pane_index}:");
    let width = output
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .ok_or_else(|| format!("pane {pane_index} missing from {output:?}"))?;
    Ok(width.parse()?)
}

fn rmux_command(label: &str) -> Command {
    let mut command = Command::new(rmux_binary());
    command
        .arg("-S")
        .arg(private_endpoint::socket_path(label))
        .arg("-L")
        .arg(label);
    command
}

fn rmux_binary() -> &'static str {
    rmux_os::build_identity::cargo_binary(env!("CARGO_BIN_EXE_rmux"))
}

fn unique_label(prefix: &str) -> Result<String, Box<dyn Error>> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    Ok(format!("{prefix}-{}-{nanos}", std::process::id()))
}

fn alternating_ascii_case(value: &str, starts_uppercase: bool) -> String {
    value
        .chars()
        .enumerate()
        .map(|(index, character)| {
            if (index % 2 == 0) == starts_uppercase {
                character.to_ascii_uppercase()
            } else {
                character.to_ascii_lowercase()
            }
        })
        .collect()
}

fn assert_success(output: Output, context: impl AsRef<str>) -> Result<Output, Box<dyn Error>> {
    if output.status.success() {
        return Ok(output);
    }
    Err(format!(
        "{} failed: status={:?}\nstdout={}\nstderr={}",
        context.as_ref(),
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .into())
}

struct ServerGuard {
    label: String,
}

impl ServerGuard {
    fn new(label: String) -> Self {
        Self { label }
    }
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = rmux_command(&self.label)
            .arg("kill-server")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

struct ForegroundServerGuard {
    label: String,
    child: Child,
}

impl ForegroundServerGuard {
    fn start(label: String) -> Result<Self, Box<dyn Error>> {
        let mut child = Command::new(rmux_binary())
            .args([
                "-L",
                &label,
                "-S",
                &private_endpoint::socket_path(&label),
                "-f",
                "NUL",
                "-D",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if rmux_command(&label)
                .args(["-N", "list-sessions"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?
                .success()
            {
                return Ok(Self { label, child });
            }
            if let Some(status) = child.try_wait()? {
                return Err(format!("foreground server exited during startup: {status}").into());
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("foreground server did not become ready".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for ForegroundServerGuard {
    fn drop(&mut self) {
        let _ = rmux_command(&self.label)
            .arg("kill-server")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct TestRoot(PathBuf);

impl TestRoot {
    fn new(label: &str) -> Result<Self, Box<dyn Error>> {
        let path = std::env::temp_dir().join(unique_label(label)?);
        fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
