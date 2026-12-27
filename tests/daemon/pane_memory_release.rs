#![cfg(any(target_env = "gnu", target_os = "macos"))]

use std::error::Error;
#[cfg(target_env = "gnu")]
use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use crate::common::{assert_success, stdout, CliHarness};

// Linux/glibc, tmux 3.7b, 6x100 sessions, history-limit 100000, 120x30:
// /proc/smaps_rollup RSS 4692 -> 28184 KiB after destruction (23492 KiB).
// Round the observed maximum drift up to the next MiB. This is a bound for
// this workload, independent of RMUX's executable/code-page baseline.
#[cfg(target_env = "gnu")]
const TMUX_RETAINED_RSS_KIB: i64 = 23 * 1024;

#[cfg(target_env = "gnu")]
#[test]
#[ignore = "native 600-session RSS regression; run explicitly on an idle Linux host"]
fn destroyed_sessions_return_heap_pages_within_tmux_bound() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("pane-memory-release")?;
    let daemon = harness.start_hidden_daemon()?;
    assert_success(&harness.run(&[
        "new-session",
        "-d",
        "-s",
        "base",
        "-x",
        "120",
        "-y",
        "30",
        "exec sleep 3600",
    ])?);
    assert_success(&harness.run(&["set-option", "-g", "history-limit", "100000"])?);
    thread::sleep(Duration::from_millis(300));
    let baseline = rss(daemon.pid())?;
    let deadline = Instant::now() + Duration::from_secs(900);
    for round in 0..6 {
        for cycle in 0..100 {
            assert!(Instant::now() < deadline, "600-cycle deadline exceeded");
            let name = format!("heap-{round}-{cycle}");
            assert_success(&harness.run(&[
                "new-session",
                "-d",
                "-s",
                &name,
                "-x",
                "120",
                "-y",
                "30",
                "seq 1 100000; printf '__OUTPUT_DONE__\\n'; exec sleep 3600",
            ])?);
            let output_deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let capture = harness.run(&["capture-pane", "-p", "-t", &name])?;
                assert!(capture.status.success(), "capture failed: {capture:?}");
                if stdout(&capture).contains("__OUTPUT_DONE__") {
                    break;
                }
                assert!(
                    Instant::now() < output_deadline,
                    "pane output did not drain"
                );
                thread::sleep(Duration::from_millis(10));
            }
            assert_success(&harness.run(&["kill-session", "-t", &name])?);
        }
        thread::sleep(Duration::from_secs(1));
        assert_bound(daemon.pid(), baseline, round)?;
    }
    thread::sleep(Duration::from_secs(60));
    assert_bound(daemon.pid(), baseline, 6)?;
    Ok(())
}

#[cfg(target_env = "gnu")]
fn assert_bound(pid: u32, baseline: i64, round: usize) -> Result<(), Box<dyn Error>> {
    let retained = rss(pid)? - baseline;
    eprintln!(
        "round={round} baseline={baseline} retained={retained}KiB cap={TMUX_RETAINED_RSS_KIB}KiB"
    );
    assert!(retained <= TMUX_RETAINED_RSS_KIB, "destroyed pane memory exceeds measured tmux bound: {retained}KiB > {TMUX_RETAINED_RSS_KIB}KiB");
    Ok(())
}

#[cfg(target_env = "gnu")]
fn rss(pid: u32) -> Result<i64, Box<dyn Error>> {
    let rollup = fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))?;
    Ok(rollup
        .lines()
        .find_map(|line| line.strip_prefix("Rss:"))
        .ok_or("missing RSS")?
        .split_whitespace()
        .next()
        .ok_or("missing RSS value")?
        .parse()?)
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    // tmux 3.7b on arm64 macOS, maximum idle phys_footprint growth in two
    // runs: 25_427_992 and 27_475_992 bytes. Add one run-to-run spread to
    // the larger result and round up to a whole MiB.
    const TMUX_RETAINED_BYTES: i64 = 29 * 1024 * 1024;

    fn usage(pid: libc::pid_t) -> std::io::Result<libc::rusage_info_v0> {
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v0>::uninit();
        // SAFETY: the flavor matches the size and alignment of the output buffer.
        let rc =
            unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, info.as_mut_ptr().cast()) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: proc_pid_rusage initialized the v0 record on success.
        let info = unsafe { info.assume_init() };
        assert!(info.ri_phys_footprint > 0 && info.ri_proc_start_abstime > 0);
        assert_eq!(info.ri_proc_exit_abstime, 0);
        Ok(info)
    }

    fn query(harness: &CliHarness, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let output = harness.run(args)?;
        assert!(output.status.success(), "{args:?} failed: {output:?}");
        Ok(stdout(&output))
    }

    fn fill_and_destroy_session(harness: &CliHarness, name: &str) -> Result<(), Box<dyn Error>> {
        // Keep the producer alive so kill-session must destroy a loaded pane.
        assert_success(&harness.run(&[
            "new-session",
            "-d",
            "-s",
            name,
            "-x",
            "120",
            "-y",
            "30",
            "seq 1 100000 && printf '__OUTPUT_DONE__\\n' && exec sleep 1800",
        ])?);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !query(harness, &["capture-pane", "-p", "-t", name])?.contains("__OUTPUT_DONE__") {
            assert!(Instant::now() < deadline, "{name} output did not drain");
            thread::sleep(Duration::from_millis(10));
        }
        let format = "#{history_limit} #{history_size} #{pane_width} #{pane_height}";
        let pane = query(harness, &["display-message", "-p", "-t", name, format])?;
        let fields: Vec<_> = pane.split_whitespace().collect();
        let ["100000", size, "120", "30"] = fields.as_slice() else {
            panic!("unexpected pane geometry or history limit: {pane}");
        };
        assert!((90_000..=100_000).contains(&size.parse::<u32>()?), "{pane}");
        assert_success(&harness.run(&["kill-session", "-t", name])?);
        Ok(())
    }

    #[test]
    #[ignore = "native 600-session phys_footprint regression; run in release on an idle Mac"]
    fn destroyed_sessions_keep_phys_footprint_within_tmux_bound() -> Result<(), Box<dyn Error>> {
        let harness = CliHarness::new("pane-memory-release")?;
        assert_success(&harness.run(&[
            "new-session",
            "-d",
            "-s",
            "base",
            "-x",
            "120",
            "-y",
            "30",
            "exec sleep 1800",
        ])?);
        assert_success(&harness.run(&["set-option", "-g", "history-limit", "100000"])?);
        let pid = query(&harness, &["display-message", "-p", "#{pid}"])?
            .trim()
            .parse()?;
        let start = usage(pid)?;
        let baseline = i64::try_from(start.ri_phys_footprint)?;
        eprintln!(
            "pid={pid} socket={} baseline_bytes={baseline}",
            harness.socket_path().display()
        );
        let deadline = Instant::now() + Duration::from_secs(900);
        let mut peak = 0;
        for round in 1..=7 {
            if round <= 6 {
                for cycle in 1..=100 {
                    assert!(Instant::now() < deadline, "600-cycle deadline exceeded");
                    fill_and_destroy_session(&harness, &format!("heap-{cycle}"))?;
                }
                let sessions = query(&harness, &["list-sessions", "-F", "#{session_name}"])?;
                assert_eq!(sessions.trim(), "base");
            }
            let idle = if round <= 6 { 10 } else { 60 };
            thread::sleep(Duration::from_secs(idle));
            let current = usage(pid)?;
            assert_eq!(current.ri_proc_start_abstime, start.ri_proc_start_abstime);
            let retained = i64::try_from(current.ri_phys_footprint)? - baseline;
            eprintln!(
                "round={round} idle_s={idle} phys_footprint_bytes={} retained_bytes={retained}",
                current.ri_phys_footprint
            );
            peak = peak.max(retained);
        }
        eprintln!("max_retained_bytes={peak} cap_bytes={TMUX_RETAINED_BYTES}");
        assert!(
            peak <= TMUX_RETAINED_BYTES,
            "phys_footprint growth exceeds tmux bound: {peak} > {TMUX_RETAINED_BYTES} bytes"
        );
        Ok(())
    }
}
