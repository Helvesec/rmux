//! Recovery of a terminal abandoned by an authenticated client process.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "linux"))]
mod unsupported;

#[cfg(target_os = "linux")]
pub use linux::TerminalRecovery;
#[cfg(not(target_os = "linux"))]
pub use unsupported::TerminalRecovery;

#[cfg(test)]
mod tests;
