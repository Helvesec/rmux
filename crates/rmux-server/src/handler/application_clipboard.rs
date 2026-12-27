//! One write per admitted pane event, independent of attached clients.

use rmux_os::clipboard::ClipboardDestination;

#[cfg(test)]
type RecordedWrite = (Vec<ClipboardDestination>, String);

#[derive(Debug, Default)]
pub(super) struct ApplicationClipboard {
    #[cfg(test)]
    pub(super) native: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(super) writes: std::sync::Mutex<Vec<RecordedWrite>>,
}

impl ApplicationClipboard {
    pub(super) async fn write(&self, destinations: &[ClipboardDestination], content: &[u8]) {
        let Ok(text) = std::str::from_utf8(content) else {
            return;
        };
        if destinations.is_empty() {
            return;
        }
        #[cfg(test)]
        {
            self.writes
                .lock()
                .unwrap()
                .push((destinations.to_vec(), text.to_owned()));
        }
        #[cfg(test)]
        if !self.native.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        for destination in destinations {
            if write_native(destination, text).await.is_ok() {
                break;
            }
        }
    }
}

#[cfg(unix)]
async fn write_native(destination: &ClipboardDestination, text: &str) -> std::io::Result<()> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;
    let mut command = tokio::process::Command::from(destination.command());
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let result = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        let mut stdin = child.stdin.take().expect("piped clipboard stdin");
        stdin.write_all(text.as_bytes()).await?;
        drop(stdin);
        if child.wait().await?.success() {
            Ok(())
        } else {
            Err(std::io::Error::other("clipboard helper failed"))
        }
    })
    .await;
    match result {
        Ok(result) => result,
        Err(_) => {
            let _ = child.kill().await;
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "clipboard helper timed out",
            ))
        }
    }
}

#[cfg(windows)]
async fn write_native(destination: &ClipboardDestination, text: &str) -> std::io::Result<()> {
    let destination = destination.clone();
    let text = text.to_owned();
    tokio::task::spawn_blocking(move || destination.write_text(&text))
        .await
        .map_err(std::io::Error::other)?
}

#[cfg(not(any(unix, windows)))]
async fn write_native(_: &ClipboardDestination, _: &str) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}
