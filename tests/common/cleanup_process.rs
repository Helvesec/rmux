//! Signal authority comes from a test launch, never from a PID file or socket argument.
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const LAUNCH_ENV: &str = "RMUX_TEST_CLEANUP_LAUNCH";

fn launches() -> &'static Mutex<BTreeMap<PathBuf, String>> {
    static LAUNCHES: OnceLock<Mutex<BTreeMap<PathBuf, String>>> = OnceLock::new();
    LAUNCHES.get_or_init(|| Mutex::new(BTreeMap::new()))
}

pub(super) fn reserve(key: &Path) -> String {
    let mut launches = launches().lock().expect("cleanup launches");
    let next = launches.len();
    launches
        .entry(key.to_owned())
        .or_insert_with(|| {
            format!(
                "{}-{}-{next}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )
        })
        .clone()
}

pub(super) fn configure(command: &mut Command, socket: &Path) {
    command.env(LAUNCH_ENV, reserve(socket));
}

pub(super) fn launcher_assignment(pid_path: &Path) -> String {
    format!("{LAUNCH_ENV}='{}'", reserve(pid_path))
}

pub(super) fn terminate_recorded(pid: u32, pid_path: &Path) -> io::Result<()> {
    let tag = launches()
        .lock()
        .expect("cleanup launches")
        .get(pid_path)
        .cloned();
    if let Some(tag) = tag {
        signal(pid, Some(&tag), None, libc::SIGTERM)?;
    }
    Ok(())
}

pub(super) fn kill_for_socket(pid: u32, socket: &Path) -> io::Result<()> {
    signal(pid, None, Some(socket), libc::SIGKILL)
}

#[cfg(target_os = "linux")]
fn signal(
    pid: u32,
    expected_tag: Option<&str>,
    socket: Option<&Path>,
    signal: i32,
) -> io::Result<()> {
    use std::fs;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    // Pin the kernel process before inspecting /proc. A later recycled numeric
    // PID can never receive the signal sent through this descriptor.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if raw < 0 {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::ESRCH) {
            Ok(())
        } else {
            Err(error)
        };
    }
    // SAFETY: pidfd_open returned a fresh descriptor owned by this scope.
    let pidfd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    let Some(birth) = super::owned_daemon::process_birth(pid)? else {
        return Ok(());
    };
    let cmdline = fs::read(format!("/proc/{pid}/cmdline"))?;
    let args: Vec<_> = cmdline.split(|byte| *byte == 0).collect();
    if args.get(1).copied() != Some(rmux_client::INTERNAL_DAEMON_FLAG.as_bytes())
        || socket.is_some_and(|socket| {
            args.get(2).copied() != Some(socket.as_os_str().as_encoded_bytes())
        })
    {
        return Ok(());
    }
    let executable_owned = executable_matches(
        Path::new(&format!("/proc/{pid}/exe")),
        &[
            env!("CARGO_BIN_EXE_rmux"),
            env!("CARGO_BIN_EXE_rmux-daemon"),
        ],
        rmux_os::build_identity::resolve,
    );
    if !executable_owned || super::owned_daemon::process_birth(pid)?.as_ref() != Some(&birth) {
        return Ok(());
    }
    let environment = rmux_os::process::ProcessInspector.raw_environment(pid)?;
    let tag = environment.as_ref().and_then(|entries| {
        entries
            .iter()
            .find(|(name, _)| name == OsStr::new(LAUNCH_ENV))
            .map(|(_, value)| value)
    });
    let owned = tag.is_some_and(|tag| {
        let launches = launches().lock().expect("cleanup launches");
        launches.values().any(|known| tag == OsStr::new(known))
            && expected_tag.is_none_or(|expected| tag == OsStr::new(expected))
    });
    if !owned {
        return Ok(());
    }

    // SAFETY: this descriptor pins the process whose launch, executable, mode,
    // socket (when relevant) and birth were checked; no numeric-PID fallback.
    let status = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if status < 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn signal(_pid: u32, _tag: Option<&str>, _socket: Option<&Path>, _signal: i32) -> io::Result<()> {
    // Graceful socket shutdown and owned Child cleanup remain available. Do not
    // fall back to a recyclable numeric PID without a native pinned authority.
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "pinned process cleanup unavailable",
    ))
}

#[cfg(target_os = "linux")]
fn executable_matches(
    process: &Path,
    binaries: &[&str],
    resolve: impl Fn(&OsStr) -> io::Result<PathBuf>,
) -> bool {
    use std::os::unix::fs::MetadataExt;
    // Resolve both names through the same build verifier. In strict builds
    // Cargo's alias and /proc's retained producer select one immutable launcher;
    // neither has to share the mutable Cargo output's inode. Ordinary builds
    // preserve the paths and therefore still require native inode identity.
    let Ok(selected) = resolve(process.as_os_str()) else {
        return false;
    };
    let Ok(current) = std::fs::metadata(selected) else {
        return false;
    };
    binaries.iter().any(|binary| {
        resolve(OsStr::new(binary))
            .and_then(std::fs::metadata)
            .is_ok_and(|candidate| {
                candidate.dev() == current.dev() && candidate.ino() == current.ino()
            })
    })
}

#[cfg(all(test, target_os = "linux"))]
#[path = "cleanup_process_tests.rs"]
mod tests;
