//! A read-only attached client never receives an order that makes the client
//! itself run a command or stop its own terminal: `detach-client -E`, the lock
//! command (`lock-client`, `lock-session`, `lock-server`, `lock-after-time`)
//! and `suspend-client`. The refusal is sticky: once a client generation has
//! been read-only, removing the flag later never re-arms those orders.
//! Ordinary neighbours keep their behaviour.

use super::super::attach_support::ClientFlags;
use super::*;
use rmux_proto::request::{RefreshClientRequest, SuspendClientRequest, SwitchClientExt3Request};
use rmux_proto::{LockClientRequest, LockSessionRequest};

const HARDENED_PID: u32 = 4_101;
const ORDINARY_PID: u32 = 4_102;
const REQUESTER_PID: u32 = 4_103;
/// A socket holder that is not itself an attached client.
const OUTSIDE_PID: u32 = u32::MAX - 4_104;

const DETACH_EXEC_REFUSED: &str =
    "client is read-only: -E refused, client detached without command";
const LOCK_CLIENT_REFUSED: &str = "client is read-only: lock-client refused";
const SUSPEND_CLIENT_REFUSED: &str = "client is read-only: suspend-client refused";

async fn new_demo_session(handler: &RequestHandler) -> SessionName {
    let demo = session_name("demo");
    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: demo.clone(),
                detached: true,
                size: Some(TerminalSize { cols: 80, rows: 24 }),
                environment: None,
            }))
            .await,
    );
    let set = handler
        .handle(Request::SetOption(SetOptionRequest {
            scope: ScopeSelector::Global,
            option: OptionName::LockCommand,
            value: "touch hardened-lock-marker".to_owned(),
            mode: SetOptionMode::Replace,
        }))
        .await;
    assert!(matches!(set, Response::SetOption(_)), "{set:?}");
    demo
}

async fn attach_with_flags(
    handler: &RequestHandler,
    pid: u32,
    session: &SessionName,
    flags: ClientFlags,
) -> mpsc::UnboundedReceiver<AttachControl> {
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    handler
        .register_attach_with_closing(
            pid,
            session.clone(),
            control_tx,
            Arc::new(AtomicBool::new(false)),
            OuterTerminalContext::default(),
            flags,
        )
        .await;
    control_rx
}

async fn attach_read_only(
    handler: &RequestHandler,
    pid: u32,
    session: &SessionName,
) -> mpsc::UnboundedReceiver<AttachControl> {
    attach_with_flags(
        handler,
        pid,
        session,
        ClientFlags::default().with_read_only(),
    )
    .await
}

async fn attach_ordinary(
    handler: &RequestHandler,
    pid: u32,
    session: &SessionName,
) -> mpsc::UnboundedReceiver<AttachControl> {
    attach_with_flags(handler, pid, session, ClientFlags::default()).await
}

/// Every producer enqueues before it answers, so the queue is complete once
/// the response has been returned.
fn drain_kinds(control_rx: &mut mpsc::UnboundedReceiver<AttachControl>) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    while let Ok(control) = control_rx.try_recv() {
        kinds.push(match control {
            AttachControl::Detach => "detach",
            AttachControl::DetachKill => "detach-kill",
            AttachControl::DetachExecShellCommand(_) => "detach-exec",
            AttachControl::LockShellCommand(_) => "lock",
            AttachControl::Suspend => "suspend",
            _ => continue,
        });
    }
    kinds
}

fn assert_server_error(response: &Response, expected: &str) {
    match response {
        Response::Error(ErrorResponse {
            error: RmuxError::Server(message),
        }) => assert_eq!(message, expected),
        other => panic!("expected server error {expected:?}, got {other:?}"),
    }
}

async fn suspended(handler: &RequestHandler, pid: u32) -> Option<bool> {
    handler
        .active_attach
        .lock()
        .await
        .by_pid
        .get(&pid)
        .filter(|active| !active.closing.load(Ordering::SeqCst))
        .map(|active| active.suspended)
}

async fn is_read_only(handler: &RequestHandler, pid: u32) -> bool {
    handler
        .active_attach
        .lock()
        .await
        .by_pid
        .get(&pid)
        .expect("client remains attached")
        .flags
        .contains(ClientFlags::READONLY)
}

fn detach_exec(target_client: Option<u32>, command: &str) -> Request {
    Request::DetachClientExt(DetachClientExtRequest {
        target_client: target_client.map(|pid| pid.to_string()),
        all_other_clients: false,
        target_session: None,
        kill_on_detach: false,
        exec_command: Some(command.to_owned()),
    })
}

fn lock_client(pid: u32) -> Request {
    Request::LockClient(LockClientRequest {
        target_client: pid.to_string(),
    })
}

fn suspend_client(pid: u32) -> Request {
    Request::SuspendClient(SuspendClientRequest {
        target_client: Some(pid.to_string()),
    })
}

fn refresh_client_flags(pid: u32, flags: &str) -> Request {
    Request::RefreshClient(Box::new(RefreshClientRequest {
        target_client: Some(pid.to_string()),
        adjustment: None,
        clear_pan: false,
        pan_left: false,
        pan_right: false,
        pan_up: false,
        pan_down: false,
        status_only: false,
        clipboard_query: false,
        flags: Some(flags.to_owned()),
        flags_alias: None,
        subscriptions: vec![],
        subscriptions_format: vec![],
        control_size: None,
        colour_report: None,
    }))
}

fn toggle_read_only(pid: u32) -> Request {
    Request::SwitchClientExt3(Box::new(SwitchClientExt3Request {
        target_client: Some(pid.to_string()),
        target: None,
        key_table: None,
        last_session: false,
        next_session: false,
        previous_session: false,
        toggle_read_only: true,
        sort_order: None,
        skip_environment_update: false,
        zoom: false,
    }))
}

async fn send(handler: &RequestHandler, requester_pid: u32, request: Request) -> Response {
    handler.dispatch(requester_pid, request).await.response
}

/// Tests 1 and 2: `detach-client -t C -E cmd` queues a plain detach for the
/// read-only client and tells the caller that the command was refused.
#[tokio::test]
async fn targeted_detach_exec_detaches_read_only_client_without_command() {
    for command in ["touch hardened-detach-marker", "sh"] {
        let handler = RequestHandler::new();
        let demo = new_demo_session(&handler).await;
        let mut hardened_rx = attach_read_only(&handler, HARDENED_PID, &demo).await;
        let mut ordinary_rx = attach_ordinary(&handler, ORDINARY_PID, &demo).await;

        let response = send(
            &handler,
            OUTSIDE_PID,
            detach_exec(Some(HARDENED_PID), command),
        )
        .await;
        assert_server_error(&response, DETACH_EXEC_REFUSED);
        assert_eq!(drain_kinds(&mut hardened_rx), ["detach"], "-E {command}");
        assert_eq!(suspended(&handler, HARDENED_PID).await, None, "C left");

        // The ordinary neighbour is untouched and still runs `-E`.
        assert!(drain_kinds(&mut ordinary_rx).is_empty());
        let response = send(
            &handler,
            OUTSIDE_PID,
            detach_exec(Some(ORDINARY_PID), command),
        )
        .await;
        assert!(
            matches!(response, Response::DetachClient(_)),
            "{response:?}"
        );
        assert_eq!(drain_kinds(&mut ordinary_rx), ["detach-exec"]);
    }
}

/// Test 3: `-a -E` plainly detaches the read-only clients and keeps `-E` for
/// ordinary ones; the requester stays and the command succeeds.
#[tokio::test]
async fn detach_all_others_exec_runs_only_for_ordinary_clients() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let mut requester_rx = attach_ordinary(&handler, REQUESTER_PID, &demo).await;
    let mut hardened_rx = attach_read_only(&handler, HARDENED_PID, &demo).await;
    let mut ordinary_rx = attach_ordinary(&handler, ORDINARY_PID, &demo).await;

    let response = send(
        &handler,
        REQUESTER_PID,
        Request::DetachClientExt(DetachClientExtRequest {
            target_client: None,
            all_other_clients: true,
            target_session: None,
            kill_on_detach: false,
            exec_command: Some("touch hardened-detach-marker".to_owned()),
        }),
    )
    .await;
    assert!(
        matches!(response, Response::DetachClient(_)),
        "{response:?}"
    );
    assert_eq!(drain_kinds(&mut hardened_rx), ["detach"]);
    assert_eq!(drain_kinds(&mut ordinary_rx), ["detach-exec"]);
    assert!(drain_kinds(&mut requester_rx).is_empty());
}

/// Test 3b: `-s demo -E` behaves like `-a -E`.
#[tokio::test]
async fn detach_session_exec_runs_only_for_ordinary_clients() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let mut hardened_rx = attach_read_only(&handler, HARDENED_PID, &demo).await;
    let mut ordinary_rx = attach_ordinary(&handler, ORDINARY_PID, &demo).await;

    let response = send(
        &handler,
        OUTSIDE_PID,
        Request::DetachClientExt(DetachClientExtRequest {
            target_client: None,
            all_other_clients: false,
            target_session: Some(demo.clone()),
            kill_on_detach: false,
            exec_command: Some("touch hardened-detach-marker".to_owned()),
        }),
    )
    .await;
    assert!(
        matches!(response, Response::DetachClient(_)),
        "{response:?}"
    );
    assert_eq!(drain_kinds(&mut hardened_rx), ["detach"]);
    assert_eq!(drain_kinds(&mut ordinary_rx), ["detach-exec"]);
}

/// Test 4: a targeted lock is an error without effect; the client keeps
/// receiving output because it is never marked suspended.
#[tokio::test]
async fn targeted_lock_client_refuses_read_only_client_without_effect() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let mut hardened_rx = attach_read_only(&handler, HARDENED_PID, &demo).await;
    let mut ordinary_rx = attach_ordinary(&handler, ORDINARY_PID, &demo).await;

    let response = send(&handler, OUTSIDE_PID, lock_client(HARDENED_PID)).await;
    assert_server_error(&response, LOCK_CLIENT_REFUSED);
    assert!(drain_kinds(&mut hardened_rx).is_empty());
    assert_eq!(suspended(&handler, HARDENED_PID).await, Some(false));

    let response = send(&handler, OUTSIDE_PID, lock_client(ORDINARY_PID)).await;
    assert!(matches!(response, Response::LockClient(_)), "{response:?}");
    assert_eq!(drain_kinds(&mut ordinary_rx), ["lock"]);
    assert_eq!(suspended(&handler, ORDINARY_PID).await, Some(true));
}

/// Tests 5 and 6: session and server locks skip read-only clients silently.
#[tokio::test]
async fn session_and_server_locks_skip_read_only_clients() {
    for scope in ["lock-session", "lock-server"] {
        let handler = RequestHandler::new();
        let demo = new_demo_session(&handler).await;
        let mut hardened_rx = attach_read_only(&handler, HARDENED_PID, &demo).await;
        let mut ordinary_rx = attach_ordinary(&handler, ORDINARY_PID, &demo).await;

        let request = if scope == "lock-session" {
            Request::LockSession(LockSessionRequest {
                target: demo.clone(),
            })
        } else {
            Request::LockServer(rmux_proto::LockServerRequest)
        };
        let response = send(&handler, OUTSIDE_PID, request).await;
        assert!(
            matches!(response, Response::LockSession(_) | Response::LockServer(_)),
            "{scope}: {response:?}"
        );
        assert!(drain_kinds(&mut hardened_rx).is_empty(), "{scope}");
        assert_eq!(
            suspended(&handler, HARDENED_PID).await,
            Some(false),
            "{scope}"
        );
        assert_eq!(drain_kinds(&mut ordinary_rx), ["lock"], "{scope}");
        assert_eq!(
            suspended(&handler, ORDINARY_PID).await,
            Some(true),
            "{scope}"
        );
    }
}

/// Test 7: `lock-after-time` locks the idle ordinary client and never sends
/// the lock command to the read-only one.
#[tokio::test]
async fn idle_lock_skips_read_only_clients() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let set = handler
        .handle(Request::SetOption(SetOptionRequest {
            scope: ScopeSelector::Session(demo.clone()),
            option: OptionName::LockAfterTime,
            value: "1".to_owned(),
            mode: SetOptionMode::Replace,
        }))
        .await;
    assert!(matches!(set, Response::SetOption(_)), "{set:?}");
    let mut hardened_rx = attach_read_only(&handler, HARDENED_PID, &demo).await;
    let mut ordinary_rx = attach_ordinary(&handler, ORDINARY_PID, &demo).await;
    handler.reset_all_attached_lock_timers().await;

    let _ = recv_matching_attach_control(&mut ordinary_rx, "idle lock", |control| {
        matches!(control, AttachControl::LockShellCommand(_))
    })
    .await;
    // Both clients share the session timer; give any second expiry time to run.
    sleep(Duration::from_millis(1_500)).await;
    assert!(drain_kinds(&mut hardened_rx).is_empty());
    assert_eq!(suspended(&handler, HARDENED_PID).await, Some(false));
    assert_eq!(suspended(&handler, ORDINARY_PID).await, Some(true));
}

/// Test 8: a targeted suspend is an error without effect.
#[tokio::test]
async fn targeted_suspend_client_refuses_read_only_client_without_effect() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let mut hardened_rx = attach_read_only(&handler, HARDENED_PID, &demo).await;
    let mut ordinary_rx = attach_ordinary(&handler, ORDINARY_PID, &demo).await;

    let response = send(&handler, OUTSIDE_PID, suspend_client(HARDENED_PID)).await;
    assert_server_error(&response, SUSPEND_CLIENT_REFUSED);
    assert!(drain_kinds(&mut hardened_rx).is_empty());
    assert_eq!(suspended(&handler, HARDENED_PID).await, Some(false));

    let response = send(&handler, OUTSIDE_PID, suspend_client(ORDINARY_PID)).await;
    assert!(
        matches!(response, Response::SuspendClient(_)),
        "{response:?}"
    );
    assert_eq!(drain_kinds(&mut ordinary_rx), ["suspend"]);
    assert_eq!(suspended(&handler, ORDINARY_PID).await, Some(true));
}

/// A client registered without write access is read-only from registration.
#[tokio::test]
async fn client_registered_without_write_access_refuses_exec_orders() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let (control_tx, mut control_rx) = mpsc::unbounded_channel();
    handler
        .register_attach_with_access(
            HARDENED_PID,
            demo.clone(),
            None,
            AttachRegistration {
                control_tx,
                control_backlog: Arc::new(AtomicUsize::new(0)),
                closing: Arc::new(AtomicBool::new(false)),
                persistent_overlay_epoch: Arc::new(AtomicU64::new(0)),
                terminal_context: OuterTerminalContext::default(),
                client_title: None,
                flags: ClientFlags::default(),
                render_stream: false,
                uid: current_owner_uid(),
                user: handler.server_owner_identity(),
                can_write: false,
                client_size: None,
            },
        )
        .await
        .expect("registration succeeds");
    assert!(is_read_only(&handler, HARDENED_PID).await);

    let response = send(&handler, OUTSIDE_PID, suspend_client(HARDENED_PID)).await;
    assert_server_error(&response, SUSPEND_CLIENT_REFUSED);
    assert!(drain_kinds(&mut control_rx).is_empty());
}

/// ST-1: `refresh-client -f '!read-only'` from a socket holder does not
/// re-arm `-E`, lock or suspend for a client that was attached read-only.
#[tokio::test]
async fn removing_read_only_with_refresh_client_keeps_refusal() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let mut hardened_rx = attach_read_only(&handler, HARDENED_PID, &demo).await;

    let response = send(
        &handler,
        OUTSIDE_PID,
        refresh_client_flags(HARDENED_PID, "!read-only"),
    )
    .await;
    assert!(
        matches!(response, Response::RefreshClient(_)),
        "{response:?}"
    );
    assert!(!is_read_only(&handler, HARDENED_PID).await);

    let response = send(&handler, OUTSIDE_PID, lock_client(HARDENED_PID)).await;
    assert_server_error(&response, LOCK_CLIENT_REFUSED);
    let response = send(&handler, OUTSIDE_PID, suspend_client(HARDENED_PID)).await;
    assert_server_error(&response, SUSPEND_CLIENT_REFUSED);
    assert!(drain_kinds(&mut hardened_rx).is_empty());
    let response = send(
        &handler,
        OUTSIDE_PID,
        detach_exec(Some(HARDENED_PID), "touch hardened-detach-marker"),
    )
    .await;
    assert_server_error(&response, DETACH_EXEC_REFUSED);
    assert_eq!(drain_kinds(&mut hardened_rx), ["detach"]);
}

/// ST-1 variants: a client made read-only later, by `switch-client -r` or by
/// `refresh-client -f read-only`, keeps refusing after the flag is removed.
#[tokio::test]
async fn read_only_set_after_attach_latches_refusal() {
    for path in ["switch-client -r", "refresh-client -f"] {
        let handler = RequestHandler::new();
        let demo = new_demo_session(&handler).await;
        let mut client_rx = attach_ordinary(&handler, HARDENED_PID, &demo).await;
        let (set, clear) = if path == "switch-client -r" {
            (
                toggle_read_only(HARDENED_PID),
                toggle_read_only(HARDENED_PID),
            )
        } else {
            (
                refresh_client_flags(HARDENED_PID, "read-only"),
                refresh_client_flags(HARDENED_PID, "!read-only"),
            )
        };
        let response = send(&handler, OUTSIDE_PID, set).await;
        assert!(
            !matches!(response, Response::Error(_)),
            "{path}: {response:?}"
        );
        assert!(is_read_only(&handler, HARDENED_PID).await, "{path}");
        let response = send(&handler, OUTSIDE_PID, clear).await;
        assert!(
            !matches!(response, Response::Error(_)),
            "{path}: {response:?}"
        );
        assert!(!is_read_only(&handler, HARDENED_PID).await, "{path}");

        let response = send(&handler, OUTSIDE_PID, lock_client(HARDENED_PID)).await;
        assert_server_error(&response, LOCK_CLIENT_REFUSED);
        let response = send(&handler, OUTSIDE_PID, suspend_client(HARDENED_PID)).await;
        assert_server_error(&response, SUSPEND_CLIENT_REFUSED);
        assert!(drain_kinds(&mut client_rx).is_empty(), "{path}");
        assert_eq!(
            suspended(&handler, HARDENED_PID).await,
            Some(false),
            "{path}"
        );
    }
}

/// ST-2: `server-access -r` makes a live ordinary client read-only and it
/// stops receiving orders; `server-access -w` afterwards does not re-arm them.
#[tokio::test]
async fn server_access_read_only_latches_refusal() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let mut client_rx = attach_ordinary(&handler, HARDENED_PID, &demo).await;
    let uid = current_owner_uid();

    handler.update_live_access_mode(uid, false).await;
    assert!(is_read_only(&handler, HARDENED_PID).await);
    let response = send(&handler, OUTSIDE_PID, lock_client(HARDENED_PID)).await;
    assert_server_error(&response, LOCK_CLIENT_REFUSED);

    handler.update_live_access_mode(uid, true).await;
    assert!(!is_read_only(&handler, HARDENED_PID).await);
    let response = send(&handler, OUTSIDE_PID, suspend_client(HARDENED_PID)).await;
    assert_server_error(&response, SUSPEND_CLIENT_REFUSED);
    assert!(drain_kinds(&mut client_rx).is_empty());
    assert_eq!(suspended(&handler, HARDENED_PID).await, Some(false));
}

/// An ordinary client that was never read-only keeps tmux behaviour for every
/// order, including after unrelated flag changes.
#[tokio::test]
async fn ordinary_client_without_read_only_history_keeps_orders() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let mut client_rx = attach_ordinary(&handler, ORDINARY_PID, &demo).await;
    let response = send(
        &handler,
        OUTSIDE_PID,
        refresh_client_flags(ORDINARY_PID, "active-pane"),
    )
    .await;
    assert!(
        matches!(response, Response::RefreshClient(_)),
        "{response:?}"
    );

    let response = send(&handler, OUTSIDE_PID, suspend_client(ORDINARY_PID)).await;
    assert!(
        matches!(response, Response::SuspendClient(_)),
        "{response:?}"
    );
    assert_eq!(drain_kinds(&mut client_rx), ["suspend"]);
}

/// ST-1 variant: a nested `attach-session` from the read-only client itself
/// replaces its flags without `read-only`; the refusal holds.
#[tokio::test]
async fn nested_attach_session_without_read_only_keeps_refusal() {
    let handler = RequestHandler::new();
    let demo = new_demo_session(&handler).await;
    let mut hardened_rx = attach_read_only(&handler, HARDENED_PID, &demo).await;

    let response = send(
        &handler,
        HARDENED_PID,
        Request::AttachSessionExt2(Box::new(AttachSessionExt2Request {
            target: Some(demo.clone()),
            target_spec: Some(demo.to_string()),
            detach_other_clients: false,
            kill_other_clients: false,
            read_only: false,
            skip_environment_update: false,
            flags: None,
            working_directory: None,
            client_terminal: rmux_proto::ClientTerminalContext::default(),
            client_size: None,
        })),
    )
    .await;
    assert!(!matches!(response, Response::Error(_)), "{response:?}");
    assert!(!is_read_only(&handler, HARDENED_PID).await);

    let response = send(&handler, OUTSIDE_PID, lock_client(HARDENED_PID)).await;
    assert_server_error(&response, LOCK_CLIENT_REFUSED);
    assert!(drain_kinds(&mut hardened_rx).is_empty());
}
