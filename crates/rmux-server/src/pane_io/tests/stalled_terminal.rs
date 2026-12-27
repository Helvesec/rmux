//! A terminal that stops reading for longer than the attach write deadline
//! keeps its client, as tmux 3.7b does: pending output waits until the
//! terminal drains it. Server shutdown and a closed peer still end the attach.

use super::*;
use crate::pane_io::attach_transport::ATTACH_WRITE_TIMEOUT;

/// Last sixel data before the string terminator; every byte is valid sixel.
const STALLED_IMAGE_TAIL: &[u8] = b"STALLEDTAIL\x1b\\";
/// Larger than a Unix socket pair buffers, so a write of it blocks.
const STALLED_PAYLOAD_BYTES: usize = 512 * 1024;
const CLIPBOARD_TAIL: &[u8] = b"CLIPBOARDTAIL\x07";
/// Longer than the attach write deadline.
const TERMINAL_STALL: Duration = Duration::from_secs(6);
const PROMPT_EXIT: Duration = Duration::from_secs(2);

fn stalled_image() -> Vec<u8> {
    let mut image = b"\x1bPq".to_vec();
    while image.len() < STALLED_PAYLOAD_BYTES {
        image.extend_from_slice(b"#0!10~-");
    }
    image.extend_from_slice(STALLED_IMAGE_TAIL);
    image
}

/// An OSC 52 write as copy-mode sends it: ordinary rmux output, no passthrough.
fn large_clipboard_write() -> Vec<u8> {
    let mut write = b"\x1b]52;c;".to_vec();
    write.resize(STALLED_PAYLOAD_BYTES, b'Q');
    write.extend_from_slice(CLIPBOARD_TAIL);
    write
}

fn assert_delivered_whole(delivered: &[u8], payload: &[u8]) {
    let head_at = delivered
        .windows(16)
        .position(|window| window == &payload[..16])
        .expect("payload head delivered");
    assert_eq!(
        &delivered[head_at..head_at + payload.len()],
        payload,
        "the stalled payload must reach the terminal whole and in one piece"
    );
}

/// Publishes the image and waits until the server write is blocked on the
/// non-reading peer.
async fn publish_stalled_image(fixture: &AttachFixture) -> Vec<u8> {
    let image = stalled_image();
    fixture.publish(&image);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !fixture.attach_task.is_finished(),
        "the attach ended before the terminal stalled"
    );
    image
}

async fn stall_terminal(fixture: &mut AttachFixture) {
    tokio::time::sleep(TERMINAL_STALL).await;
    if fixture.attach_task.is_finished() {
        let result = (&mut fixture.attach_task).await;
        panic!("a terminal that paused longer than the write deadline lost its client: {result:?}");
    }
}

async fn detach_normally(mut fixture: AttachFixture, name: &str) {
    fixture.publish(b"\r\nAFTERSTALL");
    fixture.reader.read_until(b"AFTERSTALL").await;
    let expected_stop = fixture
        .switch_target(name, "foot")
        .outer_terminal
        .attach_stop_sequence();
    fixture.send(AttachControl::Detach);
    fixture.reader.read_until(&expected_stop).await;
    let result = tokio::time::timeout(PROMPT_EXIT, &mut fixture.attach_task)
        .await
        .expect("detach ends the attach")
        .expect("attach task join");
    assert!(result.is_ok(), "detach after a stall failed: {result:?}");
}

#[tokio::test]
async fn forward_attach_keeps_a_client_whose_terminal_stalls_during_a_passthrough() {
    let name = "stalled-sixel";
    let mut fixture = AttachFixture::start(name, "foot").await;
    let start = fixture.reader.collected.len();
    let image = publish_stalled_image(&fixture).await;
    stall_terminal(&mut fixture).await;

    fixture.reader.read_until(STALLED_IMAGE_TAIL).await;
    assert_delivered_whole(&fixture.reader.collected[start..], &image);
    detach_normally(fixture, name).await;
}

/// The reported drop: the client had already absorbed a large image when its
/// terminal stalled, so the write that timed out was the next ordinary output.
#[tokio::test]
async fn forward_attach_keeps_a_stalled_client_for_ordinary_output_after_a_passthrough() {
    let name = "stalled-after-sixel";
    let mut fixture = AttachFixture::start(name, "foot").await;
    let image = stalled_image();
    fixture.publish(&image);
    fixture.reader.read_until(STALLED_IMAGE_TAIL).await;

    let start = fixture.reader.collected.len();
    let clipboard = large_clipboard_write();
    fixture.send(AttachControl::Write(clipboard.clone()));
    stall_terminal(&mut fixture).await;

    fixture.reader.read_until(CLIPBOARD_TAIL).await;
    assert_delivered_whole(&fixture.reader.collected[start..], &clipboard);
    detach_normally(fixture, name).await;
}

#[tokio::test]
async fn forward_attach_stalled_terminal_still_yields_to_server_shutdown() {
    let mut fixture = AttachFixture::start("stalled-shutdown", "foot").await;
    publish_stalled_image(&fixture).await;

    fixture
        .shutdown_tx
        .send(())
        .expect("request attach shutdown");
    let result = tokio::time::timeout(ATTACH_WRITE_TIMEOUT + PROMPT_EXIT, &mut fixture.attach_task)
        .await
        .expect("a stalled terminal must not hold server shutdown past the write deadline")
        .expect("attach task join");
    let error = result.expect_err("a stalled shutdown write cannot finish the frame");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
}

#[tokio::test]
async fn forward_attach_stalled_terminal_ends_when_the_client_dies() {
    let fixture = AttachFixture::start("stalled-dead-client", "foot").await;
    publish_stalled_image(&fixture).await;

    let AttachFixture {
        reader,
        attach_task,
        control_tx,
        shutdown_tx,
        ..
    } = fixture;
    drop(reader);
    let result = tokio::time::timeout(PROMPT_EXIT, attach_task)
        .await
        .expect("a closed client must end the attach promptly")
        .expect("attach task join");
    // Closing a socket with unread data resets it, so the attach read may see
    // a reset rather than end-of-file; either way the attach ends at once.
    assert!(
        result
            .as_ref()
            .map_or_else(rmux_ipc::is_peer_disconnect, |_| true),
        "a closed client must end the attach as a disconnect: {result:?}"
    );
    drop((control_tx, shutdown_tx));
}
