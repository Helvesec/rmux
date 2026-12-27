use std::io;

/// Terminal recovery is unavailable on this platform.
pub struct TerminalRecovery;

impl TerminalRecovery {
    /// Returns no recovery handle on platforms without Linux pidfd and procfs.
    pub fn capture(_pid: u32) -> io::Result<Option<Self>> {
        Ok(None)
    }

    /// Leaves terminal ownership with the client on unsupported platforms.
    pub fn restore_if_abandoned(&self, _stop: &[u8]) {}
}
