#![cfg(windows)]

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rmux_pty::{ChildCommand, SpawnedPty, TerminalSize};
use serde_json::{json, Value};
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE,
};

#[path = "support/private_endpoint.rs"]
mod private_endpoint;
#[path = "support/windows_cli_serial.rs"]
mod windows_cli_serial;

type TestResult<T = ()> = Result<T, Box<dyn Error>>;
const TIMEOUT: Duration = Duration::from_secs(12);
const RECEIPT_ENV: &str = "RMUX_BUFFER_EDITOR_TEST_RECEIPT";
const EDITOR_OPTION: &str = "editor option with spaces";

#[test]
fn buffer_editor_helper() -> TestResult {
    let Some(receipt_path) = std::env::var_os(RECEIPT_ENV) else {
        return Ok(());
    };
    // libtest accepts repeated --skip values. The editor's final --skip takes
    // the file argument appended by RMUX without inventing a second executable.
    let args: Vec<_> = std::env::args_os().collect();
    let mut values: Vec<_> = args
        .windows(2)
        .filter(|pair| pair[0] == "--skip")
        .map(|pair| pair[1].clone())
        .collect();
    let received = PathBuf::from(values.pop().ok_or("editor file argument missing")?);
    let files: Vec<_> = fs::read_dir(std::env::temp_dir())?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("rmux-buffer-"))
        })
        .collect();
    let original = fs::read(&received);
    let receipt = json!({
        "received": received,
        "files": files,
        "options": values.iter().map(|value| value.to_string_lossy()).collect::<Vec<_>>(),
        "cwd": std::env::current_dir()?,
        "original": original.as_ref().ok().map(|bytes| String::from_utf8_lossy(bytes)),
    });
    let receipt_path = PathBuf::from(receipt_path);
    let temporary = receipt_path.with_extension("writing");
    fs::write(&temporary, serde_json::to_vec(&receipt)?)?;
    fs::rename(temporary, receipt_path)?;
    assert_eq!(values, [OsString::from(EDITOR_OPTION)]);
    assert_eq!(
        files,
        std::slice::from_ref(&received),
        "editor received a different path"
    );
    assert_eq!(original?, b"ORIGINAL");
    fs::write(received, b"EDIT")?;
    Ok(())
}

#[test]
fn choose_buffer_editor_preserves_literal_windows_temp_paths() -> TestResult {
    let _serial = windows_cli_serial::acquire("buffer-editor-literal-path")?;
    // The percent-expansion regression is last, so a red run first proves the
    // same editor/options/cwd fixture works for the neighboring path forms.
    for segment in [
        "normal space",
        "été apostrophe'",
        "amp&caret^ (round) %INF_UNDEFINED%",
        "%INF_EDITOR_SEGMENT%",
    ] {
        exercise_editor(segment)?;
    }
    Ok(())
}

fn exercise_editor(segment: &str) -> TestResult {
    let mut case = EditorCase::new(segment)?;
    case.run(&[
        "new-session",
        "-d",
        "-s",
        "probe",
        "cmd.exe",
        "/D",
        "/Q",
        "/K",
    ])?;
    case.retain_daemon()?;
    case.run(&["set-option", "-g", "status", "off"])?;
    case.run(&[
        "set-option",
        "-g",
        "default-shell",
        case.shell.to_str().ok_or("non-Unicode cmd.exe path")?,
    ])?;
    let helper = std::env::current_exe()?;
    let editor = format!(
        "cd /d \"{}\" && \"{}\" --exact buffer_editor_helper --nocapture \
         --test-threads=1 --skip \"{EDITOR_OPTION}\" --skip",
        case.editor_cwd.display(),
        helper.display(),
    );
    case.run(&["set-option", "-s", "editor", &editor])?;
    case.run(&["set-buffer", "-b", "probe", "ORIGINAL"])?;
    case.run(&["send-keys", "-t", "probe", "-l", "echo INF_EDITOR_READY"])?;
    case.run(&["send-keys", "-t", "probe", "Enter"])?;

    let mut attached = AttachedClient::new(&case)?;
    attached.wait_for_output(b"INF_EDITOR_READY")?;
    wait_until("attached client", || {
        Ok(case
            .run(&["list-clients", "-F", "#{client_session}"])?
            .trim()
            == "probe")
    })?;
    attached.child.master().write_all(b"\x02=")?;
    wait_until("buffer chooser", || {
        Ok(case
            .run(&["display-message", "-p", "-t", "probe:0.0", "#{pane_mode}"])?
            .trim()
            == "buffer-mode")
    })?;
    attached.child.master().write_all(b"e")?;
    wait_until("editor receipt", || Ok(case.receipt.is_file()))?;
    let receipt: Value = serde_json::from_slice(&fs::read(&case.receipt)?)?;
    eprintln!("buffer editor {segment:?}: {receipt}");
    let files = receipt["files"].as_array().ok_or("missing editor files")?;
    assert_eq!(files.len(), 1, "{segment}: {receipt}");
    assert_eq!(receipt["received"], files[0], "{segment}: {receipt}");
    assert_eq!(receipt["original"], "ORIGINAL", "{segment}: {receipt}");
    assert_eq!(receipt["options"], json!([EDITOR_OPTION]));
    let received_cwd = Path::new(receipt["cwd"].as_str().ok_or("missing editor cwd")?);
    assert_eq!(
        fs::canonicalize(received_cwd)?,
        fs::canonicalize(&case.editor_cwd)?
    );
    wait_until("edited buffer", || {
        Ok(case.run(&["save-buffer", "-b", "probe", "-"])? == "EDIT")
    })?;
    eprintln!("buffer editor {segment:?}: exact file received, options/cwd preserved, buffer=EDIT");
    case.run(&["detach-client"])?;
    attached.finish()?;
    case.shutdown()?;
    Ok(())
}

struct EditorCase {
    root: PathBuf,
    binary: PathBuf,
    shell: PathBuf,
    label: String,
    environment: Vec<(OsString, OsString)>,
    editor_cwd: PathBuf,
    receipt: PathBuf,
    daemon: Option<OwnedHandle>,
    stopped: bool,
}

impl EditorCase {
    fn new(segment: &str) -> TestResult<Self> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let label = format!("buffer-editor-{}-{nonce}", std::process::id());
        let root = std::env::temp_dir().join(&label);
        let temp = root.join(segment);
        let editor_cwd = root.join("editor working directory");
        let receipt = root.join("editor-receipt.json");
        fs::create_dir_all(&temp)?;
        fs::create_dir(&editor_cwd)?;
        let shell = PathBuf::from(std::env::var_os("SystemRoot").ok_or("SystemRoot missing")?)
            .join("System32")
            .join("cmd.exe");
        let replaced = [
            "TEMP",
            "TMP",
            "INF_EDITOR_SEGMENT",
            "INF_UNDEFINED",
            RECEIPT_ENV,
            "TMUX",
            "TMUX_PANE",
            "RMUX",
            "RMUX_PANE",
            "RMUX_ALLOW_INTERNAL_DAEMON_IN_CALLER_JOB",
            "RMUX_DISABLE_TMUX_FALLBACK",
        ];
        let mut environment: Vec<_> = std::env::vars_os()
            .filter(|(key, _)| !replaced.iter().any(|name| key.eq_ignore_ascii_case(name)))
            .collect();
        for (key, value) in [
            ("TEMP", temp.as_os_str()),
            ("TMP", temp.as_os_str()),
            ("INF_EDITOR_SEGMENT", std::ffi::OsStr::new("expanded")),
            (RECEIPT_ENV, receipt.as_os_str()),
            (
                "RMUX_ALLOW_INTERNAL_DAEMON_IN_CALLER_JOB",
                std::ffi::OsStr::new("1"),
            ),
            ("RMUX_DISABLE_TMUX_FALLBACK", std::ffi::OsStr::new("1")),
        ] {
            environment.push((key.into(), value.to_owned()));
        }
        Ok(Self {
            root,
            binary: rmux_os::build_identity::cargo_binary(env!("CARGO_BIN_EXE_rmux")).into(),
            shell,
            label,
            environment,
            editor_cwd,
            receipt,
            daemon: None,
            stopped: false,
        })
    }

    fn retain_daemon(&mut self) -> TestResult {
        let pid: u32 = self
            .run(&["display-message", "-p", "#{pid}"])?
            .trim()
            .parse()?;
        // SAFETY: the unique server we just created supplied this PID. Retain
        // its original handle to prove normal exit without PID-reuse races.
        let raw = unsafe { OpenProcess(SYNCHRONIZATION_SYNCHRONIZE, 0, pid) };
        if raw.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        self.daemon = Some(unsafe { OwnedHandle::from_raw_handle(raw) });
        Ok(())
    }

    fn shutdown(&mut self) -> TestResult {
        self.run(&["kill-server"])?;
        let daemon = self.daemon.as_ref().ok_or("daemon handle missing")?;
        // SAFETY: the retained handle belongs to this case's original daemon.
        assert_eq!(
            unsafe { WaitForSingleObject(daemon.as_raw_handle(), TIMEOUT.as_millis() as u32) },
            WAIT_OBJECT_0,
            "owned daemon did not exit normally after kill-server"
        );
        self.stopped = true;
        Ok(())
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.binary);
        command
            .args([
                "-L",
                &self.label,
                "-S",
                &private_endpoint::socket_path(&self.label),
                "-f",
                "NUL",
            ])
            .args(args)
            .env_clear()
            .envs(self.environment.iter().cloned())
            .current_dir(&self.root)
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> TestResult<String> {
        let output = bounded_output(self.command(args))?;
        if !output.status.success() {
            return Err(format!(
                "{args:?}: status={} stdout={} stderr={}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            )
            .into());
        }
        Ok(String::from_utf8(output.stdout)?)
    }
}

impl Drop for EditorCase {
    fn drop(&mut self) {
        if !self.stopped {
            let _ = bounded_output(self.command(&["kill-server"]));
            if let Some(daemon) = &self.daemon {
                // SAFETY: wait only for the daemon handle captured by this case.
                unsafe { WaitForSingleObject(daemon.as_raw_handle(), TIMEOUT.as_millis() as u32) };
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct AttachedClient {
    child: SpawnedPty,
    output: mpsc::Receiver<Vec<u8>>,
    reader: Option<thread::JoinHandle<()>>,
}

impl AttachedClient {
    fn new(case: &EditorCase) -> TestResult<Self> {
        let mut command = ChildCommand::new(&case.binary)
            .args([
                "-L",
                &case.label,
                "-S",
                &private_endpoint::socket_path(&case.label),
                "-f",
                "NUL",
                "attach-session",
                "-t",
                "probe",
            ])
            .clear_env()
            .current_dir(&case.root)
            .size(TerminalSize::new(110, 30));
        for (key, value) in &case.environment {
            command = command.env(key, value);
        }
        let child = command.spawn()?;
        let io = child.master().try_clone_io()?;
        let (sender, output) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut buffer = [0; 8192];
            while let Ok(count) = io.read(&mut buffer) {
                if count == 0 || sender.send(buffer[..count].to_vec()).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            output,
            reader: Some(reader),
        })
    }

    fn wait_for_output(&mut self, needle: &[u8]) -> TestResult {
        let mut output = Vec::new();
        wait_until("initial attached pane", || {
            output.extend(self.output.try_iter().flatten());
            Ok(output.windows(needle.len()).any(|window| window == needle))
        })
    }

    fn finish(&mut self) -> TestResult {
        wait_until("normal attached client exit", || {
            Ok(self.child.child_mut().try_wait()?.is_some())
        })?;
        self.child.child().close_pseudoconsole();
        if let Some(reader) = self.reader.take() {
            reader
                .join()
                .map_err(|_| "attached output reader panicked")?;
        }
        Ok(())
    }
}

impl Drop for AttachedClient {
    fn drop(&mut self) {
        if self.reader.is_none() {
            return;
        }
        let _ = self.child.child_mut().terminate_forcefully();
        let _ = self.child.child_mut().wait();
        self.child.child().close_pseudoconsole();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

fn wait_until(description: &str, mut ready: impl FnMut() -> TestResult<bool>) -> TestResult {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if ready()? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!("timed out waiting for {description}").into());
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn bounded_output(mut command: Command) -> io::Result<Output> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + TIMEOUT;
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "RMUX CLI timed out",
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output()
}
