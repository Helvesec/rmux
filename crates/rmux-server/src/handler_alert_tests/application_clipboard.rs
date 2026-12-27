use super::*;

async fn fixture(name: &str) -> (RequestHandler, SessionName, PaneId) {
    let handler = RequestHandler::new();
    // Set before pane creation: this is the emitting session's captured context.
    let response = handler
        .handle(Request::SetEnvironment(Box::new(
            rmux_proto::SetEnvironmentRequest {
                scope: ScopeSelector::Global,
                name: "DISPLAY".to_owned(),
                value: ":osc-controlled".to_owned(),
                mode: None,
                hidden: false,
                format: false,
            },
        )))
        .await;
    assert!(
        matches!(response, Response::SetEnvironment(_)),
        "{response:?}"
    );
    let session = create_quiet_session(&handler, name).await;
    let pane = handler
        .state
        .lock()
        .await
        .sessions
        .session(&session)
        .unwrap()
        .active_pane_id()
        .unwrap();
    (handler, session, pane)
}

#[tokio::test]
async fn admitted_osc52_writes_to_local_clipboard_once_by_default() {
    let (handler, session, _pane) = fixture("osc52-local").await;
    let mut first = register_clipboard_attach(&handler, 1301, &session).await;
    let mut second = register_clipboard_attach(&handler, 1302, &session).await;
    drain_attach_controls_until_idle(&mut first).await;
    drain_attach_controls_until_idle(&mut second).await;
    feed(&handler, &session, 0, b"\x1b]52;c;QQ==\x07").await;
    wait_for_buffer(&handler, "buffer0", "A").await;
    let writes = handler.application_clipboard.writes.lock().unwrap();
    assert_eq!(
        writes.len(),
        1,
        "admitted OSC52 must also write locally exactly once"
    );
    assert_eq!(writes[0].1, "A");
    // The active pane continues to relay through its output stream.
    assert!(drain_clipboard_writes(&mut first).is_empty());
    assert!(drain_clipboard_writes(&mut second).is_empty());
}

async fn feed(handler: &RequestHandler, session: &SessionName, index: u32, bytes: &[u8]) {
    let (pane, transcript, output) = {
        let state = handler.state.lock().await;
        let target = PaneTarget::with_window(session.clone(), 0, index);
        let pane = state
            .sessions
            .session(session)
            .unwrap()
            .window_at(0)
            .unwrap()
            .pane(index)
            .unwrap()
            .id();
        (
            pane,
            state.transcript_handle(&target).unwrap(),
            state.pane_output_for_target(session, 0, index).unwrap(),
        )
    };
    for event in crate::pane_io::publish_pane_bytes_capturing_alerts(
        session,
        pane,
        &transcript,
        &output,
        bytes.to_vec(),
    ) {
        handler.handle_pane_alert_event(event).await;
    }
}

#[tokio::test]
async fn inactive_local_once_and_terminal_relay_to_each_client() {
    let (handler, session, _) = fixture("osc52-inactive").await;
    split_quiet_window(&handler, &session).await;
    let mut first = register_clipboard_attach(&handler, 1303, &session).await;
    let mut second = register_clipboard_attach(&handler, 1304, &session).await;
    drain_attach_controls_until_idle(&mut first).await;
    drain_attach_controls_until_idle(&mut second).await;
    feed(&handler, &session, 0, b"\x1b]52;c;w6k=\x1b\\").await;
    assert_eq!(
        handler.application_clipboard.writes.lock().unwrap().len(),
        1
    );
    assert_eq!(
        handler.application_clipboard.writes.lock().unwrap()[0].1,
        "é"
    );
    for rx in [&mut first, &mut second] {
        assert_eq!(
            drain_clipboard_writes(rx),
            vec![b"\x1b]52;;w6k=\x07".to_vec()]
        );
    }
}

#[tokio::test]
async fn off_keeps_buffer_and_relay_but_external_and_off_admit_nothing() {
    for (mode, local) in [("on", "off"), ("external", "auto"), ("off", "auto")] {
        let (handler, session, _) = fixture(&format!("osc52-gate-{mode}")).await;
        split_quiet_window(&handler, &session).await;
        set_server_option_by_name(&handler, "set-clipboard", mode).await;
        set_server_option_by_name(&handler, "application-clipboard", local).await;
        let mut rx = register_clipboard_attach(&handler, 1305, &session).await;
        drain_attach_controls_until_idle(&mut rx).await;
        feed(&handler, &session, 0, b"\x1b]52;c;QQ==\x07").await;
        assert!(handler
            .application_clipboard
            .writes
            .lock()
            .unwrap()
            .is_empty());
        assert_eq!(
            handler
                .state
                .lock()
                .await
                .buffers
                .show(Some("buffer0"))
                .is_ok(),
            mode == "on"
        );
        assert_eq!(!drain_clipboard_writes(&mut rx).is_empty(), mode == "on");
    }
}

#[tokio::test]
async fn parser_queries_invalid_base64_and_non_utf8_never_write_locally() {
    let (handler, session, _) = fixture("osc52-invalid").await;
    for bytes in [
        b"\x1b]52;c;?\x07".as_slice(),
        b"\x1b]52;c;!!!\x07",
        b"\x1b]52;c;\x07",
        b"\x1b]52;c;/w==\x07",
    ] {
        feed(&handler, &session, 0, bytes).await;
    }
    assert!(handler
        .application_clipboard
        .writes
        .lock()
        .unwrap()
        .is_empty());
    // Existing byte-oriented buffer semantics are retained for non-UTF8.
    assert_eq!(
        handler
            .state
            .lock()
            .await
            .buffers
            .show(Some("buffer0"))
            .unwrap()
            .1,
        &[255]
    );
}

#[tokio::test]
async fn detached_copies_keep_emitting_session_context() {
    let (handler, session, _) = fixture("osc52-context").await;
    // An environment update from a later client must not select its display.
    let response = handler
        .handle(Request::SetEnvironment(Box::new(
            rmux_proto::SetEnvironmentRequest {
                scope: ScopeSelector::Global,
                name: "DISPLAY".to_owned(),
                value: ":other-client".to_owned(),
                mode: None,
                hidden: false,
                format: false,
            },
        )))
        .await;
    assert!(matches!(response, Response::SetEnvironment(_)));
    feed(&handler, &session, 0, b"\x1b]52;c;QQ==\x07").await;
    let writes = handler.application_clipboard.writes.lock().unwrap();
    assert_eq!(writes.len(), 1);
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let command = writes[0].0.last().unwrap().command();
        assert!(command.get_envs().any(|(key, value)| key == "DISPLAY"
            && value == Some(std::ffi::OsStr::new(":osc-controlled"))));
    }
}

#[tokio::test]
async fn options_follow_product_defaults_and_validate_local_mode() {
    let handler = RequestHandler::new();
    let state = handler.state.lock().await;
    assert_eq!(
        state.options.resolve(None, OptionName::SetClipboard),
        Some("on")
    );
    assert_eq!(
        state.options.resolve(None, OptionName::CopyCommand),
        Some("")
    );
    assert_eq!(
        state
            .options
            .resolve_name(None, "application-clipboard")
            .as_deref(),
        Some("auto")
    );
    drop(state);
    let response = handler
        .handle(Request::SetOptionByName(Box::new(SetOptionByNameRequest {
            scope: rmux_proto::OptionScopeSelector::ServerGlobal,
            name: "application-clipboard".to_owned(),
            value: Some("on".to_owned()),
            mode: SetOptionMode::Replace,
            unset: false,
            only_if_unset: false,
            unset_pane_overrides: false,
            format: false,
            format_target: None,
        })))
        .await;
    assert!(matches!(response, Response::Error(_)), "{response:?}");
}

#[cfg(all(unix, not(target_os = "macos")))]
#[tokio::test]
async fn failed_backend_preserves_buffer_and_terminal_relay() {
    let (handler, session, _) = fixture("osc52-failure").await;
    split_quiet_window(&handler, &session).await;
    handler
        .application_clipboard
        .native
        .store(true, Ordering::Relaxed);
    let mut rx = register_clipboard_attach(&handler, 1306, &session).await;
    drain_attach_controls_until_idle(&mut rx).await;
    // The controlled DISPLAY is unreachable; no real clipboard is addressed.
    feed(&handler, &session, 0, b"\x1b]52;c;QQ==\x07").await;
    wait_for_buffer(&handler, "buffer0", "A").await;
    assert_eq!(
        drain_clipboard_writes(&mut rx),
        vec![b"\x1b]52;;QQ==\x07".to_vec()]
    );
}

#[cfg(all(unix, not(target_os = "macos")))]
#[tokio::test]
async fn no_backend_preserves_admitted_buffer() {
    let handler = RequestHandler::new();
    // An explicit client environment avoids inheriting the daemon's display.
    let response = handler
        .handle(Request::NewSessionExt(Box::new(NewSessionExtRequest {
            session_name: Some(session_name("osc52-no-display")),
            working_directory: None,
            detached: true,
            size: Some(TerminalSize { cols: 80, rows: 24 }),
            environment: None,
            group_target: None,
            attach_if_exists: false,
            detach_other_clients: false,
            kill_other_clients: false,
            flags: None,
            window_name: None,
            print_session_info: false,
            print_format: None,
            command: Some(quiet_alert_command()),
            process_command: None,
            client_environment: Some(vec!["PATH=/usr/bin:/bin".to_owned()]),
            skip_environment_update: false,
        })))
        .await;
    crate::session_fixture::assert_new_session(&response);
    let session = session_name("osc52-no-display");
    handler
        .wait_for_pane_startup_to_finish_for_test(&PaneTarget::new(session.clone(), 0))
        .await;
    set_server_option_by_name(&handler, "set-clipboard", "on").await;
    feed(&handler, &session, 0, b"\x1b]52;c;QQ==\x07").await;
    wait_for_buffer(&handler, "buffer0", "A").await;
    assert!(handler
        .application_clipboard
        .writes
        .lock()
        .unwrap()
        .is_empty());
}

#[cfg(all(unix, not(target_os = "macos")))]
#[tokio::test]
#[ignore = "requires a run-owned isolated Xvfb or Weston supplied by the native harness"]
async fn isolated_native_clipboard_backend() {
    assert_eq!(std::env::var("OSC52_TEST_ISOLATED").as_deref(), Ok("owned"));
    let handler = RequestHandler::new();
    let kind = std::env::var("OSC52_TEST_KIND").unwrap();
    let mut context =
        std::collections::HashMap::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);
    for key in ["DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR"] {
        if let Ok(value) = std::env::var(format!("OSC52_TEST_{key}")) {
            context.insert(key.to_owned(), value);
        }
    }
    let session = session_name("osc52-native");
    let response = handler
        .handle(Request::NewSessionExt(Box::new(NewSessionExtRequest {
            session_name: Some(session.clone()),
            working_directory: None,
            detached: true,
            size: Some(TerminalSize { cols: 80, rows: 24 }),
            environment: None,
            group_target: None,
            attach_if_exists: false,
            detach_other_clients: false,
            kill_other_clients: false,
            flags: None,
            window_name: None,
            print_session_info: false,
            print_format: None,
            command: Some(quiet_alert_command()),
            process_command: None,
            client_environment: Some(context.iter().map(|(k, v)| format!("{k}={v}")).collect()),
            skip_environment_update: false,
        })))
        .await;
    crate::session_fixture::assert_new_session(&response);
    handler
        .wait_for_pane_startup_to_finish_for_test(&PaneTarget::new(session.clone(), 0))
        .await;
    set_server_option_by_name(&handler, "set-clipboard", "on").await;
    handler
        .application_clipboard
        .native
        .store(true, Ordering::Relaxed);
    feed(&handler, &session, 0, b"\x1b]52;c;T1NDIMOp\x07").await;
    wait_for_buffer(&handler, "buffer0", "OSC é").await;
    let mut command = if kind == "x11" {
        let mut c = tokio::process::Command::new("/usr/bin/xclip");
        c.args(["-selection", "clipboard", "-out"]);
        c
    } else {
        let mut c = tokio::process::Command::new("/usr/bin/wl-paste");
        c.arg("--no-newline");
        c
    };
    let result = timeout(
        Duration::from_secs(3),
        command.env_clear().envs(context).output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, "OSC é".as_bytes());
}

#[tokio::test]
async fn each_copy_reports_characters_and_source_pane() {
    for inactive in [false, true] {
        let (handler, session, pane) = fixture(&format!("osc52-messages-{inactive}")).await;
        if inactive {
            split_quiet_window(&handler, &session).await;
        }
        let mut rx = register_clipboard_attach(&handler, 1390, &session).await;
        drain_attach_controls_until_idle(&mut rx).await;
        // Two copies in one parser batch, including a multibyte character.
        feed(
            &handler,
            &session,
            0,
            b"\x1b]52;c;w6k=\x07\x1b]52;c;QUI=\x1b\\",
        )
        .await;
        let mut frames = Vec::new();
        while let Ok(control) = rx.try_recv() {
            if let AttachControl::Overlay(frame) = control {
                frames.push(String::from_utf8_lossy(&frame.frame).into_owned());
            }
        }
        for count in [1, 2] {
            let expected = format!(
                "presse-papiers : {count} caractères, pane {}",
                pane.as_u32()
            );
            assert!(
                frames.iter().any(|frame| frame.contains(&expected)),
                "missing {expected:?} in {frames:?}"
            );
        }
    }
}

#[tokio::test]
async fn large_inactive_copy_is_admitted_relayed_and_recorded_locally() {
    for suffix in [b"\x07".as_slice(), b"\x1b\\".as_slice()] {
        let (handler, session, _) = fixture("osc52-large-inactive").await;
        set_server_option_by_name(&handler, "input-buffer-size", "33554432").await;
        split_quiet_window(&handler, &session).await;
        let mut rx = register_clipboard_attach(&handler, 1392, &session).await;
        drain_attach_controls_until_idle(&mut rx).await;
        let content = vec![b'x'; 7 * 1024 * 1024];
        let encoded = crate::outer_terminal::encode_base64(&content);
        let sequence = [b"\x1b]52;c;".as_slice(), encoded.as_bytes(), suffix].concat();
        feed(&handler, &session, 0, &sequence).await;
        {
            let writes = handler.application_clipboard.writes.lock().unwrap();
            assert_eq!(writes.len(), 1);
            assert_eq!(writes[0].1.as_bytes(), content);
        }
        assert_eq!(
            drain_clipboard_writes(&mut rx),
            vec![[b"\x1b]52;;".as_slice(), encoded.as_bytes(), b"\x07"].concat()]
        );
        let state = handler.state.lock().await;
        assert_eq!(state.buffers.show(Some("buffer0")).unwrap().1, content);
    }
}
