#[cfg(target_os = "linux")]
#[path = "unsupported.rs"]
mod unsupported;

#[cfg(not(target_os = "linux"))]
use super::unsupported;

#[test]
fn unsupported_platform_never_captures_terminal_ownership() {
    assert!(unsupported::TerminalRecovery::capture(std::process::id())
        .expect("unsupported recovery is a no-op")
        .is_none());
    unsupported::TerminalRecovery.restore_if_abandoned(b"terminal stop");
}

#[cfg(target_os = "linux")]
#[test]
fn invalid_peer_cannot_capture_a_terminal() {
    assert!(super::TerminalRecovery::capture(0).is_err());
}
