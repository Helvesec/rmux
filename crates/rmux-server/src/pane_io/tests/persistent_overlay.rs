use super::*;

#[tokio::test(start_paused = true)]
async fn popup_write_stalled_until_shutdown_finishes_attach_without_a_second_stalled_write() {
    let handler = Arc::new(RequestHandler::new());
    let session_name = SessionName::new("popup-write-timeout").expect("session name");
    let (server, mut peer) = tokio::io::duplex(1024);
    let (shutdown_tx, shutdown_rx) = watch::channel(());
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    let backlog = Arc::new(AtomicUsize::new(0));
    let closing = Arc::new(AtomicBool::new(false));
    let sender =
        AttachControlSender::new(control_tx, Arc::clone(&backlog), 64, Arc::clone(&closing));
    let mut target = test_attach_target(&session_name, b"READY035", None);
    target.active_pane_geometry = PaneGeometry::new(0, 0, 225, 54);
    let live_input = LiveAttachInputContext::unregistered_for_test(handler, std::process::id());
    let mut attach = tokio::spawn(forward_attach(
        AttachTransport::from_io(server),
        target,
        Vec::new(),
        shutdown_rx,
        control_rx,
        Arc::clone(&backlog),
        closing,
        Arc::new(AtomicU64::new(0)),
        live_input,
        false,
    ));
    let mut initial = Vec::new();
    let mut buffer = [0_u8; 512];
    while !initial.windows(8).any(|bytes| bytes == b"READY035") {
        let n = peer.read(&mut buffer).await.expect("drain attach startup");
        assert!(n > 0);
        initial.extend_from_slice(&buffer[..n]);
        assert!(initial.len() < 4096);
    }
    sender
        .send_popup_overlay(7, OverlayFrame::persistent(vec![b'Q'; 31_244], 0, 1))
        .expect("send bounded popup repaint");
    let mut prefix = Vec::new();
    while !prefix.windows(32).any(|bytes| bytes == [b'Q'; 32]) {
        let n = peer
            .read(&mut buffer)
            .await
            .expect("observe actual popup write");
        assert!(n > 0);
        prefix.extend_from_slice(&buffer[..n]);
        assert!(prefix.len() < 4096);
    }
    // Less than4096 bytes consumed and a1024-byte pipe cannot hold this frame.
    // The real forwarder is inside its nonempty transport write now.
    tokio::task::yield_now().await;
    // tmux 3.7b keeps a client whose terminal stops reading: while the server
    // runs, the write deadline never expires.
    tokio::time::advance(Duration::from_secs(60)).await;
    assert!(
        !attach.is_finished(),
        "a running server must keep a client whose terminal stopped reading"
    );
    assert_eq!(backlog.load(Ordering::Acquire), 1);
    shutdown_tx.send(()).expect("request attach shutdown");
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(4)).await;
    assert!(
        !attach.is_finished(),
        "the five-second timer must not fire early"
    );
    tokio::time::advance(Duration::from_secs(1)).await;
    let completed = tokio::time::timeout(Duration::from_millis(10), &mut attach).await;
    assert!(
        completed.is_ok(),
        "an expired popup write must release the attach without a second stalled stop write"
    );
    let error = completed
        .unwrap()
        .expect("forwarder joins")
        .expect_err("write times out");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert_eq!(backlog.load(Ordering::Acquire), 0);
    assert!(sender.is_closed());
}

#[tokio::test]
async fn forward_attach_clears_persistent_overlay_with_fresh_switch_frame() {
    let handler = Arc::new(RequestHandler::new());
    let session_name = SessionName::new("alpha").expect("valid session name");
    let (stream, mut peer) = tokio::net::UnixStream::pair().expect("attach stream pair");
    let (shutdown_tx, shutdown_rx) = watch::channel(());
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    let closing = Arc::new(AtomicBool::new(false));
    let live_input = LiveAttachInputContext::unregistered_for_test(handler, std::process::id());

    let attach_task = tokio::spawn(forward_attach(
        stream,
        test_attach_target(&session_name, b"BASE-OLD", None),
        Vec::new(),
        shutdown_rx,
        control_rx,
        Arc::new(AtomicUsize::new(0)),
        closing,
        Arc::new(AtomicU64::new(0)),
        live_input,
        false,
    ));

    let initial = read_attach_data_until(&mut peer, b"BASE-OLD").await;
    assert!(
        String::from_utf8_lossy(&initial).contains("BASE-OLD"),
        "initial attach should render the base pane"
    );

    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            b"MENU-OLD".to_vec(),
            0,
            1,
            7,
        )))
        .expect("send initial persistent overlay");
    let _ = read_attach_data_until(&mut peer, b"MENU-OLD").await;

    control_tx
        .send(AttachControl::AdvancePersistentOverlayState(8))
        .expect("send overlay state advance");
    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            Vec::new(),
            0,
            2,
            8,
        )))
        .expect("send persistent overlay clear");
    control_tx
        .send(AttachControl::switch(test_attach_target(
            &session_name,
            b"BASE-FRESH",
            None,
        )))
        .expect("send refreshed attach target");

    let refresh = read_attach_data_until(&mut peer, b"BASE-FRESH").await;
    let refresh_text = String::from_utf8_lossy(&refresh);
    assert!(
        !refresh_text.contains("BASE-OLD"),
        "overlay teardown must not paint stale base before the fresh switch: {refresh_text:?}"
    );

    shutdown_tx.send(()).expect("request attach shutdown");
    let result = attach_task.await.expect("attach task join");
    assert!(
        result.is_ok(),
        "forward_attach should stay healthy: {result:?}"
    );
}

#[tokio::test]
async fn forward_attach_does_not_paint_stale_base_while_overlay_dismiss_refresh_is_pending() {
    let handler = Arc::new(RequestHandler::new());
    let session_name = SessionName::new("alpha").expect("valid session name");
    let (stream, mut peer) = tokio::net::UnixStream::pair().expect("attach stream pair");
    let (shutdown_tx, shutdown_rx) = watch::channel(());
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    let closing = Arc::new(AtomicBool::new(false));
    let live_input = LiveAttachInputContext::unregistered_for_test(handler, std::process::id());

    let attach_task = tokio::spawn(forward_attach(
        stream,
        test_attach_target(&session_name, b"STALE-BASE", None),
        Vec::new(),
        shutdown_rx,
        control_rx,
        Arc::new(AtomicUsize::new(0)),
        closing,
        Arc::new(AtomicU64::new(0)),
        live_input,
        false,
    ));

    let _ = read_attach_data_until(&mut peer, b"STALE-BASE").await;
    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            b"MENU-OLD".to_vec(),
            0,
            1,
            7,
        )))
        .expect("send initial persistent overlay");
    let _ = read_attach_data_until(&mut peer, b"MENU-OLD").await;

    control_tx
        .send(AttachControl::AdvancePersistentOverlayState(8))
        .expect("send overlay state advance");
    let pending_bytes = read_attach_data_for(&mut peer, Duration::from_millis(100)).await;
    let pending_text = String::from_utf8_lossy(&pending_bytes);
    assert!(
        !pending_text.contains("STALE-BASE"),
        "state advance must wait for the fresh switch instead of repainting a stale base: {pending_text:?}"
    );

    control_tx
        .send(AttachControl::switch(test_attach_target(
            &session_name,
            b"FRESH-BASE",
            None,
        )))
        .expect("send refreshed attach target");
    let refresh = read_attach_data_until(&mut peer, b"FRESH-BASE").await;
    let refresh_text = String::from_utf8_lossy(&refresh);
    assert!(
        !refresh_text.contains("STALE-BASE"),
        "overlay teardown must be resolved by the fresh switch: {refresh_text:?}"
    );

    shutdown_tx.send(()).expect("request attach shutdown");
    let result = attach_task.await.expect("attach task join");
    assert!(
        result.is_ok(),
        "forward_attach should stay healthy: {result:?}"
    );
}

#[tokio::test]
async fn forward_attach_dismiss_epoch_rejects_queued_stale_tree_frames() {
    let handler = Arc::new(RequestHandler::new());
    let session_name = SessionName::new("alpha").expect("valid session name");
    let (stream, mut peer) = tokio::net::UnixStream::pair().expect("attach stream pair");
    let (shutdown_tx, shutdown_rx) = watch::channel(());
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    let closing = Arc::new(AtomicBool::new(false));
    let persistent_overlay_epoch = Arc::new(AtomicU64::new(0));
    let live_input = LiveAttachInputContext::unregistered_for_test(handler, std::process::id());

    let attach_task = tokio::spawn(forward_attach(
        stream,
        test_attach_target(&session_name, b"BASE-BEFORE-TREE", None),
        Vec::new(),
        shutdown_rx,
        control_rx,
        Arc::new(AtomicUsize::new(0)),
        closing,
        Arc::clone(&persistent_overlay_epoch),
        live_input,
        false,
    ));

    let _ = read_attach_data_until(&mut peer, b"BASE-BEFORE-TREE").await;
    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            b"TREE-STATE-1".to_vec(),
            0,
            1,
            1,
        )))
        .expect("send state-1 tree frame");
    let _ = read_attach_data_until(&mut peer, b"TREE-STATE-1").await;

    // Dismissal publishes the epoch before it can finish producing the fresh
    // base repaint. Concurrent refresh work may still enqueue state-1 frames;
    // the attach loop must reject all of them once state 2 is visible.
    persistent_overlay_epoch.store(2, Ordering::SeqCst);
    control_tx
        .send(AttachControl::switch(test_attach_target(
            &session_name,
            b"STALE-BASE-STATE-1",
            Some(1),
        )))
        .expect("send stale state-1 switch");
    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            b"STALE-TREE-STATE-1".to_vec(),
            1,
            2,
            1,
        )))
        .expect("send stale state-1 overlay");
    control_tx
        .send(AttachControl::switch(test_attach_target(
            &session_name,
            b"BASE-AFTER-DISMISS",
            None,
        )))
        .expect("send fresh base switch");

    let refreshed = read_attach_data_until(&mut peer, b"BASE-AFTER-DISMISS").await;
    let refreshed_text = String::from_utf8_lossy(&refreshed);
    assert!(
        !refreshed_text.contains("STALE-BASE-STATE-1")
            && !refreshed_text.contains("STALE-TREE-STATE-1")
            && !refreshed_text.contains("TREE-STATE-1"),
        "state-2 dismissal must fence every queued state-1 frame before the fresh base: {refreshed_text:?}"
    );

    control_tx
        .send(AttachControl::switch(test_attach_target(
            &session_name,
            b"STALE-BASE-AFTER-FRESH",
            Some(1),
        )))
        .expect("send late stale state-1 switch");
    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            b"STALE-TREE-AFTER-FRESH".to_vec(),
            2,
            3,
            1,
        )))
        .expect("send late stale state-1 overlay");
    control_tx
        .send(AttachControl::Write(b"AFTER-STALE-MARKER".to_vec()))
        .expect("send reliable marker after stale controls");

    let after_stale = read_attach_data_until(&mut peer, b"AFTER-STALE-MARKER").await;
    let after_stale_text = String::from_utf8_lossy(&after_stale);
    assert!(
        !after_stale_text.contains("STALE-BASE-AFTER-FRESH")
            && !after_stale_text.contains("STALE-TREE-AFTER-FRESH"),
        "state-2 dismissal must keep fencing state-1 frames after the fresh base: {after_stale_text:?}"
    );

    shutdown_tx.send(()).expect("request attach shutdown");
    let result = attach_task.await.expect("attach task join");
    assert!(
        result.is_ok(),
        "forward_attach should stay healthy: {result:?}"
    );
}

#[tokio::test]
async fn forward_attach_defers_kitty_passthroughs_until_persistent_overlay_clears() {
    let handler = Arc::new(RequestHandler::new());
    let session_name = SessionName::new("alpha").expect("valid session name");
    let (stream, mut peer) = tokio::net::UnixStream::pair().expect("attach stream pair");
    let (shutdown_tx, shutdown_rx) = watch::channel(());
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    let closing = Arc::new(AtomicBool::new(false));
    let pane_output = pane_output_channel();
    let live_input = LiveAttachInputContext::unregistered_for_test(handler, std::process::id());

    let attach_task = tokio::spawn(forward_attach(
        stream,
        test_attach_target_with_output(&session_name, b"BASE-0", None, pane_output.clone(), true),
        Vec::new(),
        shutdown_rx,
        control_rx,
        Arc::new(AtomicUsize::new(0)),
        closing,
        Arc::new(AtomicU64::new(0)),
        live_input,
        false,
    ));

    let _ = read_attach_data_until(&mut peer, b"BASE-0").await;
    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            b"MENU".to_vec(),
            0,
            1,
            7,
        )))
        .expect("send persistent overlay");
    let _ = read_attach_data_until(&mut peer, b"MENU").await;

    pane_output.send_for_generation_with_passthroughs(
        None,
        b"tick".to_vec(),
        vec![rmux_core::TerminalPassthrough::kitty_graphics(
            0,
            0,
            b"Gf=100;AAA",
        )],
    );
    let pending = read_attach_data_for(&mut peer, Duration::from_millis(100)).await;
    assert!(
        !pending
            .windows(b"\x1b_G".len())
            .any(|window| window == b"\x1b_G"),
        "kitty passthrough should not be emitted while overlay is visible: {pending:?}"
    );

    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            Vec::new(),
            0,
            2,
            8,
        )))
        .expect("send persistent overlay clear");

    let rendered = read_attach_data_until(&mut peer, b"\x1b_Gf=100;AAA\x1b\\").await;
    assert!(
        rendered
            .windows(b"\x1b_Gf=100;AAA\x1b\\".len())
            .any(|window| window == b"\x1b_Gf=100;AAA\x1b\\"),
        "deferred kitty passthrough should flush after overlay clears: {rendered:?}"
    );

    shutdown_tx.send(()).expect("request attach shutdown");
    let result = attach_task.await.expect("attach task join");
    assert!(
        result.is_ok(),
        "forward_attach should stay healthy: {result:?}"
    );
}

#[tokio::test]
async fn forward_attach_defers_sixel_passthroughs_until_persistent_overlay_clears() {
    let handler = Arc::new(RequestHandler::new());
    let session_name = SessionName::new("alpha").expect("valid session name");
    let (stream, mut peer) = tokio::net::UnixStream::pair().expect("attach stream pair");
    let (shutdown_tx, shutdown_rx) = watch::channel(());
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    let closing = Arc::new(AtomicBool::new(false));
    let pane_output = pane_output_channel();
    let live_input = LiveAttachInputContext::unregistered_for_test(handler, std::process::id());

    let attach_task = tokio::spawn(forward_attach(
        stream,
        test_attach_target_with_protocols(
            &session_name,
            b"BASE-0",
            None,
            pane_output.clone(),
            false,
            true,
        ),
        Vec::new(),
        shutdown_rx,
        control_rx,
        Arc::new(AtomicUsize::new(0)),
        closing,
        Arc::new(AtomicU64::new(0)),
        live_input,
        false,
    ));

    let _ = read_attach_data_until(&mut peer, b"BASE-0").await;
    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            b"MENU".to_vec(),
            0,
            1,
            7,
        )))
        .expect("send persistent overlay");
    let _ = read_attach_data_until(&mut peer, b"MENU").await;

    pane_output.send_for_generation_with_passthroughs(
        None,
        b"tick".to_vec(),
        vec![rmux_core::TerminalPassthrough::sixel(0, 0, b"q#0!10~")],
    );
    let pending = read_attach_data_for(&mut peer, Duration::from_millis(100)).await;
    assert!(
        !pending
            .windows(b"\x1bPq#0!10~\x1b\\".len())
            .any(|window| window == b"\x1bPq#0!10~\x1b\\"),
        "sixel passthrough should not be emitted while overlay is visible: {pending:?}"
    );

    control_tx
        .send(AttachControl::Overlay(OverlayFrame::persistent_with_state(
            Vec::new(),
            0,
            2,
            8,
        )))
        .expect("send persistent overlay clear");

    let rendered = read_attach_data_until(&mut peer, b"\x1bPq#0!10~\x1b\\").await;
    assert!(
        rendered
            .windows(b"\x1bPq#0!10~\x1b\\".len())
            .any(|window| window == b"\x1bPq#0!10~\x1b\\"),
        "deferred sixel passthrough should flush after overlay clears: {rendered:?}"
    );

    shutdown_tx.send(()).expect("request attach shutdown");
    let result = attach_task.await.expect("attach task join");
    assert!(
        result.is_ok(),
        "forward_attach should stay healthy: {result:?}"
    );
}

#[tokio::test]
async fn forward_attach_drops_kitty_passthroughs_when_target_gate_is_disabled() {
    let handler = Arc::new(RequestHandler::new());
    let session_name = SessionName::new("alpha").expect("valid session name");
    let (stream, mut peer) = tokio::net::UnixStream::pair().expect("attach stream pair");
    let (shutdown_tx, shutdown_rx) = watch::channel(());
    let (_control_tx, control_rx) = mpsc::unbounded_channel();
    let closing = Arc::new(AtomicBool::new(false));
    let pane_output = pane_output_channel();
    let live_input = LiveAttachInputContext::unregistered_for_test(handler, std::process::id());

    let attach_task = tokio::spawn(forward_attach(
        stream,
        test_attach_target_with_output(&session_name, b"BASE-0", None, pane_output.clone(), false),
        Vec::new(),
        shutdown_rx,
        control_rx,
        Arc::new(AtomicUsize::new(0)),
        closing,
        Arc::new(AtomicU64::new(0)),
        live_input,
        false,
    ));

    let _ = read_attach_data_until(&mut peer, b"BASE-0").await;
    pane_output.send_for_generation_with_passthroughs(
        None,
        b"tick".to_vec(),
        vec![rmux_core::TerminalPassthrough::kitty_graphics(
            0,
            0,
            b"Gf=100;AAA",
        )],
    );

    let pending = read_attach_data_for(&mut peer, Duration::from_millis(100)).await;
    assert!(
        !pending
            .windows(b"\x1b_G".len())
            .any(|window| window == b"\x1b_G"),
        "disabled kitty passthrough target should never emit ESC_G: {pending:?}"
    );

    shutdown_tx.send(()).expect("request attach shutdown");
    let result = attach_task.await.expect("attach task join");
    assert!(
        result.is_ok(),
        "forward_attach should stay healthy: {result:?}"
    );
}

async fn read_attach_data_for(peer: &mut tokio::net::UnixStream, duration: Duration) -> Vec<u8> {
    let mut collected = Vec::new();
    let mut frame_bytes = [0_u8; 4096];
    let mut decoder = AttachFrameDecoder::new();
    let deadline = tokio::time::sleep(duration);
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            _ = &mut deadline => break,
            result = peer.read(&mut frame_bytes) => {
                let bytes_read = result.expect("read peer bytes");
                if bytes_read == 0 {
                    break;
                }
                decoder.push_bytes(&frame_bytes[..bytes_read]);
                while let Some(message) = decoder.next_message().expect("decode attach frame") {
                    if let AttachMessage::Data(bytes) | AttachMessage::Render(bytes) = message {
                        collected.extend_from_slice(&bytes);
                    }
                }
            }
        }
    }

    collected
}
