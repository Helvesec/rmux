//! Async scheduling for OS-owned recovery of a terminal abandoned by a client.

use std::sync::Arc;

pub(crate) struct TerminalRecovery(Arc<rmux_os::terminal::recovery::TerminalRecovery>);

impl TerminalRecovery {
    pub(crate) fn capture(pid: u32) -> Option<Self> {
        match rmux_os::terminal::recovery::TerminalRecovery::capture(pid) {
            Ok(recovery) => recovery.map(|recovery| Self(Arc::new(recovery))),
            Err(error) => {
                // Non-terminal SDK peers and hosts without pidfd/proc access
                // retain the ordinary client cleanup path.
                tracing::debug!(pid, %error, "attach terminal recovery unavailable");
                None
            }
        }
    }

    pub(crate) async fn restore_if_abandoned(&self, stop: &[u8]) {
        let recovery = Arc::clone(&self.0);
        let stop = stop.to_vec();
        let _ = tokio::task::spawn_blocking(move || recovery.restore_if_abandoned(&stop)).await;
    }
}
