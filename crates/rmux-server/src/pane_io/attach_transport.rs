use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

use rmux_ipc::{is_peer_disconnect, LocalStream};
use rmux_proto::AttachFrameDecoder;
#[cfg(feature = "web")]
use tokio::io::DuplexStream;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf, ReadHalf, WriteHalf};
use tokio::sync::{watch, Mutex};
use tokio::time::timeout;

const ATTACH_READ_BUFFER_SIZE: usize = 8192;
pub(super) const ATTACH_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
#[cfg(feature = "web")]
const IN_PROCESS_ATTACH_BUFFER_SIZE: usize = 64 * 1024;

pub(crate) struct AttachTransport {
    /// Server shutdown, once a forwarder owns the transport. Until it fires, a
    /// write waits for the terminal however long it pauses. Declared first so
    /// it drops before the stream: the forwarder's own receiver must remain
    /// the only one alive when the stream closes.
    server_shutdown: Option<watch::Receiver<()>>,
    terminal_recovery: Option<super::terminal_recovery::TerminalRecovery>,
    reader: Mutex<Box<dyn AsyncRead + Send + Unpin>>,
    writer: Mutex<Box<dyn AsyncWrite + Send + Unpin>>,
}

pub(super) enum TryAttachRead {
    Read,
    Closed,
    WouldBlock,
}

impl AttachTransport {
    pub(crate) fn with_terminal_recovery(
        mut self,
        recovery: Option<super::terminal_recovery::TerminalRecovery>,
    ) -> Self {
        self.terminal_recovery = recovery;
        self
    }

    pub(super) async fn restore_abandoned_terminal(&self, stop: &[u8]) {
        if let Some(recovery) = &self.terminal_recovery {
            recovery.restore_if_abandoned(stop).await;
        }
    }

    pub(super) fn from_io<T>(stream: T) -> Self
    where
        T: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        let (reader, writer) = tokio::io::split(stream);
        Self::from_split(reader, writer)
    }

    pub(super) async fn read_into(&self, decoder: &mut AttachFrameDecoder) -> io::Result<bool> {
        let mut buffer = [0_u8; ATTACH_READ_BUFFER_SIZE];
        let mut reader = self.reader.lock().await;
        match reader.read(&mut buffer).await {
            Ok(0) => Ok(false),
            Ok(bytes_read) => {
                decoder.push_bytes(&buffer[..bytes_read]);
                Ok(true)
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn try_read_into(
        &self,
        decoder: &mut AttachFrameDecoder,
    ) -> io::Result<TryAttachRead> {
        let Ok(mut reader) = self.reader.try_lock() else {
            return Ok(TryAttachRead::WouldBlock);
        };
        let mut buffer = [0_u8; ATTACH_READ_BUFFER_SIZE];
        let mut read_buffer = ReadBuf::new(&mut buffer);
        let waker = Waker::noop();
        let mut context = Context::from_waker(waker);
        match Pin::new(&mut **reader).poll_read(&mut context, &mut read_buffer) {
            Poll::Ready(Ok(())) if read_buffer.filled().is_empty() => Ok(TryAttachRead::Closed),
            Poll::Ready(Ok(())) => {
                decoder.push_bytes(read_buffer.filled());
                Ok(TryAttachRead::Read)
            }
            Poll::Ready(Err(error)) => Err(error),
            Poll::Pending => Ok(TryAttachRead::WouldBlock),
        }
    }

    /// Keeps a client whose terminal stops reading for as long as the server
    /// runs, as tmux 3.7b does: it never disconnects a slow client, and keeps
    /// its pending output, passthrough included, until the terminal drains it.
    /// The wait retains no pane backlog: the attach receiver is a bounded ring
    /// that reports a gap, and the next refresh renders the current screen.
    ///
    /// Once `shutdown` fires, the write in progress and every later one fall
    /// back to the write deadline, so a stalled terminal still cannot hold
    /// server shutdown beyond it.
    pub(super) fn wait_for_slow_terminal_until(&mut self, shutdown: watch::Receiver<()>) {
        self.server_shutdown = Some(shutdown);
    }

    pub(super) async fn write_all(&self, bytes: &[u8]) -> io::Result<()> {
        self.write_all_with_timeout(bytes, ATTACH_WRITE_TIMEOUT)
            .await
    }

    async fn write_all_with_timeout(
        &self,
        bytes: &[u8],
        write_timeout: std::time::Duration,
    ) -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let mut writer = self.writer.lock().await;
        let write = writer.write_all(bytes);
        tokio::pin!(write);
        if let Some(shutdown) = &self.server_shutdown {
            let mut shutdown = shutdown.clone();
            if !shutdown.has_changed().unwrap_or(true) {
                tokio::select! {
                    biased;
                    result = &mut write => return attach_write_result(result),
                    _ = shutdown.changed() => {}
                }
            }
        }
        match timeout(write_timeout, write).await {
            Err(_) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "attach client did not drain server output",
            )),
            Ok(result) => attach_write_result(result),
        }
    }

    fn from_split<T>(reader: ReadHalf<T>, writer: WriteHalf<T>) -> Self
    where
        T: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        Self {
            server_shutdown: None,
            terminal_recovery: None,
            reader: Mutex::new(Box::new(reader)),
            writer: Mutex::new(Box::new(writer)),
        }
    }
}

fn attach_write_result(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if is_peer_disconnect(&error) => Ok(()),
        result => result,
    }
}

impl From<LocalStream> for AttachTransport {
    fn from(stream: LocalStream) -> Self {
        Self::from_io(stream)
    }
}

#[cfg(test)]
mod timeout_tests {
    use std::io;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use tokio::io::AsyncReadExt;
    use tokio::sync::watch;

    use super::AttachTransport;

    #[tokio::test]
    async fn saturated_non_reader_is_bounded_by_the_write_timeout() {
        let (server, _non_reader) = tokio::io::duplex(1);
        let transport = AttachTransport::from_io(server);
        let started = Instant::now();

        let error = transport
            .write_all_with_timeout(&vec![b'x'; 4096], Duration::from_millis(25))
            .await
            .expect_err("a saturated attach peer must time out");

        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "a non-reading attach peer must not hold shutdown indefinitely"
        );
    }

    const SHORT_DEADLINE: Duration = Duration::from_millis(25);

    #[tokio::test]
    async fn a_running_server_waits_for_a_paused_reader_past_the_deadline() {
        let (server, mut paused_reader) = tokio::io::duplex(1);
        let (_shutdown_tx, shutdown_rx) = watch::channel(());
        let mut transport = AttachTransport::from_io(server);
        transport.wait_for_slow_terminal_until(shutdown_rx);
        let transport = Arc::new(transport);
        let writer = Arc::clone(&transport);
        let write = tokio::spawn(async move {
            writer
                .write_all_with_timeout(&[b'x'; 4096], SHORT_DEADLINE)
                .await
        });

        tokio::time::sleep(SHORT_DEADLINE * 8).await;
        assert!(!write.is_finished(), "a paused reader lost its client");
        let mut received = vec![0_u8; 4096];
        paused_reader
            .read_exact(&mut received)
            .await
            .expect("the paused reader resumes");
        write
            .await
            .expect("write task join")
            .expect("the write completes once the reader resumes");
        assert!(received.iter().all(|byte| *byte == b'x'));
    }

    #[tokio::test]
    async fn server_shutdown_restores_the_write_deadline() {
        let (server, _non_reader) = tokio::io::duplex(1);
        let (shutdown_tx, shutdown_rx) = watch::channel(());
        let mut transport = AttachTransport::from_io(server);
        transport.wait_for_slow_terminal_until(shutdown_rx);
        let transport = Arc::new(transport);
        let writer = Arc::clone(&transport);
        let write = tokio::spawn(async move {
            writer
                .write_all_with_timeout(&[b'x'; 4096], SHORT_DEADLINE)
                .await
        });

        tokio::time::sleep(SHORT_DEADLINE * 8).await;
        assert!(!write.is_finished(), "the write timed out before shutdown");
        let started = Instant::now();
        drop(shutdown_tx);
        let error = write
            .await
            .expect("write task join")
            .expect_err("a non-reader must time out once the server shuts down");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "a non-reading attach peer must not hold shutdown indefinitely"
        );
    }
}

#[cfg(feature = "web")]
pub(crate) fn in_process_attach_pair() -> (AttachTransport, DuplexStream) {
    let (client, server) = tokio::io::duplex(IN_PROCESS_ATTACH_BUFFER_SIZE);
    (AttachTransport::from_io(server), client)
}

#[cfg(all(test, feature = "web"))]
mod tests {
    use rmux_proto::{encode_attach_message, AttachFrameDecoder, AttachMessage};

    use super::{in_process_attach_pair, TryAttachRead};

    #[tokio::test]
    async fn in_process_transport_reads_attach_frames() {
        let (transport, mut client) = in_process_attach_pair();
        let frame =
            encode_attach_message(&AttachMessage::Data(b"hello".to_vec())).expect("frame encodes");
        tokio::io::AsyncWriteExt::write_all(&mut client, &frame)
            .await
            .expect("client writes frame");

        let mut decoder = AttachFrameDecoder::new();
        assert!(transport
            .read_into(&mut decoder)
            .await
            .expect("transport reads"));
        assert_eq!(
            decoder.next_message().expect("frame decodes"),
            Some(AttachMessage::Data(b"hello".to_vec()))
        );
    }

    #[tokio::test]
    async fn empty_in_process_transport_try_read_would_block() {
        let (transport, _client) = in_process_attach_pair();
        let mut decoder = AttachFrameDecoder::new();
        assert!(matches!(
            transport
                .try_read_into(&mut decoder)
                .expect("try read succeeds"),
            TryAttachRead::WouldBlock
        ));
    }
}
