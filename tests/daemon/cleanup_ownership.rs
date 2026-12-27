use crate::common;

use std::error::Error;
use std::fs;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Fixture(Child);
impl Fixture {
    fn spawn(socket: &std::path::Path) -> Self {
        let child = Command::new("python3")
            .args(["-c", "import time; time.sleep(60)"])
            .arg(socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn owned fixture");
        let stat = fs::read_to_string(format!("/proc/{}/stat", child.id())).unwrap();
        let birth = stat
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .nth(19)
            .unwrap();
        eprintln!("owned fixture pid={} birth={birth}", child.id());
        Self(child)
    }
    fn assert_alive(&mut self) {
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            self.0.try_wait().unwrap().is_none(),
            "cleanup killed an unrelated fixture"
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        common::terminate_child(&mut self.0).expect("reap owned fixture");
    }
}

#[test]
fn recorded_pid_without_launch_provenance_survives() -> Result<(), Box<dyn Error>> {
    let root = common::unique_tmpdir("recorded-foreign");
    fs::create_dir_all(&root)?;
    let mut fixture = Fixture::spawn(&root.join("s"));
    let pid = root.join("daemon.pid");
    fs::write(&pid, fixture.0.id().to_string())?;
    let _ = common::terminate_recorded_pid(&pid);
    fixture.assert_alive();
    Ok(())
}

#[test]
fn socket_argument_without_launch_provenance_survives() -> Result<(), Box<dyn Error>> {
    let socket = common::unique_tmpdir("socket-foreign").join("s");
    let mut fixture = Fixture::spawn(&socket);
    common::kill_daemon_processes(&socket)?;
    fixture.assert_alive();
    Ok(())
}

#[test]
fn auto_start_drop_preserves_unrelated_recorded_pid() -> Result<(), Box<dyn Error>> {
    let root = common::unique_tmpdir("drop-foreign");
    fs::create_dir_all(&root)?;
    let mut fixture = Fixture::spawn(&root.join("other"));
    let pid = root.join("daemon.pid");
    fs::write(&pid, fixture.0.id().to_string())?;
    drop(common::AutoStartCleanup::new(root.join("s"), pid));
    fixture.assert_alive();
    Ok(())
}

fn start_owned(harness: &common::CliHarness) -> Result<u32, Box<dyn Error>> {
    let socket = harness.socket_path().to_str().unwrap();
    common::assert_success(&harness.run_with(
        &["-S", socket, "new-session", "-d", "-s", "owned"],
        |command| {
            command.env(common::BINARY_OVERRIDE_ENV, harness.launcher_path());
        },
    )?);
    Ok(fs::read_to_string(harness.pid_path())?.trim().parse()?)
}

fn wait_dead(pid: u32) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let dead = fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| {
            stat.rsplit_once(')').unwrap().1.split_whitespace().next() == Some("Z")
        });
        if dead {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "owned daemon {pid} survived cleanup"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn recorded_owned_daemon_is_terminated_and_stale_record_is_harmless() -> Result<(), Box<dyn Error>>
{
    let harness = common::CliHarness::new("owned-record")?;
    let _cleanup = harness.auto_start_cleanup()?;
    let pid = start_owned(&harness)?;
    common::terminate_recorded_pid(harness.pid_path())?;
    wait_dead(pid);
    common::terminate_recorded_pid(harness.pid_path())?;
    // Model the stale/recycled numeric PID deterministically, using our own child.
    let mut replacement = Fixture::spawn(&harness.tmpdir().join("other"));
    fs::write(harness.pid_path(), replacement.0.id().to_string())?;
    common::terminate_recorded_pid(harness.pid_path())?;
    replacement.assert_alive();
    Ok(())
}

#[test]
fn fallback_kills_only_owned_daemon_at_selected_socket() -> Result<(), Box<dyn Error>> {
    let first = common::CliHarness::new("owned-fallback")?;
    let _cleanup = first.auto_start_cleanup()?;
    let pid = start_owned(&first)?;
    let other = first.tmpdir().join("other.sock");
    common::kill_daemon_processes(&other)?;
    assert!(fs::read_to_string(format!("/proc/{pid}/stat")).is_ok());
    let mut unrelated = Fixture::spawn(first.socket_path());
    common::kill_daemon_processes(first.socket_path())?;
    wait_dead(pid);
    unrelated.assert_alive();
    // SIGKILL deliberately bypasses daemon shutdown; remove only this fixture's
    // runtime artifacts so the harness's existing shim-leak assertion stays intact.
    fs::remove_dir_all(first.runtime_dir())?;
    fs::create_dir(first.runtime_dir())?;
    Ok(())
}

#[test]
fn graceful_auto_start_drop_removes_owned_daemon() -> Result<(), Box<dyn Error>> {
    let harness = common::CliHarness::new("owned-drop")?;
    let cleanup = harness.auto_start_cleanup()?;
    let pid = start_owned(&harness)?;
    drop(cleanup);
    wait_dead(pid);
    Ok(())
}

#[test]
fn unmarked_real_daemon_survives_socket_fallback() -> Result<(), Box<dyn Error>> {
    let harness = common::CliHarness::new("unmarked-rmux")?;
    let socket = harness.socket_path().to_str().unwrap();
    common::assert_success(&harness.run_with(
        &["-S", socket, "new-session", "-d", "-s", "unmarked"],
        |command| {
            command.env_remove("RMUX_TEST_CLEANUP_LAUNCH");
        },
    )?);
    common::kill_daemon_processes(harness.socket_path())?;
    common::assert_success(&harness.run(&["-S", socket, "has-session", "-t", "unmarked"])?);
    Ok(())
}

#[test]
fn corrupt_and_absent_pid_records_do_not_signal() -> Result<(), Box<dyn Error>> {
    let root = common::unique_tmpdir("bad-record");
    fs::create_dir_all(&root)?;
    let pid = root.join("daemon.pid");
    assert!(common::terminate_recorded_pid(&pid).is_err());
    fs::write(&pid, "not-a-pid")?;
    assert!(common::terminate_recorded_pid(&pid).is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn base_command_daemon_is_owned_and_inherited_mark_alone_is_insufficient(
) -> Result<(), Box<dyn Error>> {
    let harness = common::CliHarness::new("base-owned")?;
    let socket = harness.socket_path().to_str().unwrap();
    common::assert_success(&harness.run(&["-S", socket, "new-session", "-d", "-s", "base"])?);
    let output = harness.run(&["-S", socket, "display-message", "-p", "#{pid}"])?;
    assert!(output.status.success(), "{}", common::stderr(&output));
    assert!(output.stderr.is_empty());
    let pid: u32 = common::stdout(&output).trim().parse()?;
    eprintln!(
        "base daemon pid={pid} exe={:?} argv={:?} marker={:?}",
        fs::read_link(format!("/proc/{pid}/exe")),
        fs::read(format!("/proc/{pid}/cmdline"))
            .map(|raw| String::from_utf8_lossy(&raw).replace('\0', " ")),
        rmux_os::process::ProcessInspector
            .raw_environment(pid)?
            .unwrap()
            .into_iter()
            .find(|(key, _)| key == "RMUX_TEST_CLEANUP_LAUNCH")
    );
    let command = harness.base_command();
    let tag = command
        .get_envs()
        .find(|(key, _)| *key == "RMUX_TEST_CLEANUP_LAUNCH")
        .unwrap()
        .1
        .unwrap();
    let mut descendant = Fixture(
        Command::new("python3")
            .args([
                "-c",
                "import time; time.sleep(60)",
                rmux_client::INTERNAL_DAEMON_FLAG,
            ])
            .arg(harness.socket_path())
            .env("RMUX_TEST_CLEANUP_LAUNCH", tag)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    eprintln!("owned tagged fixture pid={}", descendant.0.id());
    common::kill_daemon_processes(harness.socket_path())?;
    wait_dead(pid);
    descendant.assert_alive();
    fs::remove_dir_all(harness.runtime_dir())?;
    fs::create_dir(harness.runtime_dir())?;
    Ok(())
}
