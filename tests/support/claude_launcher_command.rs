//! Command construction shared with the Windows Claude launcher probe.
use rmux_pty::{ChildCommand, TerminalSize};
use std::path::Path;

pub(crate) fn attached_command(rmux: &Path, root: &Path, path: &str) -> ChildCommand {
    let local_app_data = root.join("localappdata");
    let fake_claude_log = root.join("fake-claude.log");
    ChildCommand::new(rmux)
        .arg("claude")
        .arg("windows-probe")
        .env("TEMP", root.as_os_str())
        .env("TMP", root.as_os_str())
        .env("TMPDIR", root.as_os_str())
        .env("PATH", path)
        .env("LOCALAPPDATA", local_app_data.as_os_str())
        .env("RMUX_CLAUDE_TEST_LOG", fake_claude_log.as_os_str())
        .env("RMUX", r"\\.\pipe\outer-rmux,123,0")
        .env("TMUX", r"\\.\pipe\outer-tmux,123,0")
        .env("RMUX_PANE", "%outer")
        .env("TMUX_PANE", "%outer")
        .allow_explicit_job_breakaway()
        .size(TerminalSize::new(100, 30))
}
