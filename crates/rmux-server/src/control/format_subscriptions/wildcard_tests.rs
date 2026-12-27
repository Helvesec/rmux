use super::*;
use crate::handler::RequestHandler;
use rmux_proto::{NewSessionRequest, Request, Response, SessionName};

#[tokio::test]
async fn wildcard_targets_keep_independent_values_and_session_scope() {
    let handler = RequestHandler::new();
    let alpha = SessionName::new("alpha").unwrap();
    let beta = SessionName::new("beta").unwrap();
    for name in [&alpha, &beta] {
        crate::session_fixture::assert_new_session(
            &handler
                .handle(Request::NewSession(NewSessionRequest {
                    session_name: name.clone(),
                    detached: true,
                    size: None,
                    environment: None,
                }))
                .await,
        );
    }
    let mut subscriptions = ControlFormatSubscriptions::default();
    subscriptions
        .apply_definitions(vec!["panes:%*:same".into(), "windows:@*:same".into()])
        .expect("subscriptions apply");
    let first = handler
        .changed_control_format_subscription_notifications(Some(&alpha), &mut subscriptions)
        .await
        .expect("initial alpha changes evaluate")
        .into_lines();
    assert_eq!(
        first,
        [
            "%subscription-changed panes $0 @0 0 %0 : same",
            "%subscription-changed windows $0 @0 0 - : same",
        ]
    );
    assert!(handler
        .changed_control_format_subscription_notifications(Some(&alpha), &mut subscriptions)
        .await
        .expect("repeat alpha evaluates")
        .into_lines()
        .is_empty());
    assert_eq!(
        handler
            .changed_control_format_subscription_notifications(Some(&beta), &mut subscriptions)
            .await
            .expect("initial beta changes evaluate")
            .into_lines(),
        [
            "%subscription-changed panes $1 @1 0 %1 : same",
            "%subscription-changed windows $1 @1 0 - : same",
        ]
    );
    assert!(handler
        .changed_control_format_subscription_notifications(Some(&alpha), &mut subscriptions)
        .await
        .expect("return alpha evaluates")
        .into_lines()
        .is_empty());
    subscriptions
        .apply_definitions(vec!["panes:%*:same".into(), "windows".into()])
        .expect("replacement/removal applies");
    assert_eq!(
        handler
            .changed_control_format_subscription_notifications(Some(&alpha), &mut subscriptions)
            .await
            .expect("replacement evaluates")
            .into_lines(),
        [first[0].clone()]
    );
}

#[tokio::test]
async fn wildcard_changes_only_changed_targets_and_prunes_deleted_targets() {
    use rmux_proto::{KillWindowRequest, NewWindowRequest, RenameWindowRequest, WindowTarget};
    let handler = RequestHandler::new();
    let name = SessionName::new("multiple").unwrap();
    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: name.clone(),
                detached: true,
                size: None,
                environment: None,
            }))
            .await,
    );
    assert!(matches!(
        handler
            .handle(Request::RenameWindow(RenameWindowRequest {
                target: WindowTarget::new(name.clone()),
                name: "same".into(),
            }))
            .await,
        Response::RenameWindow(_)
    ));
    assert!(matches!(
        handler
            .handle(Request::SplitWindow(rmux_proto::SplitWindowRequest {
                target: rmux_proto::SplitWindowTarget::Session(name.clone()),
                direction: rmux_proto::SplitDirection::Vertical,
                before: false,
                environment: None,
            }))
            .await,
        Response::SplitWindow(_)
    ));
    let response = handler
        .handle(Request::NewWindow(Box::new(NewWindowRequest {
            target: name.clone(),
            name: Some("same".into()),
            detached: true,
            start_directory: None,
            environment: None,
            command: None,
            process_command: None,
            target_window_index: None,
            insert_at_target: false,
        })))
        .await;
    let Response::NewWindow(created) = response else {
        panic!("{response:?}")
    };
    let mut subscriptions = ControlFormatSubscriptions::default();
    subscriptions
        .apply_definitions(vec![
            "panes:%*:#{window_name}:#{pane_id}".into(),
            "windows:@*:#{window_name}".into(),
        ])
        .expect("subscriptions apply");
    let initial = handler
        .changed_control_format_subscription_notifications(Some(&name), &mut subscriptions)
        .await
        .expect("initial changes evaluate")
        .into_lines();
    assert_eq!(
        initial,
        [
            "%subscription-changed panes $0 @0 0 %0 : same:%0",
            "%subscription-changed panes $0 @0 0 %1 : same:%1",
            "%subscription-changed panes $0 @1 1 %2 : same:%2",
            "%subscription-changed windows $0 @0 0 - : same",
            "%subscription-changed windows $0 @1 1 - : same",
        ]
    );
    assert!(handler
        .changed_control_format_subscription_notifications(Some(&name), &mut subscriptions)
        .await
        .expect("unchanged refresh evaluates")
        .into_lines()
        .is_empty());
    assert!(matches!(
        handler
            .handle(Request::RenameWindow(RenameWindowRequest {
                target: created.target.clone(),
                name: "changed".into(),
            }))
            .await,
        Response::RenameWindow(_)
    ));
    assert_eq!(
        handler
            .changed_control_format_subscription_notifications(Some(&name), &mut subscriptions)
            .await
            .expect("changed window evaluates")
            .into_lines(),
        [
            "%subscription-changed panes $0 @1 1 %2 : changed:%2",
            "%subscription-changed windows $0 @1 1 - : changed",
        ]
    );
    assert!(matches!(
        handler
            .handle(Request::KillWindow(KillWindowRequest {
                target: created.target,
                kill_all_others: false,
            }))
            .await,
        Response::KillWindow(_)
    ));
    // Pruning also runs when the client has no current session.
    assert!(handler
        .changed_control_format_subscription_notifications(None, &mut subscriptions)
        .await
        .expect("unattached prune evaluates")
        .into_lines()
        .is_empty());
    for entry in &subscriptions.entries {
        assert_eq!(
            entry.target_values.len(),
            if entry.name == "panes" { 2 } else { 1 }
        );
    }
    assert!(handler
        .changed_control_format_subscription_notifications(Some(&name), &mut subscriptions)
        .await
        .expect("post-prune refresh evaluates")
        .into_lines()
        .is_empty());
}

#[tokio::test]
async fn retained_values_are_bounded_without_storing_overflow_baseline() {
    let handler = RequestHandler::new();
    let name = SessionName::new("retained-bound").unwrap();
    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: name.clone(),
                detached: true,
                size: None,
                environment: None,
            }))
            .await,
    );
    let limits = ControlFormatLimits {
        max_definition_batch: 4,
        max_definition_batch_bytes: 128,
        max_subscriptions: 4,
        max_registry_bytes: 128,
        max_retained_value_bytes: 3,
        max_target_cache_entries: 4,
        max_notification_batch: 4,
        max_notification_bytes: 1024,
    };
    let mut subscriptions = ControlFormatSubscriptions::with_limits(limits);
    subscriptions
        .apply_definitions(vec!["value::123".into()])
        .expect("small retained value definition applies");
    assert_eq!(
        handler
            .changed_control_format_subscription_notifications(Some(&name), &mut subscriptions)
            .await
            .expect("exact retained value fits")
            .into_lines(),
        ["%subscription-changed value $0 - - - : 123"]
    );

    subscriptions
        .apply_definitions(vec!["value::1234".into()])
        .expect("replacement definition still fits registry");
    let err = handler
        .changed_control_format_subscription_notifications(Some(&name), &mut subscriptions)
        .await
        .expect_err("oversized retained value must fail deterministically");
    assert_eq!(
        err.message(),
        "control format subscription retained values exceeds 3 encoded bytes"
    );
    assert!(subscriptions.entries[0].last_value.is_none());
}

#[test]
fn wildcard_target_cache_is_bounded_without_storing_overflow_target() {
    use crate::session_fixture::SessionSetupExt as _;

    // Cache capacity depends on live model targets, not a child shell's lifetime.
    let mut state = HandlerState::default();
    let name = SessionName::new("target-cache-bound").unwrap();
    state
        .sessions
        .create_session(
            name.clone(),
            rmux_proto::TerminalSize { cols: 80, rows: 24 },
        )
        .expect("model session exists without a process");
    state
        .sessions
        .session_setup(&name)
        .unwrap()
        .split_active_pane()
        .expect("second model pane exists without a process");
    assert_eq!(
        state
            .sessions
            .session(&name)
            .unwrap()
            .window()
            .panes()
            .len(),
        2
    );
    let limits = ControlFormatLimits {
        max_definition_batch: 4,
        max_definition_batch_bytes: 128,
        max_subscriptions: 4,
        max_registry_bytes: 128,
        max_retained_value_bytes: 1024,
        max_target_cache_entries: 1,
        max_notification_batch: 4,
        max_notification_bytes: 1024,
    };
    let mut subscriptions = ControlFormatSubscriptions::with_limits(limits);
    subscriptions
        .apply_definitions(vec!["panes:%*:#{pane_id}".into()])
        .expect("wildcard definition applies");

    let subscriber = Default::default();
    let context = Some(SubscriptionContext {
        session: state.sessions.session(&name).unwrap(),
        subscriber: &subscriber,
        clients: &[],
    });

    // Retrying must still fail: overflow must never become a hidden baseline.
    for _ in 0..2 {
        let err = subscriptions
            .changed_notifications(&state, context)
            .expect_err("second pane must exceed target cache");
        assert_eq!(
            err.message(),
            "control format subscription target cache exceeds 1 entries"
        );
        assert_eq!(
            subscriptions.entries[0].target_values.len(),
            1,
            "overflowing target must not be inserted as a hidden baseline"
        );
    }

    // Once admitted, only the previously rejected target needs a first value.
    subscriptions.limits.max_target_cache_entries = 2;
    assert_eq!(
        subscriptions
            .changed_notifications(&state, context)
            .expect("both targets now fit")
            .into_lines(),
        ["%subscription-changed panes $0 @0 0 %1 : %1"]
    );
    assert_eq!(subscriptions.entries[0].target_values.len(), 2);
    assert!(subscriptions
        .changed_notifications(&state, context)
        .expect("unchanged targets evaluate")
        .into_lines()
        .is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn wildcard_targets_follow_native_split_exit() {
    use rmux_proto::{PaneTarget, ProcessCommand, SendKeysRequest, SplitWindowExtRequest};
    use tokio::time::{sleep, timeout, Duration};

    let handler = RequestHandler::new();
    let name = SessionName::new("wildcard-split-exit").unwrap();
    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: name.clone(),
                detached: true,
                size: None,
                environment: None,
            }))
            .await,
    );
    // Wait for input instead of racing an interactive shell's startup or exit.
    let response = handler
        .handle(Request::SplitWindowExt(Box::new(SplitWindowExtRequest {
            target: rmux_proto::SplitWindowTarget::Session(name.clone()),
            direction: rmux_proto::SplitDirection::Vertical,
            before: false,
            environment: None,
            command: None,
            process_command: Some(ProcessCommand::Argv(vec![
                "/bin/sh".into(),
                "-c".into(),
                "read -r release".into(),
            ])),
            start_directory: None,
            keep_alive_on_exit: Some(false),
            detached: true,
            size: None,
            preserve_zoom: false,
            full_size: false,
            stdin_payload: None,
        })))
        .await;
    assert!(matches!(response, Response::SplitWindow(_)), "{response:?}");
    let mut subscriptions = ControlFormatSubscriptions::default();
    subscriptions
        .apply_definitions(vec!["panes:%*:#{pane_id}".into()])
        .unwrap();
    assert_eq!(
        handler
            .changed_control_format_subscription_notifications(Some(&name), &mut subscriptions)
            .await
            .unwrap()
            .into_lines(),
        [
            "%subscription-changed panes $0 @0 0 %0 : %0",
            "%subscription-changed panes $0 @0 0 %1 : %1",
        ]
    );
    let response = handler
        .handle(Request::SendKeys(SendKeysRequest {
            target: PaneTarget::with_window(name.clone(), 0, 1),
            keys: vec!["Enter".into()],
        }))
        .await;
    assert!(matches!(response, Response::SendKeys(_)), "{response:?}");
    timeout(Duration::from_secs(5), async {
        loop {
            assert!(handler
                .changed_control_format_subscription_notifications(Some(&name), &mut subscriptions)
                .await
                .unwrap()
                .into_lines()
                .is_empty());
            if subscriptions.entries[0].target_values.len() == 1 {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("native shell exit removes the split target and prunes its baseline");
    // A fresh registry proves that %0, rather than the exiting %1, survived.
    subscriptions
        .apply_definitions(vec!["panes:%*:#{pane_id}".into()])
        .unwrap();
    assert_eq!(
        handler
            .changed_control_format_subscription_notifications(Some(&name), &mut subscriptions)
            .await
            .unwrap()
            .into_lines(),
        ["%subscription-changed panes $0 @0 0 %0 : %0"]
    );
}
