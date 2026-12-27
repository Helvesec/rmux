#![deny(missing_docs)]

//! Blocking local client for the RMUX detached RPC protocol.
//!
//! This crate provides the transport layer for sending [`rmux_proto::Request`]
//! frames and receiving [`rmux_proto::Response`] frames over a blocking
//! local stream. It also exposes nested-session detection through the `$RMUX`
//! environment variable and raw-terminal lifecycle management for attach-mode
//! clients.

#[cfg(any(unix, windows))]
pub mod attach;
mod attach_lock_state;
pub mod auto_start;
pub(crate) mod commands;
pub mod connection;
pub mod control;
mod endpoint_cleanup;
pub mod nested;
pub(crate) mod shell_quote;
pub(crate) mod upgrade;

#[cfg(unix)]
pub use attach::attach_terminal_with_initial_bytes_and_resize_geometry;
#[cfg(windows)]
pub use attach::attach_terminal_with_initial_bytes_and_windows_console_key;
pub use attach::{
    attach_terminal, attach_terminal_with_initial_bytes, attach_terminal_with_options,
    attach_with_terminal, drive_attach_stream, AttachError, AttachTerminalOptions,
    AttachTerminalPolicy, RawTerminal,
};
pub use auto_start::{
    ensure_server_running, ensure_server_running_with_config,
    ensure_server_running_with_config_outcome, AutoStartConfig, AutoStartConfigSelection,
    AutoStartError, EnsuredServerConnection, ServerConnectionProvenance, INTERNAL_DAEMON_FLAG,
};
#[cfg(windows)]
pub use commands::server::connect_for_server_shutdown;
pub use commands::server::StartServerError;
pub use commands::window::SplitWindowOptions;
pub use connection::{
    connect, connect_or_absent, default_socket_path, is_default_socket_path, resolve_socket_path,
    resolve_tmux_compatible_socket_path, socket_path_for_label, AttachSessionUpgrade,
    AttachTransition, ConnectResult, Connection, ControlModeUpgrade, ControlTransition,
};
pub use control::{drive_control_mode, drive_control_mode_with_stdio, ControlModeStatus};
pub use endpoint_cleanup::wait_for_server_endpoint_cleanup;
pub use nested::{
    detect_context, detect_parent, ensure_nested_context, require_nested_context, ClientContext,
    ClientContextParent, NestedContextError,
};

use rmux_proto::RmuxError;
use std::fmt;

/// Client-side errors for transport and protocol failures.
#[derive(Debug)]
pub enum ClientError {
    /// An I/O error occurred on the local client stream.
    Io(std::io::Error),
    /// A protocol framing or encoding error occurred.
    Protocol(RmuxError),
    /// Entering or restoring raw terminal mode failed.
    Attach(AttachError),
    /// The server closed the connection before sending a complete response frame.
    UnexpectedEof,
    /// The server shut down while this client was attached. The attach stream
    /// already restored the terminal and printed `[server exited]`; like tmux,
    /// the client exits with status 1 and no further message.
    ServerExited,
}

impl fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "i/o error: {error}"),
            Self::Protocol(error) => write!(formatter, "protocol error: {error}"),
            Self::Attach(error) => write!(formatter, "attach error: {error}"),
            Self::UnexpectedEof => formatter
                .write_str("server closed connection before a complete response frame arrived"),
            Self::ServerExited => formatter.write_str("server exited"),
        }
    }
}

impl std::error::Error for ClientError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Protocol(error) => Some(error),
            Self::Attach(error) => Some(error),
            Self::UnexpectedEof | Self::ServerExited => None,
        }
    }
}

impl From<std::io::Error> for ClientError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<RmuxError> for ClientError {
    fn from(error: RmuxError) -> Self {
        Self::Protocol(error)
    }
}

impl From<AttachError> for ClientError {
    fn from(error: AttachError) -> Self {
        Self::Attach(error)
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;
    use std::io;

    use super::{AttachError, ClientError};

    #[test]
    fn client_error_wraps_attach_errors() {
        let error = ClientError::from(AttachError::Io(io::Error::other("dup failed")));

        assert!(
            matches!(error, ClientError::Attach(AttachError::Io(_))),
            "attach errors should preserve their variant information"
        );
        assert_eq!(
            error.to_string(),
            expected_attach_error_display("dup failed")
        );
        assert!(
            error.source().is_some(),
            "wrapped attach error should chain"
        );
    }

    #[cfg(unix)]
    fn expected_attach_error_display(message: &str) -> String {
        format!("attach error: terminal descriptor operation failed: {message}")
    }

    #[cfg(windows)]
    fn expected_attach_error_display(message: &str) -> String {
        format!("attach error: terminal console operation failed: {message}")
    }

    #[cfg(not(any(unix, windows)))]
    fn expected_attach_error_display(message: &str) -> String {
        format!("attach error: terminal descriptor operation failed: {message}")
    }
}
