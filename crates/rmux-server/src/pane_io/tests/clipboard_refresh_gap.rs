use super::super::control::take_pending_live_passthroughs;
use super::*;

fn check_refresh_gap(n: usize, suffix: &[u8], gap: bool) {
    let session = SessionName::new("clipboard-refresh-gap").unwrap();
    let sender = pane_output_channel_with_limits(4, 1024);
    let mut current = open_attach_target(
        test_attach_target_with_output(&session, b"BASE", None, sender.clone(), false),
        true,
    )
    .unwrap();
    if gap {
        for _ in 0..8 {
            sender.send(b"old bytes".to_vec());
        }
    }
    let mut payload = b"\x1b]52;c;".to_vec();
    payload.extend(crate::outer_terminal::encode_base64(&vec![b'x'; n]).as_bytes());
    payload.extend_from_slice(suffix);
    let expected = TerminalPassthrough::clipboard(payload);
    sender.send_for_generation_with_passthroughs(
        None,
        b"terminator".to_vec(),
        vec![expected.clone()],
    );
    let (boundary, mut replacement) = sender.subscribe_live_from_now();
    let later = TerminalPassthrough::clipboard(b"\x1b]52;c;WQ==\x07".to_vec());
    sender.send_for_generation_with_passthroughs(None, b"later".to_vec(), vec![later.clone()]);
    let (_, effects) = take_pending_live_passthroughs(&mut current, boundary);
    assert!(
        effects == vec![expected],
        "snapshot cannot replace an undelivered clipboard write"
    );
    let event = replacement.try_recv().unwrap();
    let OutputCursorItem::Event(event) = event else {
        panic!("new receiver must own the later event");
    };
    assert_eq!(event.passthroughs(), &[later]);
    assert!(
        replacement.try_recv().is_none(),
        "later write delivered once"
    );
}

#[test]
fn clipboard_refresh_gap_3mib_bel() {
    check_refresh_gap(3 * 1024 * 1024, b"\x07", true);
}
#[test]
fn clipboard_refresh_gap_3mib_st() {
    check_refresh_gap(3 * 1024 * 1024, b"\x1b\\", true);
}
#[test]
fn clipboard_refresh_gap_7mib_bel() {
    check_refresh_gap(7 * 1024 * 1024, b"\x07", true);
}
#[test]
fn clipboard_refresh_gap_7mib_st() {
    check_refresh_gap(7 * 1024 * 1024, b"\x1b\\", true);
}
#[test]
fn clipboard_refresh_gap_neighbor_without_gap() {
    check_refresh_gap(12, b"\x07", false);
}
#[test]
fn clipboard_refresh_gap_neighbor_after_generation_reset() {
    let session = SessionName::new("clipboard-generation-gap").unwrap();
    let sender = pane_output_channel_with_limits(2, 1024);
    let mut current = open_attach_target(
        test_attach_target_with_output(&session, b"BASE", None, sender.clone(), false),
        true,
    )
    .unwrap();
    sender.send_for_generation_with_passthroughs(
        None,
        b"old".to_vec(),
        vec![TerminalPassthrough::clipboard(
            b"\x1b]52;c;WA==\x07".to_vec(),
        )],
    );
    sender.reset_generation(1);
    let boundary = sender.subscribe_live_from_now().0;
    assert!(take_pending_live_passthroughs(&mut current, boundary)
        .1
        .is_empty());
}
