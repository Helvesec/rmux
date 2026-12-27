use super::{run_commands, session_name, Duration, RequestHandler};
use rmux_core::events::OutputCursorItem;
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use tokio::time::timeout;

const DISPLAY: &str = "display-message -p -t work:0.0 '#{pane_program_status_label}|#{pane_program_status_json}|#{session_program_status_json}'";

#[tokio::test]
async fn program_status_delayed_batch_cannot_repeat_a_foreground_change() {
    timeout(Duration::from_secs(10), delayed_batch())
        .await
        .unwrap();
}

async fn delayed_batch() {
    let handler = RequestHandler::new();
    // No echo or other job between q and x. Only the inner bash takes
    // the foreground, and it waits for us before returning it.
    run_commands(
        &handler,
        r#"new-session -d -s work /bin/bash --noprofile --norc -c 'stty -echo; set -m; printf "\033]7501;state=blocked:kind=question:id=q\007"; read -t 15 mark; printf m; read -t 15 emit; printf x; read -t 15 go; /bin/bash -c "read -t 15 answer"; read -t 15 finish'"#,
    )
    .await;
    let session = session_name("work");
    handler
        .wait_for_pane_startup_to_finish_for_test(&rmux_proto::PaneTarget::new(session.clone(), 0))
        .await;
    let (master, output) = {
        let state = handler.state.lock().await;
        (
            state.clone_pane_master(&session, 0, 0).unwrap(),
            state.pane_output_for_target(&session, 0, 0).unwrap(),
        )
    };
    let group = || rmux_os::process::unix::foreground_pid(master.io().as_fd()).unwrap();
    let id = "display-message -p -t work:0.0 '#{pane_program_status_id}'";
    while run_commands(&handler, id).await.trim() != "q" {
        tokio::task::yield_now().await;
    }
    let shell = group();
    run_commands(&handler, "set -w -t work:0 allow-rename on").await;

    // Stop the reader after m so we can prove x was readable, then
    // consumed but unpublished while every rename slot is occupied.
    let mut control = output.subscribe();
    control.protect_control_cursor();
    let mut events = output.subscribe();
    master.write_all(b"mark\n").unwrap();
    assert!(matches!(events.recv().await, OutputCursorItem::Event(e) if e.bytes() == b"m"));
    let queue = handler.pane_rename_queue_for_test();
    let held: Vec<_> = std::iter::from_fn(|| queue.try_admit()).collect();
    assert!(!held.is_empty());
    let readable = || {
        let mut fds = [PollFd::new(master.io(), PollFlags::IN)];
        poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            }),
        )
        .unwrap()
            != 0
    };
    master.write_all(b"emit\n").unwrap();
    while !readable() {
        tokio::task::yield_now().await;
    }
    drop(control);
    while readable() {
        tokio::task::yield_now().await;
    }
    assert!(events.try_recv().is_none());
    assert_eq!(group(), shell);
    master.write_all(b"go\n").unwrap();
    while group() == shell {
        tokio::task::yield_now().await;
    }
    let job = group();
    let before = run_commands(&handler, DISPLAY).await;
    assert!(events.try_recv().is_none());
    drop(held);
    assert!(matches!(events.recv().await, OutputCursorItem::Event(e) if e.bytes() == b"x"));
    let after = run_commands(&handler, DISPLAY).await;
    assert_eq!(group(), job);
    eprintln!("read x under {shell}, display under {job} before and after x\n{before}{after}");

    // A real second change must still expire q, without new output.
    master.write_all(b"answer\n").unwrap();
    while group() != shell {
        tokio::task::yield_now().await;
    }
    let returned = run_commands(&handler, id).await;
    master.write_all(b"finish\n").unwrap();
    assert!(returned.trim().is_empty());
    let mut fields = before.trim().split('|');
    assert!(fields
        .next()
        .unwrap()
        .ends_with("an input request (author unknown)"));
    let pane: serde_json::Value = serde_json::from_str(fields.next().unwrap()).unwrap();
    let session: serde_json::Value = serde_json::from_str(fields.next().unwrap()).unwrap();
    for status in [&pane, &session["panes"][0]] {
        assert_eq!(status["summary"]["id"], "q");
        assert_eq!(status["author_verified"], false);
    }
    assert_eq!(after, before, "delayed x replayed the shell group");
}
