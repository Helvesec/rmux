#![allow(dead_code)]

#[cfg(not(target_has_atomic = "64"))]
use portable_atomic::AtomicU64;
use std::error::Error;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
#[cfg(target_has_atomic = "64")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
#[path = "../support/private_endpoint.rs"]
pub(crate) mod private_endpoint;

static UNIQUE_ID_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) struct CrossPlatformHarness {
    #[cfg(windows)]
    label: String,
    tmpdir: PathBuf,
}

impl CrossPlatformHarness {
    pub(crate) fn new(label: &str) -> Result<Self, Box<dyn Error>> {
        let unique = unique_id(label);
        let tmpdir = temp_root().join(&unique);
        let _ = fs::remove_dir_all(&tmpdir);
        fs::create_dir_all(&tmpdir)?;
        fs::create_dir_all(tmpdir.join("home"))?;
        fs::create_dir_all(tmpdir.join("xdg"))?;
        let harness = Self {
            #[cfg(windows)]
            label: unique,
            tmpdir,
        };
        let _ = harness.run(["kill-server"]);
        Ok(harness)
    }

    pub(crate) fn tmpdir(&self) -> &Path {
        &self.tmpdir
    }

    pub(crate) fn success<I, S>(&self, args: I) -> Result<(), Box<dyn Error>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = self.run(args)?;
        assert_success(&output)
    }

    pub(crate) fn stdout<I, S>(&self, args: I) -> Result<String, Box<dyn Error>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = self.run(args)?;
        assert_success(&output)?;
        Ok(String::from_utf8(output.stdout)?)
    }

    pub(crate) fn run<I, S>(&self, args: I) -> Result<Output, Box<dyn Error>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Ok(self.command(args).output()?)
    }

    pub(crate) fn command<I, S>(&self, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = Command::new(rmux_binary());
        #[cfg(windows)]
        command
            .arg("-S")
            .arg(private_endpoint::socket_path(&self.label));
        #[cfg(unix)]
        command.arg("-S").arg(self.tmpdir.join("s"));
        command.args(args);
        command.env("HOME", self.tmpdir.join("home"));
        command.env("XDG_CONFIG_HOME", self.tmpdir.join("xdg"));
        command.env("RMUX_TMPDIR", &self.tmpdir);
        command.env("RMUX_DISABLE_TMUX_FALLBACK", "1");
        command.env_remove("RMUX");
        command.env_remove("RMUX_PANE");
        command.env_remove("TMUX");
        command.env_remove("TMUX_PANE");
        command.env_remove("RMUX_INTERNAL_BINARY_PATH");
        command
    }

    pub(crate) fn wait_for_capture_contains(
        &self,
        target: &str,
        needle: &str,
    ) -> Result<(), Box<dyn Error>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut last = String::new();
        while Instant::now() < deadline {
            last = self.stdout(["capture-pane", "-p", "-t", target])?;
            if capture_contains_terminal_text(&last, needle) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err(format!(
            "capture-pane for target {target} did not contain {needle:?}; last capture: {last:?}"
        )
        .into())
    }
}

fn capture_contains_terminal_text(capture: &str, needle: &str) -> bool {
    if capture.contains(needle) {
        return true;
    }

    let unwrapped: String = capture
        .chars()
        .filter(|ch| !matches!(ch, '\r' | '\n'))
        .collect();
    unwrapped.contains(needle)
}

impl Drop for CrossPlatformHarness {
    fn drop(&mut self) {
        let _ = self.run(["kill-server"]);
        let _ = fs::remove_dir_all(&self.tmpdir);
    }
}

pub(crate) fn assert_success(output: &Output) -> Result<(), Box<dyn Error>> {
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "rmux command failed with status {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .into())
}

pub(crate) fn rmux_binary() -> &'static Path {
    let path = Path::new(env!("CARGO_BIN_EXE_rmux"));
    rmux_os::build_identity::resolve(path.as_os_str()).expect("candidate executable identity");
    path
}

fn unique_id(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before epoch")
        .as_nanos();
    let counter = UNIQUE_ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let label_hash = label.bytes().fold(0u16, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(byte as u16)
    });
    let suffix = nanos % 1_000_000_000;
    format!(
        "rx-{}-{label_hash:04x}-{counter}-{suffix}",
        std::process::id()
    )
    .chars()
    .map(|ch| {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            ch
        } else {
            '-'
        }
    })
    .collect()
}

#[test]
fn capture_contains_terminal_text_accepts_soft_wrapped_needles() {
    assert!(capture_contains_terminal_text(
        "prompt>rename_capture_marker\n_1234\n",
        "rename_capture_marker_1234"
    ));
    assert!(!capture_contains_terminal_text(
        "prompt>rename_capture_marker\n_wrong\n",
        "rename_capture_marker_1234"
    ));
}

fn temp_root() -> PathBuf {
    std::env::temp_dir()
}

#[cfg(unix)]
#[test]
fn confinement_common_root_honors_tmpdir() {
    assert_eq!(temp_root(), std::env::temp_dir());
}
