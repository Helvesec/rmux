//! Raw terminal lifecycle and attach-stream helpers for attach-mode clients.

mod policy;
mod screen;
mod terminal_cleanup;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

pub use policy::{AttachTerminalOptions, AttachTerminalPolicy};
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;
