//! Exercise the shared renderers with a resolver that must never be called.

extern crate rmux_client as real_client;
extern crate self as rmux_client;

use std::path::{Path, PathBuf};
use std::time::Duration;

use cli_error::{ExitFailure, ExitMessageTermination};
pub use real_client::{ClientError, NestedContextError};
pub use startup_error::AutoStartError;

// On Windows this API can create/rotate the default discovery record. A
// diagnostic for an already selected endpoint has no authority to do that.
pub fn default_socket_path() -> Result<PathBuf, ClientError> {
    panic!("diagnostic resolved the default endpoint");
}

pub fn is_default_socket_path(path: &Path) -> Result<bool, ClientError> {
    Ok(path == Path::new("/diagnostic/default"))
}

#[path = "../src/cli/error.rs"]
mod cli_error;
#[path = "../crates/rmux-client/src/shell_quote.rs"]
mod shell_quote;
#[path = "../crates/rmux-client/src/auto_start/error.rs"]
mod startup_error;
#[path = "../src/tiny_main/output.rs"]
mod tiny_output;
#[path = "../src/tmux_error_surface.rs"]
mod tmux_error_surface;

#[test]
fn absent_server_diagnostics_do_not_resolve_the_default() {
    for kind in [
        std::io::ErrorKind::NotFound,
        std::io::ErrorKind::ConnectionRefused,
    ] {
        for path in ["/diagnostic/private", "/diagnostic/default"] {
            let failure = ExitFailure::from_client_connect(
                Path::new(path),
                ClientError::Io(std::io::Error::new(kind, "absent")),
            );
            assert_eq!(failure.exit_code(), 1);
            assert!(failure.use_stderr());
            assert!(failure.is_server_absent());
            let expected = if path.ends_with("/default") {
                format!("no server running on {path}")
            } else {
                format!("error connecting to {path} (absent)")
            };
            assert_eq!(failure.message(), expected);
            assert_eq!(
                tiny_output::client_error(
                    Path::new(path),
                    ClientError::Io(std::io::Error::new(kind, "absent")),
                ),
                expected,
            );
        }
    }
    assert!(tmux_error_surface::tmux_client_connect_error_message(
        Path::new("/diagnostic/private"),
        &ClientError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        )),
    )
    .is_none());
}

#[test]
fn cli_recovery_hints_do_not_resolve_the_default() {
    check_recovery_hints("kill-server", |socket_path| {
        ExitFailure::from_client(ClientError::Protocol(
            rmux_proto::RmuxError::UnsupportedWireVersion {
                got: 8,
                minimum: 9,
                maximum: 9,
            },
        ))
        .with_socket_context(socket_path)
        .message()
        .to_owned()
    });
}

#[test]
fn client_stop_hints_do_not_resolve_the_default() {
    check_recovery_hints("kill-server", |path| {
        AutoStartError::IncompatibleDaemon {
            socket_path: path.to_path_buf(),
            message: "incompatible protocol".into(),
        }
        .to_string()
    });
}

#[test]
fn client_start_hints_do_not_resolve_the_default() {
    check_recovery_hints("start-server", |path| {
        AutoStartError::TimedOut {
            socket_path: path.to_path_buf(),
            waited: Duration::from_secs(1),
        }
        .to_string()
    });
}

fn check_recovery_hints(command: &str, render: impl Fn(&Path) -> String) {
    for path in ["/diagnostic/private", "/diagnostic/default"] {
        let selected = if path.ends_with("/default") {
            "rmux".to_owned()
        } else {
            format!("rmux -S {path}")
        };
        assert!(render(Path::new(path)).contains(&format!("`{selected} {command}`")));
    }
}

#[test]
fn timeout_and_ambiguous_target_are_distinct_from_absent_server() {
    let timeout = ExitFailure::from_client_connect(
        Path::new("/diagnostic/private"),
        ClientError::Io(std::io::ErrorKind::TimedOut.into()),
    );
    assert!(timeout.is_timeout());
    assert!(!timeout.is_server_absent());
    assert!(!timeout.is_ambiguous_target());
    let ambiguous = ExitFailure::ambiguous_target("multiple matches");
    assert!(ambiguous.is_ambiguous_target());
    assert!(!ambiguous.is_timeout());
    assert!(!ambiguous.is_server_absent());
}

#[test]
fn launcher_failure_reports_the_binary_without_resolving_a_socket() {
    #[cfg(unix)]
    use rmux_bootstrap::startup_unix::StartupError;
    #[cfg(windows)]
    use rmux_bootstrap::startup_windows::StartupError;

    let error = startup_error::auto_start_error_from_startup(
        StartupError::Launcher {
            source: std::io::Error::other("launch failed"),
        },
        Path::new("/diagnostic/rmux"),
        Path::new("/diagnostic/private"),
    );
    let failure = ExitFailure::from_auto_start(error);
    assert!(failure.use_stderr());
    assert!(failure.message().contains("/diagnostic/rmux"));
    assert!(failure.message().contains("launch failed"));
}

#[test]
fn diagnostics_preserve_output_channel_and_line_termination() {
    let help = ExitFailure::from_clap(clap::Error::raw(
        clap::error::ErrorKind::DisplayHelp,
        "usage",
    ));
    assert_eq!(help.exit_code(), 0);
    assert!(!help.use_stderr());

    let message = "config:2: unknown command";
    let error = rmux_proto::RmuxError::Server(message.into());
    assert!(tmux_error_surface::source_file_error_uses_stdout(&error));
    let line = ExitFailure::new_stdout(1, message);
    assert!(!line.use_stderr());
    assert_eq!(line.message_termination(), ExitMessageTermination::Line);
    let exact = ExitFailure::new_stdout_exact(1, format!("{message}\n"));
    assert!(!exact.use_stderr());
    assert_eq!(exact.message_termination(), ExitMessageTermination::Exact);
}

#[test]
fn tiny_server_error_reaches_stderr_unchanged() -> std::io::Result<()> {
    const CHILD: &str = "RMUX_TEST_TINY_STDERR";
    let message = "source-file failed: missing file";
    if std::env::var_os(CHILD).is_some() {
        let error = rmux_proto::RmuxError::Server(message.into());
        assert!(!tmux_error_surface::source_file_error_uses_stdout(&error));
        let response = rmux_proto::Response::Error(rmux_proto::ErrorResponse { error });
        let diagnostic = tiny_output::write_response_output_or_error(response, "source-file")
            .expect_err("server failure");
        return tiny_output::write_stderr(diagnostic.as_bytes());
    }

    let output = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", "tiny_server_error_reaches_stderr_unchanged"])
        .env(CHILD, "1")
        .output()?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stderr, message.as_bytes());
    Ok(())
}
