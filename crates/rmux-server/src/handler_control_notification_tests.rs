use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::RequestHandler;
use crate::client_names::control_client_name;
use crate::control::{ControlModeUpgrade, ControlServerEvent, CONTROL_SERVER_EVENT_CAPACITY};
use crate::pane_io::AttachControl;
use rmux_core::LifecycleEvent;
use rmux_proto::{
    ControlMode, DeleteBufferRequest, DetachClientRequest, DisplayMessageExtRequest,
    DisplayMessageRequest, HookLifecycle, HookName, KillSessionRequest, KillWindowRequest,
    NewSessionRequest, NewWindowRequest, RenameSessionRequest, RenameWindowRequest, Request,
    Response, ScopeSelector, SelectWindowRequest, SessionName, SetBufferRequest, SetHookRequest,
    ShowOptionsRequest, SplitDirection, SplitWindowRequest, SplitWindowTarget, SwitchClientRequest,
    Target, TerminalSize, WindowTarget,
};
use tokio::sync::mpsc;

fn session_name(value: &str) -> SessionName {
    SessionName::new(value).expect("valid session name")
}

async fn new_session(handler: &RequestHandler, session_name: &SessionName) {
    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: session_name.clone(),
                detached: true,
                size: Some(TerminalSize { cols: 80, rows: 24 }),
                environment: None,
            }))
            .await,
    );
}

async fn new_window(
    handler: &RequestHandler,
    session_name: &SessionName,
    name: Option<&str>,
) -> WindowTarget {
    let response = handler
        .handle(Request::NewWindow(Box::new(NewWindowRequest {
            target: session_name.clone(),
            name: name.map(str::to_owned),
            detached: true,
            start_directory: None,
            environment: None,
            command: None,
            process_command: None,
            target_window_index: None,
            insert_at_target: false,
        })))
        .await;

    let Response::NewWindow(response) = response else {
        panic!("expected new-window response");
    };

    response.target
}

async fn register_control_client(
    handler: &RequestHandler,
    requester_pid: u32,
    session_name: Option<SessionName>,
) -> mpsc::Receiver<ControlServerEvent> {
    let (event_tx, event_rx) = mpsc::channel(CONTROL_SERVER_EVENT_CAPACITY);
    let _control_id = handler
        .register_control_with_closing(
            requester_pid,
            ControlModeUpgrade {
                initial_command_count: 0,
                mode: ControlMode::Plain,
                terminal_context: crate::outer_terminal::OuterTerminalContext::default()
                    .with_client_terminal(&rmux_proto::ClientTerminalContext {
                        terminal_features: Vec::new(),
                        utf8: true,
                    }),
            },
            event_tx,
            Arc::new(AtomicBool::new(false)),
        )
        .await;
    if let Some(session_name) = session_name {
        handler
            .set_control_session(requester_pid, Some(session_name))
            .await
            .expect("control session set succeeds");
    }
    event_rx
}

fn drain_control_notifications(rx: &mut mpsc::Receiver<ControlServerEvent>) -> Vec<String> {
    let mut lines = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(ControlServerEvent::Notification(line)) => lines.push(line),
            Ok(
                ControlServerEvent::SessionChanged(_)
                | ControlServerEvent::SessionChangedAt { .. }
                | ControlServerEvent::FormatSubscriptions(_)
                | ControlServerEvent::PaneOutputActions(_)
                | ControlServerEvent::Refresh,
            ) => {}
            Ok(ControlServerEvent::Exit(reason)) => {
                panic!("unexpected control exit: {reason:?}");
            }
            Err(mpsc::error::TryRecvError::Empty | mpsc::error::TryRecvError::Disconnected) => {
                break;
            }
        }
    }
    lines
}

fn collect_control_events(rx: &mut mpsc::Receiver<ControlServerEvent>) -> Vec<ControlServerEvent> {
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    events
}

#[tokio::test]
async fn full_control_server_event_queue_defers_removal_until_transport_finishes() {
    let handler = RequestHandler::new();
    let requester_pid = 4242;
    let attached_session = session_name("full-control-event-queue");
    new_session(&handler, &attached_session).await;
    let attached_session_id = {
        let state = handler.state.lock().await;
        state
            .sessions
            .session(&attached_session)
            .expect("attached session exists")
            .id()
    };
    let (event_tx, mut event_rx) = mpsc::channel(CONTROL_SERVER_EVENT_CAPACITY);
    let closing = Arc::new(AtomicBool::new(false));
    let control_id = handler
        .register_control_with_closing(
            requester_pid,
            ControlModeUpgrade {
                initial_command_count: 0,
                mode: ControlMode::Plain,
                terminal_context: crate::outer_terminal::OuterTerminalContext::default(),
            },
            event_tx,
            Arc::clone(&closing),
        )
        .await;
    handler
        .set_control_session(requester_pid, Some(attached_session.clone()))
        .await
        .expect("control session set succeeds");
    assert!(matches!(
        event_rx.try_recv(),
        Ok(ControlServerEvent::SessionChanged(Some(ref session_name)))
            | Ok(ControlServerEvent::SessionChangedAt {
                ref session_name,
                ..
            })
            if session_name == &attached_session
    ));
    let mut lifecycle = handler.subscribe_lifecycle_events();

    for index in 0..CONTROL_SERVER_EVENT_CAPACITY {
        handler
            .send_control_notification_to(requester_pid, format!("%message queued-{index}"))
            .await;
    }

    assert_eq!(event_rx.len(), CONTROL_SERVER_EVENT_CAPACITY);
    assert_eq!(event_rx.max_capacity(), CONTROL_SERVER_EVENT_CAPACITY);
    assert!(!closing.load(Ordering::SeqCst));
    assert!(handler.is_control_client(requester_pid).await);

    handler
        .send_control_notification_to(requester_pid, "%message overflow".to_owned())
        .await;

    assert_eq!(event_rx.len(), CONTROL_SERVER_EVENT_CAPACITY);
    assert!(!event_rx.is_closed());
    assert!(closing.load(Ordering::SeqCst));
    assert!(!handler.is_control_client(requester_pid).await);
    {
        let active_control = handler.active_control.lock().await;
        let active = active_control
            .by_pid
            .get(&requester_pid)
            .expect("closing control stays registered until its transport finishes");
        assert_eq!(active.id, control_id);
        assert_eq!(active.session_id, Some(attached_session_id));
    }
    assert!(matches!(
        event_rx.try_recv(),
        Ok(ControlServerEvent::Notification(line)) if line == "%message queued-0"
    ));
    handler
        .send_control_notification_to(requester_pid, "%message after-closing".to_owned())
        .await;
    assert_eq!(
        event_rx.len(),
        CONTROL_SERVER_EVENT_CAPACITY - 1,
        "closing clients reject later server events even after capacity becomes available"
    );

    handler.finish_control(requester_pid, control_id).await;

    assert!(event_rx.is_closed());
    assert!(!handler
        .active_control
        .lock()
        .await
        .by_pid
        .contains_key(&requester_pid));
    let detached = tokio::time::timeout(Duration::from_secs(1), lifecycle.recv())
        .await
        .expect("transport finish publishes client-detached")
        .expect("lifecycle channel remains open");
    assert_eq!(detached.control_session_identity, Some(attached_session_id));
    assert!(matches!(
        detached.event,
        LifecycleEvent::ClientDetached {
            session_name,
            client_name: Some(client_name),
        } if session_name == attached_session
            && client_name == control_client_name(requester_pid)
    ));
}

async fn session_id(handler: &RequestHandler, session_name: &SessionName) -> u32 {
    let state = handler.state.lock().await;
    state
        .sessions
        .session(session_name)
        .expect("session exists")
        .id()
        .as_u32()
}

async fn window_id(handler: &RequestHandler, target: &WindowTarget) -> u32 {
    let state = handler.state.lock().await;
    state
        .sessions
        .session(target.session_name())
        .and_then(|session| session.window_at(target.window_index()))
        .expect("window exists")
        .id()
        .as_u32()
}

async fn dispatch_as(handler: &RequestHandler, requester_pid: u32, request: Request) -> Response {
    let mut lifecycle_events = handler.subscribe_lifecycle_events();
    let outcome = handler.dispatch(requester_pid, request).await;

    loop {
        match lifecycle_events.try_recv() {
            Ok(event) => handler.dispatch_lifecycle_hook(event).await,
            Err(
                tokio::sync::broadcast::error::TryRecvError::Empty
                | tokio::sync::broadcast::error::TryRecvError::Closed,
            ) => break,
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(skipped)) => {
                panic!("lifecycle events lagged during test: {skipped}");
            }
        }
    }

    outcome.response
}

/// Returns the `#{client_name}` `list-clients` reports for `pid`.
async fn listed_client_name(handler: &RequestHandler, pid: u32) -> String {
    let response = handler
        .handle(Request::ListClients(Box::new(
            rmux_proto::ListClientsRequest {
                format: Some("#{client_pid}|#{client_name}".to_owned()),
                target_session: None,
                filter: None,
                sort_order: None,
                reversed: false,
            },
        )))
        .await;
    let Response::ListClients(response) = response else {
        panic!("expected list-clients response");
    };
    let prefix = format!("{pid}|");
    String::from_utf8(response.output.stdout().to_vec())
        .expect("list-clients output is utf-8")
        .lines()
        .find_map(|line| line.strip_prefix(&prefix).map(str::to_owned))
        .expect("list-clients reports the client")
}

async fn prepared_client_session_changed(
    handler: &RequestHandler,
    session_name: SessionName,
    session_id: rmux_proto::SessionId,
    client_name: &str,
) -> super::QueuedLifecycleEvent {
    let mut events = handler.subscribe_lifecycle_events();
    handler
        .emit_for_session_identity(
            LifecycleEvent::ClientSessionChanged {
                session_name: session_name.clone(),
                client_name: Some(client_name.to_owned()),
            },
            &session_name,
            session_id,
        )
        .await;
    events
        .recv()
        .await
        .expect("exact client-session-changed event queued")
}

#[tokio::test]
async fn control_switch_client_sends_self_and_other_session_notifications() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    let beta = session_name("beta");
    new_session(&handler, &alpha).await;
    new_session(&handler, &beta).await;

    let mut self_rx = register_control_client(&handler, 101, Some(alpha.clone())).await;
    let mut other_rx = register_control_client(&handler, 202, Some(alpha.clone())).await;
    let mut detached_rx = register_control_client(&handler, 303, None).await;
    let _ = drain_control_notifications(&mut self_rx);
    let _ = drain_control_notifications(&mut other_rx);
    let _ = drain_control_notifications(&mut detached_rx);

    let response = dispatch_as(
        &handler,
        101,
        Request::SwitchClient(SwitchClientRequest {
            target: beta.clone(),
        }),
    )
    .await;

    assert_eq!(
        response,
        Response::SwitchClient(rmux_proto::SwitchClientResponse {
            session_name: beta.clone(),
        })
    );

    let beta_id = session_id(&handler, &beta).await;
    assert_eq!(
        drain_control_notifications(&mut self_rx),
        vec![format!("%session-changed ${beta_id} {beta}")]
    );
    assert_eq!(
        drain_control_notifications(&mut other_rx),
        vec![format!(
            "%client-session-changed client-101 ${beta_id} {beta}"
        )]
    );
    assert!(drain_control_notifications(&mut detached_rx).is_empty());
}

/// Frozen tmux 3.7b, measured 2026-07-25 with two `-C` clients (pids
/// 74711/74712) on session `alpha`: after 74711 runs `switch-client -t beta`
/// and then detaches, the surviving client is told
///
///     %client-session-changed client-74711 $1 beta
///     %client-detached client-74711
///
/// The token is the same name `list-clients -F '#{client_name}'` reports for
/// that client. A frontend keys its client table on that name, so the two
/// surfaces must never spell the same client differently.
#[tokio::test]
async fn control_notifications_name_clients_the_way_list_clients_does() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    let beta = session_name("beta");
    new_session(&handler, &alpha).await;
    new_session(&handler, &beta).await;

    let switching_pid = 74_711;
    let mut switching_rx =
        register_control_client(&handler, switching_pid, Some(alpha.clone())).await;
    let mut watching_rx = register_control_client(&handler, 74_712, Some(alpha.clone())).await;
    let _ = drain_control_notifications(&mut switching_rx);
    let _ = drain_control_notifications(&mut watching_rx);

    let listed = listed_client_name(&handler, switching_pid).await;
    assert_eq!(listed, format!("client-{switching_pid}"));

    let response = dispatch_as(
        &handler,
        switching_pid,
        Request::SwitchClient(SwitchClientRequest {
            target: beta.clone(),
        }),
    )
    .await;
    assert_eq!(
        response,
        Response::SwitchClient(rmux_proto::SwitchClientResponse {
            session_name: beta.clone(),
        })
    );

    let beta_id = session_id(&handler, &beta).await;
    assert_eq!(
        drain_control_notifications(&mut watching_rx),
        vec![format!(
            "%client-session-changed {listed} ${beta_id} {beta}"
        )]
    );
    assert_eq!(
        drain_control_notifications(&mut switching_rx),
        vec![format!("%session-changed ${beta_id} {beta}")],
        "the switching client still recognises its own move"
    );

    let response = dispatch_as(
        &handler,
        switching_pid,
        Request::DetachClient(DetachClientRequest),
    )
    .await;
    assert_eq!(
        response,
        Response::DetachClient(rmux_proto::DetachClientResponse)
    );
    assert_eq!(
        drain_control_notifications(&mut watching_rx),
        vec![format!("%client-detached {listed}")]
    );
}

#[tokio::test]
async fn control_window_notifications_follow_each_clients_session_visibility() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    let beta = session_name("beta");
    new_session(&handler, &alpha).await;
    new_session(&handler, &beta).await;

    let mut alpha_rx = register_control_client(&handler, 410, Some(alpha.clone())).await;
    let mut beta_rx = register_control_client(&handler, 420, Some(beta.clone())).await;
    let _ = drain_control_notifications(&mut alpha_rx);
    let _ = drain_control_notifications(&mut beta_rx);

    let target = new_window(&handler, &alpha, Some("logs")).await;
    let window_id = window_id(&handler, &target).await;

    assert_eq!(
        drain_control_notifications(&mut alpha_rx),
        vec![format!("%window-add @{window_id}")]
    );
    assert_eq!(
        drain_control_notifications(&mut beta_rx),
        vec![format!("%unlinked-window-add @{window_id}")]
    );

    let renamed = handler
        .handle(Request::RenameWindow(RenameWindowRequest {
            target: target.clone(),
            name: "build".to_owned(),
        }))
        .await;
    assert!(matches!(renamed, Response::RenameWindow(_)));

    assert_eq!(
        drain_control_notifications(&mut alpha_rx),
        vec![format!("%window-renamed @{window_id} build")]
    );
    assert_eq!(
        drain_control_notifications(&mut beta_rx),
        vec![format!("%unlinked-window-renamed @{window_id} build")]
    );

    let renamed = handler
        .handle(Request::RenameWindow(RenameWindowRequest {
            target: target.clone(),
            name: "bad\n%output %1 injected".to_owned(),
        }))
        .await;
    assert!(matches!(renamed, Response::RenameWindow(_)));

    assert_eq!(
        drain_control_notifications(&mut alpha_rx),
        vec![format!(
            "%window-renamed @{window_id} bad\\012%output %1 injected"
        )]
    );
    assert_eq!(
        drain_control_notifications(&mut beta_rx),
        vec![format!(
            "%unlinked-window-renamed @{window_id} bad\\012%output %1 injected"
        )]
    );
}

#[tokio::test]
async fn window_close_notifications_follow_each_clients_session_visibility() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    let beta = session_name("beta");
    new_session(&handler, &alpha).await;
    new_session(&handler, &beta).await;

    let mut alpha_rx = register_control_client(&handler, 430, Some(alpha.clone())).await;
    let mut beta_rx = register_control_client(&handler, 440, Some(beta)).await;
    let _ = drain_control_notifications(&mut alpha_rx);
    let _ = drain_control_notifications(&mut beta_rx);

    let target = new_window(&handler, &alpha, Some("logs")).await;
    let window_id = window_id(&handler, &target).await;
    let _ = drain_control_notifications(&mut alpha_rx);
    let _ = drain_control_notifications(&mut beta_rx);

    let response = handler
        .handle(Request::KillWindow(KillWindowRequest {
            target,
            kill_all_others: false,
        }))
        .await;
    assert!(matches!(response, Response::KillWindow(_)));

    assert_eq!(
        drain_control_notifications(&mut alpha_rx),
        vec![format!("%unlinked-window-close @{window_id}")]
    );
    assert_eq!(
        drain_control_notifications(&mut beta_rx),
        vec![format!("%unlinked-window-close @{window_id}")]
    );
}

#[tokio::test]
async fn killing_the_only_window_notifies_surviving_control_in_tmux_order() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    let beta = session_name("beta");
    new_session(&handler, &alpha).await;
    new_session(&handler, &beta).await;

    let alpha_window_id = window_id(&handler, &WindowTarget::new(alpha.clone())).await;

    let mut control_rx = register_control_client(&handler, 450, Some(beta)).await;
    let _ = drain_control_notifications(&mut control_rx);

    let response = handler
        .handle(Request::KillWindow(KillWindowRequest {
            target: WindowTarget::with_window(alpha.clone(), 0),
            kill_all_others: false,
        }))
        .await;
    assert!(matches!(response, Response::KillWindow(_)));
    assert!(handler
        .state
        .lock()
        .await
        .sessions
        .session(&alpha)
        .is_none());
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec![
            format!("%unlinked-window-close @{alpha_window_id}"),
            "%sessions-changed".to_owned(),
        ]
    );
}

#[tokio::test]
async fn paste_buffer_notifications_use_the_buffer_name() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    new_session(&handler, &alpha).await;

    let mut control_rx = register_control_client(&handler, 510, Some(alpha)).await;
    let _ = drain_control_notifications(&mut control_rx);

    let set_response = handler
        .handle(Request::SetBuffer(Box::new(SetBufferRequest {
            name: Some("named".to_owned()),
            content: b"hello".to_vec(),
            append: false,
            set_clipboard: false,
            new_name: None,
            target_client: None,
        })))
        .await;
    assert!(matches!(set_response, Response::SetBuffer(_)));
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%paste-buffer-changed named".to_owned()]
    );

    let delete_response = handler
        .handle(Request::DeleteBuffer(DeleteBufferRequest {
            name: Some("named".to_owned()),
        }))
        .await;
    assert!(matches!(delete_response, Response::DeleteBuffer(_)));
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%paste-buffer-deleted named".to_owned()]
    );

    let set_response = handler
        .handle(Request::SetBuffer(Box::new(SetBufferRequest {
            name: Some("bad\nname".to_owned()),
            content: b"hello".to_vec(),
            append: false,
            set_clipboard: false,
            new_name: None,
            target_client: None,
        })))
        .await;
    assert!(matches!(set_response, Response::SetBuffer(_)));
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%paste-buffer-changed bad\\012name".to_owned()]
    );

    let delete_response = handler
        .handle(Request::DeleteBuffer(DeleteBufferRequest {
            name: Some("bad\nname".to_owned()),
        }))
        .await;
    assert!(matches!(delete_response, Response::DeleteBuffer(_)));
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%paste-buffer-deleted bad\\012name".to_owned()]
    );
}

#[tokio::test]
async fn sessions_changed_notifications_reach_control_clients_with_and_without_sessions() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    let beta = session_name("beta");
    new_session(&handler, &alpha).await;

    let mut attached_rx = register_control_client(&handler, 520, Some(alpha.clone())).await;
    let mut detached_rx = register_control_client(&handler, 530, None).await;
    let _ = drain_control_notifications(&mut attached_rx);
    let _ = drain_control_notifications(&mut detached_rx);

    new_session(&handler, &beta).await;
    let beta_window_id = window_id(&handler, &WindowTarget::new(beta.clone())).await;
    assert_eq!(
        drain_control_notifications(&mut attached_rx),
        vec![
            format!("%unlinked-window-add @{beta_window_id}"),
            "%sessions-changed".to_owned(),
        ]
    );
    assert_eq!(
        drain_control_notifications(&mut detached_rx),
        vec!["%sessions-changed".to_owned()]
    );

    let response = handler
        .handle(Request::KillSession(KillSessionRequest {
            target: beta,
            kill_all_except_target: false,
            clear_alerts: false,
            kill_group: false,
        }))
        .await;
    assert!(matches!(response, Response::KillSession(_)));
    assert_eq!(
        drain_control_notifications(&mut attached_rx),
        vec![
            "%sessions-changed".to_owned(),
            format!("%unlinked-window-close @{beta_window_id}")
        ]
    );
    assert_eq!(
        drain_control_notifications(&mut detached_rx),
        vec!["%sessions-changed".to_owned()]
    );
}

#[tokio::test]
async fn session_renamed_notifications_include_session_id_and_new_name() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    let beta = session_name("beta");
    new_session(&handler, &alpha).await;

    let mut attached_rx = register_control_client(&handler, 540, Some(alpha.clone())).await;
    let mut detached_rx = register_control_client(&handler, 550, None).await;
    let _ = drain_control_notifications(&mut attached_rx);
    let _ = drain_control_notifications(&mut detached_rx);

    let alpha_id = session_id(&handler, &alpha).await;
    let response = handler
        .handle(Request::RenameSession(RenameSessionRequest {
            target: alpha,
            new_name: beta.clone(),
        }))
        .await;
    assert!(matches!(response, Response::RenameSession(_)));

    let expected = vec![format!("%session-renamed ${alpha_id} {beta}")];
    assert_eq!(drain_control_notifications(&mut attached_rx), expected);
    assert_eq!(
        drain_control_notifications(&mut detached_rx),
        vec![format!("%session-renamed ${alpha_id} {beta}")]
    );
}

#[tokio::test]
async fn session_window_changed_notifications_are_broadcast_to_all_control_clients() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    new_session(&handler, &alpha).await;

    let target = new_window(&handler, &alpha, Some("logs")).await;
    let window_id = window_id(&handler, &target).await;
    let session_id = session_id(&handler, &alpha).await;

    let mut attached_rx = register_control_client(&handler, 560, Some(alpha.clone())).await;
    let mut detached_rx = register_control_client(&handler, 570, None).await;
    let _ = drain_control_notifications(&mut attached_rx);
    let _ = drain_control_notifications(&mut detached_rx);

    let response = handler
        .handle(Request::SelectWindow(SelectWindowRequest { target }))
        .await;
    assert!(matches!(response, Response::SelectWindow(_)));

    let expected = vec![format!(
        "%session-window-changed ${session_id} @{window_id}"
    )];
    assert_eq!(drain_control_notifications(&mut attached_rx), expected);
    assert_eq!(
        drain_control_notifications(&mut detached_rx),
        vec![format!(
            "%session-window-changed ${session_id} @{window_id}"
        )]
    );
}

#[tokio::test]
async fn detached_control_clients_skip_session_scoped_window_notifications() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    new_session(&handler, &alpha).await;

    let mut attached_rx = register_control_client(&handler, 580, Some(alpha.clone())).await;
    let mut detached_rx = register_control_client(&handler, 590, None).await;
    let _ = drain_control_notifications(&mut attached_rx);
    let _ = drain_control_notifications(&mut detached_rx);

    let target = new_window(&handler, &alpha, Some("logs")).await;
    let window_id = window_id(&handler, &target).await;

    assert_eq!(
        drain_control_notifications(&mut attached_rx),
        vec![format!("%window-add @{window_id}")]
    );
    assert!(drain_control_notifications(&mut detached_rx).is_empty());
}

#[tokio::test]
async fn detached_control_display_messages_require_a_session_but_print_still_works() {
    let handler = RequestHandler::new();
    let alpha = session_name("message-session");
    new_session(&handler, &alpha).await;
    let mut control_rx = register_control_client(&handler, 609, None).await;
    let _ = drain_control_notifications(&mut control_rx);

    for target in [None, Some(Target::Session(alpha.clone()))] {
        for message in ["", "NOTICE"] {
            let response = dispatch_as(
                &handler,
                609,
                Request::DisplayMessage(DisplayMessageRequest {
                    target: target.clone(),
                    print: false,
                    message: Some(message.to_owned()),
                    empty_target_context: false,
                }),
            )
            .await;
            assert_eq!(
                response,
                Response::DisplayMessage(rmux_proto::DisplayMessageResponse::no_output())
            );
            assert!(drain_control_notifications(&mut control_rx).is_empty());
        }
    }
    let response = dispatch_as(
        &handler,
        609,
        Request::DisplayMessage(DisplayMessageRequest {
            target: Some(Target::Session(alpha.clone())),
            print: true,
            message: Some("PRINT".to_owned()),
            empty_target_context: false,
        }),
    )
    .await;
    assert_eq!(
        response.command_output().map(|output| output.stdout()),
        Some(b"PRINT\n".as_slice())
    );
    let mut recipient_rx = register_control_client(&handler, 608, Some(alpha.clone())).await;
    let _ = drain_control_notifications(&mut recipient_rx);
    for command in [
        "display-message ''",
        "run-shell -C 'display-message \"'",
        "run-shell -C -d 0 'display-message \"'",
        "run-shell -C -d 0.001 'display-message \"'",
    ] {
        let parsed = handler.parse_control_commands(command).await.unwrap();
        let result = handler.execute_control_commands(609, parsed).await;
        assert!(result.error.is_none(), "{command}: {result:?}");
        assert!(drain_control_notifications(&mut control_rx).is_empty());
        assert_eq!(
            drain_control_notifications(&mut recipient_rx),
            ["%message "]
        );
    }
    handler.set_control_session(609, Some(alpha)).await.unwrap();
    let _ = drain_control_notifications(&mut control_rx);
    let response = dispatch_as(
        &handler,
        609,
        Request::DisplayMessage(DisplayMessageRequest {
            target: None,
            print: false,
            message: Some(String::new()),
            empty_target_context: false,
        }),
    )
    .await;
    assert!(matches!(response, Response::DisplayMessage(_)));
    assert_eq!(drain_control_notifications(&mut control_rx), ["%message "]);
}

#[tokio::test]
async fn display_message_for_control_client_uses_message_notification() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    let detached = session_name("detached");
    new_session(&handler, &alpha).await;
    new_session(&handler, &detached).await;

    let mut control_rx = register_control_client(&handler, 610, Some(alpha.clone())).await;
    let _ = drain_control_notifications(&mut control_rx);

    let response = dispatch_as(
        &handler,
        610,
        Request::DisplayMessage(DisplayMessageRequest {
            target: Some(Target::Session(alpha.clone())),
            print: false,
            message: Some(
                "hello\t#{session_name}|#{client_session}|#{client_name}|#{client_width}|#{client_height}"
                    .to_owned(),
            ),
            empty_target_context: false,
        }),
    )
    .await;

    assert_eq!(
        response,
        Response::DisplayMessage(rmux_proto::DisplayMessageResponse::no_output())
    );
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%message hello\\talpha|alpha|client-610|80|".to_owned()]
    );

    let response = dispatch_as(
        &handler,
        610,
        Request::DisplayMessage(DisplayMessageRequest {
            target: Some(Target::Session(detached.clone())),
            print: false,
            message: Some(
                "#{session_name}|#{client_session}|#{client_name}|#{client_width}|#{client_height}"
                    .to_owned(),
            ),
            empty_target_context: false,
        }),
    )
    .await;
    assert!(matches!(response, Response::DisplayMessage(_)));
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%message detached|alpha|client-610|80|".to_owned()]
    );

    let response = dispatch_as(
        &handler,
        99_610,
        Request::DisplayMessage(DisplayMessageRequest {
            target: Some(Target::Session(alpha)),
            print: false,
            message: Some("external #{client_session}|#{client_name}".to_owned()),
            empty_target_context: false,
        }),
    )
    .await;
    assert!(matches!(response, Response::DisplayMessage(_)));
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%message external alpha|client-610".to_owned()]
    );

    let response = dispatch_as(
        &handler,
        99_611,
        Request::DisplayMessageExt(Box::new(DisplayMessageExtRequest {
            target: Some(Target::Session(detached.clone())),
            print: true,
            message: Some(
                "#{session_name}|#{client_session}|#{client_name}|#{client_width}|#{client_height}"
                    .to_owned(),
            ),
            target_client: Some("610".to_owned()),
            empty_target_context: false,
            duration_ms: None,
            ignore_input: false,
        })),
    )
    .await;
    assert_eq!(
        response.command_output().map(|output| output.stdout()),
        Some(b"detached|alpha|client-610|80|\n".as_slice())
    );

    let response = dispatch_as(
        &handler,
        99_612,
        Request::DisplayMessageExt(Box::new(DisplayMessageExtRequest {
            target: Some(Target::Session(detached.clone())),
            print: false,
            message: Some("targeted #{client_session}|#{client_name}".to_owned()),
            target_client: Some("610".to_owned()),
            empty_target_context: false,
            duration_ms: None,
            ignore_input: false,
        })),
    )
    .await;
    assert!(matches!(response, Response::DisplayMessage(_)));
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%message targeted alpha|client-610".to_owned()]
    );

    let mut second_alpha_rx =
        register_control_client(&handler, 611, Some(session_name("alpha"))).await;
    let mut beta_rx = register_control_client(&handler, 612, Some(detached)).await;
    let _ = drain_control_notifications(&mut second_alpha_rx);
    let _ = drain_control_notifications(&mut beta_rx);
    let pane_id = handler
        .state
        .lock()
        .await
        .sessions
        .session(&session_name("alpha"))
        .and_then(|session| session.active_pane_id())
        .expect("alpha active pane");
    let response = handler
        .handle_display_message_for_stable_pane(
            99_613,
            pane_id,
            DisplayMessageRequest {
                target: Some(Target::Session(session_name("alpha"))),
                print: false,
                message: Some("stable #{client_session}|#{client_name}".to_owned()),
                empty_target_context: false,
            },
        )
        .await;
    assert!(matches!(response, Response::DisplayMessage(_)));
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%message stable alpha|client-611".to_owned()]
    );
    assert_eq!(
        drain_control_notifications(&mut second_alpha_rx),
        vec!["%message stable alpha|client-611".to_owned()]
    );
    assert!(drain_control_notifications(&mut beta_rx).is_empty());
}

#[tokio::test]
async fn rejected_control_display_message_is_not_added_to_show_messages() {
    let handler = RequestHandler::new();
    let alpha = session_name("full-display-message-queue");
    new_session(&handler, &alpha).await;

    let requester_pid = 620;
    let mut control_rx =
        register_control_client(&handler, requester_pid, Some(alpha.clone())).await;
    let _ = drain_control_notifications(&mut control_rx);
    for index in 0..CONTROL_SERVER_EVENT_CAPACITY {
        handler
            .send_control_notification_to(requester_pid, format!("%message queued-{index}"))
            .await;
    }
    assert_eq!(control_rx.len(), CONTROL_SERVER_EVENT_CAPACITY);

    let response = dispatch_as(
        &handler,
        99_620,
        Request::DisplayMessageExt(Box::new(DisplayMessageExtRequest {
            target: Some(Target::Session(alpha)),
            print: false,
            message: Some("must-not-be-logged".to_owned()),
            target_client: Some(requester_pid.to_string()),
            empty_target_context: false,
            duration_ms: None,
            ignore_input: false,
        })),
    )
    .await;

    assert!(matches!(response, Response::DisplayMessage(_)));
    assert!(handler.state.lock().await.message_log.is_empty());
}

#[tokio::test]
async fn rejected_session_control_message_is_not_added_to_show_messages() {
    let handler = RequestHandler::new();
    let alpha = session_name("full-session-display-queue");
    new_session(&handler, &alpha).await;

    let requester_pid = 621;
    let mut control_rx =
        register_control_client(&handler, requester_pid, Some(alpha.clone())).await;
    let _ = drain_control_notifications(&mut control_rx);
    for index in 0..CONTROL_SERVER_EVENT_CAPACITY {
        handler
            .send_control_notification_to(requester_pid, format!("%message queued-{index}"))
            .await;
    }
    let pane_id = handler
        .state
        .lock()
        .await
        .sessions
        .session(&alpha)
        .and_then(|session| session.active_pane_id())
        .expect("active pane");

    let response = handler
        .handle_display_message_for_stable_pane(
            99_621,
            pane_id,
            DisplayMessageRequest {
                target: Some(Target::Session(alpha)),
                print: false,
                message: Some("must-not-be-logged".to_owned()),
                empty_target_context: false,
            },
        )
        .await;

    assert!(matches!(response, Response::DisplayMessage(_)));
    assert!(handler.state.lock().await.message_log.is_empty());
}

#[tokio::test]
async fn display_message_orders_attached_and_control_clients_by_tmux_activity_semantics() {
    // tmux 3.7b uses registration as the control client's initial activity,
    // but commands read from control mode do not update client_activity.
    // Later accepted attached input therefore keeps the attached client ahead.
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    new_session(&handler, &alpha).await;

    let attach_pid = 620;
    let (attach_tx, mut attach_rx) = mpsc::unbounded_channel();
    handler
        .register_attach(attach_pid, alpha.clone(), attach_tx)
        .await;
    let mut control_rx = register_control_client(&handler, 621, Some(alpha.clone())).await;
    let _ = drain_control_notifications(&mut control_rx);

    let request = || {
        Request::DisplayMessage(DisplayMessageRequest {
            target: Some(Target::Session(alpha.clone())),
            print: false,
            message: Some("activity".to_owned()),
            empty_target_context: false,
        })
    };
    assert!(matches!(
        dispatch_as(&handler, 99_620, request()).await,
        Response::DisplayMessage(_)
    ));
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%message activity".to_owned()]
    );
    assert!(attach_rx.try_recv().is_err());

    let activity_sequence = handler.next_client_activity_sequence();
    assert!(handler
        .active_attach
        .lock()
        .await
        .record_client_activity(attach_pid, activity_sequence));
    assert!(matches!(
        dispatch_as(&handler, 99_621, request()).await,
        Response::DisplayMessage(_)
    ));
    assert!(drain_control_notifications(&mut control_rx).is_empty());
    assert!(matches!(
        attach_rx.recv().await,
        Some(AttachControl::Overlay(_))
    ));

    let control_id = handler
        .active_control
        .lock()
        .await
        .by_pid
        .get(&621)
        .expect("control client remains active")
        .id;
    let commands = handler
        .parse_control_commands("display-message -p control-activity")
        .await
        .expect("control command parses");
    let result = handler
        .execute_control_commands_identity(621, control_id, commands)
        .await;
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(matches!(
        dispatch_as(&handler, 99_622, request()).await,
        Response::DisplayMessage(_)
    ));
    assert!(drain_control_notifications(&mut control_rx).is_empty());
    assert!(matches!(
        attach_rx.recv().await,
        Some(AttachControl::Overlay(_))
    ));
}

#[tokio::test]
async fn startup_config_errors_are_queued_as_percent_config_error_notifications() {
    let handler = RequestHandler::new();
    handler
        .startup_config_errors
        .lock()
        .await
        .push(rmux_proto::RmuxError::Server(
            "first startup error\nsecond startup error".to_owned(),
        ));

    let mut control_rx = register_control_client(&handler, 710, None).await;

    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec![
            "%config-error first startup error".to_owned(),
            "%config-error second startup error".to_owned(),
        ]
    );
}

#[tokio::test]
async fn startup_config_errors_do_not_block_first_regular_command() {
    let handler = RequestHandler::new();
    handler
        .startup_config_errors
        .lock()
        .await
        .push(rmux_proto::RmuxError::Server(
            "startup config failed".to_owned(),
        ));

    let response = dispatch_as(
        &handler,
        711,
        Request::NewSession(NewSessionRequest {
            session_name: session_name("alpha"),
            detached: true,
            size: Some(TerminalSize { cols: 80, rows: 24 }),
            environment: None,
        }),
    )
    .await;

    crate::session_fixture::assert_new_session(&response);

    let mut control_rx = register_control_client(&handler, 711, None).await;
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec!["%config-error startup config failed".to_owned()]
    );
}

#[tokio::test]
async fn control_detach_exits_self_and_notifies_other_controls() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    new_session(&handler, &alpha).await;

    let mut self_rx = register_control_client(&handler, 810, Some(alpha.clone())).await;
    let mut other_rx = register_control_client(&handler, 820, Some(alpha)).await;
    let _ = drain_control_notifications(&mut self_rx);
    let _ = drain_control_notifications(&mut other_rx);

    let response = dispatch_as(&handler, 810, Request::DetachClient(DetachClientRequest)).await;
    assert_eq!(
        response,
        Response::DetachClient(rmux_proto::DetachClientResponse)
    );

    let self_events = collect_control_events(&mut self_rx);
    assert_eq!(self_events.len(), 1, "{self_events:?}");
    assert!(matches!(self_events[0], ControlServerEvent::Exit(None)));
    assert_eq!(
        drain_control_notifications(&mut other_rx),
        vec!["%client-detached client-810".to_owned()]
    );
}

#[tokio::test]
async fn hook_commands_emit_distinct_lifecycle_control_notifications() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    new_session(&handler, &alpha).await;

    let mut control_rx = register_control_client(&handler, 910, Some(alpha)).await;
    let _ = drain_control_notifications(&mut control_rx);

    let set_hook = handler
        .handle(Request::SetHook(SetHookRequest {
            scope: ScopeSelector::Global,
            hook: HookName::AfterShowOptions,
            command: "new-session -d -s beta".to_owned(),
            lifecycle: HookLifecycle::OneShot,
        }))
        .await;
    assert!(matches!(set_hook, Response::SetHook(_)));

    let response = handler
        .handle(Request::ShowOptions(ShowOptionsRequest {
            scope: rmux_proto::OptionScopeSelector::SessionGlobal,
            name: None,
            value_only: false,
            include_inherited: true,
            quiet: false,
            include_hooks: false,
        }))
        .await;
    assert!(matches!(response, Response::ShowOptions(_)));
    let beta_window_id = window_id(&handler, &WindowTarget::new(session_name("beta"))).await;
    assert_eq!(
        drain_control_notifications(&mut control_rx),
        vec![
            format!("%unlinked-window-add @{beta_window_id}"),
            "%sessions-changed".to_owned(),
        ]
    );

    let has_beta = handler
        .handle(Request::HasSession(rmux_proto::HasSessionRequest {
            target: session_name("beta"),
        }))
        .await;
    assert_eq!(
        has_beta,
        Response::HasSession(rmux_proto::HasSessionResponse { exists: true })
    );
}

#[tokio::test]
async fn exact_client_attached_event_follows_rename_and_name_reuse_by_session_id() {
    let handler = RequestHandler::new();
    let original = session_name("client-attached-original");
    let renamed = session_name("client-attached-renamed");
    new_session(&handler, &original).await;
    let original_id = {
        let state = handler.state.lock().await;
        state
            .sessions
            .session(&original)
            .expect("original session exists")
            .id()
    };

    let response = handler
        .handle(Request::RenameSession(RenameSessionRequest {
            target: original.clone(),
            new_name: renamed.clone(),
        }))
        .await;
    assert!(
        matches!(response, Response::RenameSession(_)),
        "{response:?}"
    );
    new_session(&handler, &original).await;

    let mut events = handler.subscribe_lifecycle_events();
    handler
        .emit_client_attached_identity(control_client_name(9_901), original, original_id)
        .await;
    let queued = events
        .recv()
        .await
        .expect("exact client-attached event queued");
    assert_eq!(queued.control_session_identity, Some(original_id));
    assert!(matches!(
        queued.event,
        LifecycleEvent::ClientAttached { session_name, .. } if session_name == renamed
    ));
}

#[tokio::test]
async fn client_session_changed_notification_follows_rename_not_reused_name() {
    let handler = RequestHandler::new();
    let original = session_name("notify-session-original");
    let renamed = session_name("notify-session-renamed");
    let observer = session_name("notify-session-observer");
    new_session(&handler, &original).await;
    new_session(&handler, &observer).await;
    let original_id = {
        let state = handler.state.lock().await;
        state
            .sessions
            .session(&original)
            .expect("session exists")
            .id()
    };
    let mut observer_rx = register_control_client(&handler, 9_903, Some(observer)).await;
    let _ = drain_control_notifications(&mut observer_rx);

    let response = handler
        .handle(Request::RenameSession(RenameSessionRequest {
            target: original.clone(),
            new_name: renamed.clone(),
        }))
        .await;
    assert!(
        matches!(response, Response::RenameSession(_)),
        "{response:?}"
    );
    new_session(&handler, &original).await;
    let _ = drain_control_notifications(&mut observer_rx);

    handler
        .emit_client_session_changed(control_client_name(9_902), original, original_id)
        .await;
    assert_eq!(
        drain_control_notifications(&mut observer_rx),
        vec![format!(
            "%client-session-changed client-9902 ${} {renamed}",
            original_id.as_u32()
        )]
    );
}

#[tokio::test]
async fn deactivated_lifecycle_dispatch_still_delivers_control_effects() {
    let handler = RequestHandler::new();
    let attached = session_name("notify-after-lifecycle-shutdown");
    let observer = session_name("notify-after-lifecycle-shutdown-observer");
    new_session(&handler, &attached).await;
    new_session(&handler, &observer).await;
    let attached_id = {
        let state = handler.state.lock().await;
        state
            .sessions
            .session(&attached)
            .expect("attached session exists")
            .id()
    };
    let queued = {
        let mut state = handler.state.lock().await;
        let mut queued = super::prepare_lifecycle_event(
            &mut state,
            &LifecycleEvent::ClientSessionChanged {
                session_name: attached.clone(),
                client_name: Some(control_client_name(9_910)),
            },
        );
        queued.control_session_identity = Some(attached_id);
        queued
    };

    let lifecycle_events = handler
        .take_lifecycle_dispatch_receiver()
        .expect("test activates the lifecycle queue once");
    handler.lifecycle_dispatch.deactivate();
    drop(lifecycle_events);
    let mut observer_rx = register_control_client(&handler, 9_911, Some(observer)).await;
    let _ = drain_control_notifications(&mut observer_rx);

    handler.emit_prepared(queued.clone()).await;

    let expected = vec![format!(
        "%client-session-changed client-9910 ${} {attached}",
        attached_id.as_u32()
    )];
    assert_eq!(drain_control_notifications(&mut observer_rx), expected);

    handler.emit_prepared_and_wait(queued).await;
    assert_eq!(drain_control_notifications(&mut observer_rx), expected);
}

#[tokio::test]
async fn hooks_disabled_client_session_changed_skips_deleted_reused_session() {
    let handler = RequestHandler::new();
    let replaced = session_name("notify-session-replaced");
    let observer = session_name("notify-session-disabled-observer");
    new_session(&handler, &replaced).await;
    new_session(&handler, &observer).await;
    let replaced_id = {
        let state = handler.state.lock().await;
        state
            .sessions
            .session(&replaced)
            .expect("session exists")
            .id()
    };
    let queued =
        prepared_client_session_changed(&handler, replaced.clone(), replaced_id, "9904").await;
    let mut observer_rx = register_control_client(&handler, 9_905, Some(observer)).await;
    let _ = drain_control_notifications(&mut observer_rx);

    let response = handler
        .handle(Request::KillSession(KillSessionRequest {
            target: replaced.clone(),
            kill_all_except_target: false,
            clear_alerts: false,
            kill_group: false,
        }))
        .await;
    assert!(matches!(response, Response::KillSession(_)), "{response:?}");
    new_session(&handler, &replaced).await;
    let _ = drain_control_notifications(&mut observer_rx);

    crate::hook_runtime::with_hook_execution(
        crate::hook_runtime::HookExecutionContext::lifecycle(
            rmux_proto::HookName::ClientSessionChanged,
        ),
        Vec::new(),
        async {
            handler.emit_prepared(queued).await;
        },
    )
    .await;
    assert!(drain_control_notifications(&mut observer_rx).is_empty());
}

#[tokio::test]
async fn control_notification_delivery_cannot_jump_to_reused_pid_registration() {
    let handler = RequestHandler::new();
    let requester_pid = 9_906;
    let (old_tx, mut old_rx) = mpsc::channel(CONTROL_SERVER_EVENT_CAPACITY);
    let old_id = handler
        .register_control_with_closing(
            requester_pid,
            ControlModeUpgrade {
                initial_command_count: 0,
                mode: ControlMode::Plain,
                terminal_context: crate::outer_terminal::OuterTerminalContext::default(),
            },
            old_tx,
            Arc::new(AtomicBool::new(false)),
        )
        .await;
    let queued = {
        let mut state = handler.state.lock().await;
        super::prepare_lifecycle_event(
            &mut state,
            &LifecycleEvent::PasteBufferChanged {
                buffer_name: "recipient-aba".to_owned(),
            },
        )
    };
    let pause = handler.install_control_notification_delivery_pause();
    let dispatch_handler = handler.clone();
    let dispatch = tokio::spawn(async move {
        dispatch_handler
            .dispatch_control_notifications(&queued)
            .await;
    });
    pause.reached.notified().await;

    let replacement_handler = handler.clone();
    let replacement = tokio::spawn(async move {
        let (event_tx, event_rx) = mpsc::channel(CONTROL_SERVER_EVENT_CAPACITY);
        let control_id = replacement_handler
            .register_control_with_closing(
                requester_pid,
                ControlModeUpgrade {
                    initial_command_count: 0,
                    mode: ControlMode::Plain,
                    terminal_context: crate::outer_terminal::OuterTerminalContext::default(),
                },
                event_tx,
                Arc::new(AtomicBool::new(false)),
            )
            .await;
        (control_id, event_rx)
    });
    tokio::task::yield_now().await;
    assert!(
        !replacement.is_finished(),
        "replacement registration waits for the identity-locked delivery"
    );

    pause.release.notify_one();
    dispatch.await.expect("notification dispatch completes");
    let (replacement_id, mut replacement_rx) = replacement
        .await
        .expect("replacement registration completes");
    assert_ne!(replacement_id, old_id);
    assert!(collect_control_events(&mut old_rx).iter().any(|event| {
        matches!(
            event,
            ControlServerEvent::Notification(line)
                if line == "%paste-buffer-changed recipient-aba"
        )
    }));
    assert!(drain_control_notifications(&mut replacement_rx).is_empty());
}

#[tokio::test]
async fn a_pane_process_exit_notifies_control_clients_with_pane_exited() {
    let handler = RequestHandler::new();
    let session = session_name("pane-exited-control");
    new_session(&handler, &session).await;
    let split = handler
        .handle(Request::SplitWindow(SplitWindowRequest {
            target: SplitWindowTarget::Session(session.clone()),
            direction: SplitDirection::Vertical,
            before: false,
            environment: None,
        }))
        .await;
    let Response::SplitWindow(split) = split else {
        panic!("split-window failed: {split:?}");
    };
    let mut rx = register_control_client(&handler, 71_005, Some(session.clone())).await;
    handler
        .active_control
        .lock()
        .await
        .by_pid
        .get_mut(&71_005)
        .unwrap()
        .flags
        .apply_flag_string("pane-exited");
    let _ = drain_control_notifications(&mut rx);

    let pane_id = {
        let state = handler.state.lock().await;
        state
            .sessions
            .session(&session)
            .and_then(|session| session.window_at(0))
            .and_then(|window| window.pane(split.pane.pane_index()))
            .map(|pane| pane.id())
            .expect("split pane exists")
    };
    let generation = {
        let mut state = handler.state.lock().await;
        state
            .mark_pane_dead_for_test(
                &split.pane,
                crate::pane_terminals::PaneExitMetadata {
                    status: Some(37),
                    signal: None,
                    time: None,
                },
            )
            .expect("mark pane dead");
        state.pane_output_generation_for_target(&split.pane, pane_id)
    };
    handler
        .handle_pane_exit_event(crate::pane_io::PaneExitEvent::eof_published(
            session.clone(),
            pane_id,
            Some(generation),
        ))
        .await;

    let lines = drain_control_notifications(&mut rx);
    assert_eq!(
        lines
            .into_iter()
            .filter(|line| line.starts_with("%pane-exited "))
            .collect::<Vec<_>>(),
        [format!("%pane-exited %{} 37 -", pane_id.as_u32())],
    );
}

mod pane_exited_contract {
    use super::*;
    use rmux_proto::{PaneTarget, SplitDirection, SplitWindowRequest, SplitWindowTarget};

    fn exit_event(session: &SessionName) -> LifecycleEvent {
        LifecycleEvent::PaneExited {
            target: PaneTarget::with_window(session.clone(), 0, 0),
            pane_id: Some(42),
            window_id: Some(0),
            window_name: None,
        }
    }

    async fn emit_contract(
        handler: &RequestHandler,
        event: &LifecycleEvent,
        status: Option<i32>,
        signal: Option<i32>,
    ) {
        let mut queued = {
            let mut state = handler.state.lock().await;
            crate::handler::prepare_lifecycle_event(&mut state, event)
        };
        if matches!(event, LifecycleEvent::PaneExited { .. }) {
            queued.control_pane_exit = Some(crate::pane_terminals::PaneExitMetadata {
                status,
                signal,
                time: None,
            });
        }
        handler.dispatch_control_notifications(&queued).await;
    }

    async fn flags(handler: &RequestHandler, pid: u32, value: &str) {
        handler
            .active_control
            .lock()
            .await
            .by_pid
            .get_mut(&pid)
            .unwrap()
            .flags
            .apply_flag_string(value);
    }

    fn parse_exit(line: &str) -> (u32, Option<i32>, Option<i32>) {
        let fields: Vec<_> = line.split(' ').collect();
        assert_eq!(fields.len(), 4, "fixed status and signal positions: {line}");
        assert_eq!(fields[0], "%pane-exited");
        let value = |s: &str| {
            if s == "-" {
                None
            } else {
                Some(s.parse::<i32>().unwrap())
            }
        };
        (
            fields[1].strip_prefix('%').unwrap().parse().unwrap(),
            value(fields[2]),
            value(fields[3]),
        )
    }

    #[tokio::test]
    async fn pane_exited_contract_default_and_inverse_subscriptions_do_not_leak() {
        let handler = RequestHandler::new();
        let session = session_name("pane-exit-contract-flags");
        new_session(&handler, &session).await;
        let mut a = register_control_client(&handler, 72_001, Some(session.clone())).await;
        let mut b = register_control_client(&handler, 72_002, None).await;
        drain_control_notifications(&mut a);
        drain_control_notifications(&mut b);
        let event = exit_event(&session);
        for (fa, fb, ea, eb) in [
            ("", "", false, false),
            ("", "pane-exited", false, true),
            ("pane-exited", "!pane-exited", true, false),
            ("!pane-exited", "pane-exited", false, true),
            ("pane-exited", "pane-exited", true, true),
            ("!pane-exited", "!pane-exited", false, false),
        ] {
            flags(&handler, 72_001, fa).await;
            flags(&handler, 72_002, fb).await;
            emit_contract(&handler, &event, Some(7), None).await;
            for (rx, enabled) in [(&mut a, ea), (&mut b, eb)] {
                assert_eq!(
                    drain_control_notifications(rx),
                    if enabled {
                        vec!["%pane-exited %42 7 -"]
                    } else {
                        vec![]
                    }
                );
            }
            emit_contract(
                &handler,
                &LifecycleEvent::PasteBufferChanged {
                    buffer_name: "neighbor".into(),
                },
                None,
                None,
            )
            .await;
            assert_eq!(
                drain_control_notifications(&mut a),
                ["%paste-buffer-changed neighbor"]
            );
            assert_eq!(
                drain_control_notifications(&mut b),
                ["%paste-buffer-changed neighbor"]
            );
        }
    }

    #[tokio::test]
    async fn pane_exited_contract_status_signal_round_trip_has_fixed_positions() {
        let handler = RequestHandler::new();
        let session = session_name("pane-exit-contract-grammar");
        new_session(&handler, &session).await;
        let mut rx = register_control_client(&handler, 72_003, Some(session.clone())).await;
        flags(&handler, 72_003, "pane-exited").await;
        drain_control_notifications(&mut rx);
        for (status, signal, suffix) in [
            (None, None, "- -"),
            (Some(7), None, "7 -"),
            (Some(15), None, "15 -"),
            (None, Some(15), "- 15"),
            (Some(7), Some(15), "7 15"),
        ] {
            emit_contract(&handler, &exit_event(&session), status, signal).await;
            let lines = drain_control_notifications(&mut rx);
            assert_eq!(lines, [format!("%pane-exited %42 {suffix}")]);
            assert_eq!(parse_exit(&lines[0]), (42, status, signal));
        }
        let mut missing_id = exit_event(&session);
        if let LifecycleEvent::PaneExited { pane_id, .. } = &mut missing_id {
            *pane_id = None;
        }
        emit_contract(&handler, &missing_id, Some(7), None).await;
        assert!(drain_control_notifications(&mut rx).is_empty());
        emit_contract(
            &handler,
            &LifecycleEvent::PaneDied {
                target: PaneTarget::with_window(session, 0, 0),
                pane_id: Some(42),
                window_id: Some(0),
                window_name: None,
            },
            None,
            None,
        )
        .await;
        assert!(drain_control_notifications(&mut rx).is_empty());
    }

    #[tokio::test]
    async fn pane_exited_contract_reregistration_with_same_pid_resets_consent() {
        let handler = RequestHandler::new();
        let session = session_name("pane-exit-contract-reconnect");
        new_session(&handler, &session).await;
        let mut old = register_control_client(&handler, 72_004, Some(session.clone())).await;
        flags(&handler, 72_004, "pane-exited").await;
        emit_contract(&handler, &exit_event(&session), Some(7), None).await;
        assert_eq!(
            drain_control_notifications(&mut old),
            ["%pane-exited %42 7 -"]
        );
        let mut replacement =
            register_control_client(&handler, 72_004, Some(session.clone())).await;
        drain_control_notifications(&mut replacement);
        emit_contract(&handler, &exit_event(&session), None, Some(15)).await;
        let old_events = collect_control_events(&mut old);
        assert_eq!(old_events.len(), 1, "the replaced connection only closes");
        assert!(matches!(old_events[0], ControlServerEvent::Exit(None)));
        assert!(drain_control_notifications(&mut replacement).is_empty());
        flags(&handler, 72_004, "pane-exited").await;
        emit_contract(&handler, &exit_event(&session), None, Some(15)).await;
        assert_eq!(
            drain_control_notifications(&mut replacement),
            ["%pane-exited %42 - 15"]
        );
    }

    #[tokio::test]
    async fn pane_exited_contract_duplicate_eof_and_stale_generation_emit_once() {
        let handler = RequestHandler::new();
        let session = session_name("pane-exit-contract-eof");
        new_session(&handler, &session).await;
        let Response::SplitWindow(split) = handler
            .handle(Request::SplitWindow(SplitWindowRequest {
                target: SplitWindowTarget::Session(session.clone()),
                direction: SplitDirection::Vertical,
                before: false,
                environment: None,
            }))
            .await
        else {
            panic!("split failed");
        };
        let (pane_id, generation) = {
            let mut state = handler.state.lock().await;
            let pane_id = state
                .sessions
                .session(&session)
                .unwrap()
                .window_at(0)
                .unwrap()
                .pane(split.pane.pane_index())
                .unwrap()
                .id();
            state
                .mark_pane_dead_without_exit_details(&split.pane)
                .unwrap();
            (
                pane_id,
                state.pane_output_generation_for_target(&split.pane, pane_id),
            )
        };
        let mut rx = register_control_client(&handler, 72_005, Some(session.clone())).await;
        flags(&handler, 72_005, "pane-exited").await;
        drain_control_notifications(&mut rx);
        handler
            .handle_pane_exit_event(crate::pane_io::PaneExitEvent::eof_published(
                session.clone(),
                pane_id,
                Some(generation.wrapping_add(1)),
            ))
            .await;
        assert!(drain_control_notifications(&mut rx).is_empty());
        for _ in 0..2 {
            handler
                .handle_pane_exit_event(crate::pane_io::PaneExitEvent::eof_published(
                    session.clone(),
                    pane_id,
                    Some(generation),
                ))
                .await;
        }
        let lines = drain_control_notifications(&mut rx);
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.starts_with("%pane-exited "))
                .cloned()
                .collect::<Vec<_>>(),
            [format!("%pane-exited %{} - -", pane_id.as_u32())]
        );
    }

    #[test]
    fn pane_exited_contract_flag_is_control_only_and_defaults_off() {
        assert!(!crate::control::ControlClientFlags::default().pane_exited);
        for token in ["pane-exited", "!pane-exited"] {
            let flags = vec![token.to_owned()];
            assert!(crate::handler::parse_client_flags(Some(&flags), false).is_err());
        }
        let mut flags = crate::control::ControlClientFlags::default();
        flags.apply_flag_string("pane-exited,no-output");
        assert!(flags.pane_exited && flags.no_output);
        flags.apply_flag_string("!pane-exited");
        assert!(!flags.pane_exited && flags.no_output);
        flags.apply_flag_string("pane-exited,!pane-exited");
        assert!(!flags.pane_exited && flags.no_output);
        flags.apply_flag_string("!pane-exited,pane-exited");
        assert!(flags.pane_exited && flags.no_output);
    }
}
