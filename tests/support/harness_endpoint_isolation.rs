use std::error::Error;
use std::ffi::OsStr;

use super::claude_launcher_command;
#[cfg(unix)]
use super::private_endpoint;
#[cfg(windows)]
use crate::common_cross::private_endpoint;
use crate::common_cross::CrossPlatformHarness;

#[test]
fn lifecycle_commands_select_an_explicit_private_endpoint() -> Result<(), Box<dyn Error>> {
    let first = CrossPlatformHarness::new("endpoint-first")?;
    let second = CrossPlatformHarness::new("endpoint-second")?;
    let endpoint = |harness: &CrossPlatformHarness, args: &[&str]| {
        let command = harness.command(args);
        let arguments = command.get_args().collect::<Vec<_>>();
        assert_eq!(arguments[0], "-S");
        assert!(!arguments[1].is_empty());
        assert_eq!(&arguments[2..], args);
        for name in ["RMUX", "RMUX_PANE", "TMUX", "TMUX_PANE"] {
            assert!(command
                .get_envs()
                .any(|(key, value)| key == name && value.is_none()));
        }
        arguments[1].to_os_string()
    };
    let selected = endpoint(&first, &["new-session", "-d"]);
    #[cfg(unix)]
    {
        assert!(first.tmpdir().starts_with(std::env::temp_dir()));
        assert_eq!(
            std::path::Path::new(&selected).parent(),
            Some(first.tmpdir())
        );
    }
    for args in [
        &["attach-session"][..],
        &["-C", "attach-session"][..],
        &["kill-server"][..],
    ] {
        assert_eq!(endpoint(&first, args), selected);
    }
    assert_ne!(endpoint(&second, &["kill-server"]), selected);
    Ok(())
}

#[test]
fn cli_and_runtime_aliases_stay_on_the_private_endpoint() -> Result<(), Box<dyn Error>> {
    let harness = CrossPlatformHarness::new("private-alias")?;
    let command = harness.command(["new", "-d", "-s", "private"]);
    let socket = command.get_args().nth(1).unwrap().to_owned();
    harness.success(["new", "-d", "-s", "private"])?;
    assert_eq!(
        harness.stdout(["ls", "-F", "#{session_name}"])?,
        "private\n"
    );
    harness.success([
        "set-option",
        "-s",
        "command-alias[99]",
        "private-endpoint=display-message -p '#{socket_path}'",
    ])?;
    let observed = harness.stdout(["private-endpoint"])?;
    assert_eq!(OsStr::new(observed.trim_end()), socket);
    harness.success(["kill-server"])?;
    Ok(())
}

#[test]
fn confinement_claude_temp_overrides_are_private() {
    let root = std::env::temp_dir().join("claude-probe");
    let command = claude_launcher_command::attached_command(
        std::path::Path::new("rmux"),
        &root,
        "private-bin",
    );
    for name in ["TEMP", "TMP", "TMPDIR"] {
        let value = command
            .environment()
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_os_str());
        assert_eq!(value, Some(root.as_os_str()), "Claude child {name}");
    }
}

#[cfg(unix)]
#[test]
fn confinement_private_socket_honors_tmpdir_and_binds() -> Result<(), Box<dyn Error>> {
    let root = std::env::temp_dir();
    let socket = std::path::PathBuf::from(private_endpoint::socket_path(&format!(
        "confined-{}",
        std::process::id(),
    )));
    assert_eq!(socket.parent(), Some(root.as_path()));
    // Binding catches paths that exceed the native Unix socket limit.
    let listener = std::os::unix::net::UnixListener::bind(&socket)?;
    drop(listener);
    std::fs::remove_file(socket)?;
    Ok(())
}

#[cfg(windows)]
#[test]
fn confinement_private_endpoint_remains_a_windows_pipe() {
    let socket = private_endpoint::socket_path(&format!("confined-{}", std::process::id()));
    assert!(socket.starts_with(r"\\.\pipe\rmux-"), "{socket}");
}
