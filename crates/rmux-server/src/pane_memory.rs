//! A pane destruction retains one release ticket until its shared buffers die.

/// Shared by a retired transcript and its output ring. Their ticket fields are
/// last, so Rust drops their buffers before the last ticket releases heap pages.
#[derive(Debug, Default)]
pub(crate) struct DestroyedPaneMemory;

impl Drop for DestroyedPaneMemory {
    fn drop(&mut self) {
        rmux_os::memory::trim_process_heap();
    }
}
