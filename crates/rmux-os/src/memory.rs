//! Process memory pressure helpers.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
const DEFAULT_DAEMON_ARENA_MAX: i32 = 4;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const DAEMON_MMAP_THRESHOLD: i32 = 128 * 1024;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const DAEMON_ARENA_MAX_ENV: &str = "RMUX_DAEMON_ARENA_MAX";

/// Applies daemon allocator tuning before the long-lived server starts.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn configure_daemon_allocator() {
    let arena_max = std::env::var(DAEMON_ARENA_MAX_ENV)
        .ok()
        .and_then(|value| value.parse::<i32>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_DAEMON_ARENA_MAX);
    // SAFETY: `mallopt` changes process-local glibc allocator policy. Calling
    // it before the daemon runtime starts avoids extra arenas without touching
    // any Rust allocation directly.
    let _ = unsafe { libc::mallopt(libc::M_ARENA_MAX, arena_max) };
    // Keep glibc's initial mmap threshold fixed. Otherwise, freeing one large
    // history mapping raises it, and later histories fall into arenas whose
    // free top chunks malloc_trim cannot always return. Independent mappings
    // let destruction release those buffers even after sustained churn.
    // SAFETY: same process-local, pre-runtime allocator policy as above.
    let _ = unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, DAEMON_MMAP_THRESHOLD) };
}

/// Applies daemon allocator tuning before the long-lived server starts.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn configure_daemon_allocator() {}

/// Returns unused heap pages to the operating system when the platform exposes
/// a safe process-local trim primitive through libc.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn trim_process_heap() {
    // SAFETY: `malloc_trim(0)` is process-local, takes no pointers from Rust,
    // and only asks the active libc allocator to release unused free-list
    // pages. It does not invalidate live allocations.
    let _ = unsafe { libc::malloc_trim(0) };
}

/// Returns unused heap pages to the operating system when supported.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn trim_process_heap() {}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod tests {
    #[test]
    fn repeated_large_buffers_stay_independently_releasable() {
        const CHILD: &str = "RMUX_TEST_ALLOCATOR_POLICY_CHILD";
        if std::env::var_os(CHILD).is_none() {
            crate::test_rerun::rerun_exact(
                "memory::tests::repeated_large_buffers_stay_independently_releasable",
                |command| {
                    command.env(CHILD, "1");
                },
            );
            return;
        }
        super::configure_daemon_allocator();
        for _ in 0..3 {
            // First freeing a large mapping raises glibc's adaptive threshold.
            // Subsequent buffers must still use independent mappings instead
            // of becoming stranded free space in an arena after destruction.
            // SAFETY: `mallinfo2` takes no pointers and returns allocator statistics by value.
            let before = unsafe { libc::mallinfo2() }.hblkhd;
            let mut buffer = vec![0_u8; 8 * 1024 * 1024];
            buffer[0] = 1;
            std::hint::black_box(&buffer);
            // SAFETY: `mallinfo2` takes no pointers and returns allocator statistics by value.
            let live = unsafe { libc::mallinfo2() }.hblkhd;
            assert!(
                live >= before + buffer.len(),
                "large buffer fell back into an arena"
            );
            drop(buffer);
            // SAFETY: `mallinfo2` takes no pointers and returns allocator statistics by value.
            assert!(unsafe { libc::mallinfo2() }.hblkhd <= before);
        }
    }
}
