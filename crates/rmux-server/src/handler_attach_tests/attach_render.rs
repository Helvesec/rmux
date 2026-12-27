use super::*;
#[cfg(test)]
use crate::session_fixture::SessionSetupExt as _;

#[tokio::test]
async fn prompt_with_status_off_survives_full_pane_refresh() {
    let handler = RequestHandler::new();
    let alpha = session_name("prompt-no-status");
    create_quiet_session(&handler, &alpha).await;
    handler
        .execute_parsed_commands_for_test(
            std::process::id(),
            rmux_core::command_parser::CommandParser::new()
                .parse_one_group("set-option -g status off")
                .unwrap(),
        )
        .await
        .unwrap();
    replace_transcript_contents(
        &handler,
        &PaneTarget::with_window(alpha.clone(), 0, 0),
        TerminalSize { cols: 80, rows: 24 },
        b"\x1b[24;1HUNDER-PROMPT",
    )
    .await;
    let prompt = crate::renderer::RenderedPrompt {
        prompt: "PROMPT ".to_owned(),
        input: "abc".to_owned(),
        cursor: 3,
        command_prompt: true,
        completion_menu: None,
    };
    let state = handler.state.lock().await;
    let target = super::super::attach_support::attach_render_target_for_session_with_prompt(
        &state,
        &alpha,
        1,
        super::super::attach_support::AttachRenderTargetRequest {
            prompt: Some(&prompt),
            key_table: None,
            previous_title: None,
            client: None,
            terminal_context: &OuterTerminalContext::default(),
            render_size: None,
            socket_path: Path::new("/tmp/rmux-test.sock"),
            client_loop_snapshots: None,
        },
    )
    .unwrap();
    let mut screen = Screen::new(TerminalSize { cols: 80, rows: 24 }, 0);
    InputParser::new().parse(&target.render_frame, &mut screen);
    let rendered =
        String::from_utf8(screen.capture_transcript(Default::default(), Default::default()))
            .unwrap();
    assert!(
        rendered.lines().nth(23).unwrap().starts_with("PROMPT abc"),
        "{rendered:?}"
    );
}

#[tokio::test]
async fn session_target_refreshes_follow_the_current_active_window() {
    let handler = RequestHandler::new();
    let requester_pid = std::process::id();
    let alpha = session_name("alpha");

    let created = handler
        .handle(Request::NewSession(NewSessionRequest {
            session_name: alpha.clone(),
            detached: true,
            size: Some(TerminalSize {
                cols: 120,
                rows: 40,
            }),
            environment: None,
        }))
        .await;
    crate::session_fixture::assert_new_session(&created);

    {
        let mut state = handler.state.lock().await;
        {
            let mut session = state
                .sessions
                .session_setup(&alpha)
                .expect("session should exist");
            session
                .insert_window_with_initial_pane(5, TerminalSize { cols: 90, rows: 30 })
                .expect("window 5 insert succeeds");
            session
                .select_window(5)
                .expect("window 5 selection succeeds");
        }
        state
            .insert_window_terminal(
                &alpha,
                5,
                crate::pane_terminals::WindowSpawnOptions {
                    start_directory: None,
                    command: None,
                    socket_path: Path::new("/tmp/rmux-test.sock"),
                    spawn_environment: None,
                    environment_overrides: None,
                    respawn_shell: None,
                    respawn_environment: None,
                    pane_alert_callback: None,
                    pane_exit_callback: None,
                },
            )
            .expect("window 5 terminal insert succeeds");
    }

    let (control_tx, mut control_rx) = mpsc::unbounded_channel();
    let _attach_id = handler
        .register_attach(requester_pid, alpha.clone(), control_tx)
        .await;

    let split = handler
        .handle(Request::SplitWindow(SplitWindowRequest {
            target: SplitWindowTarget::Session(alpha.clone()),
            direction: rmux_proto::SplitDirection::Horizontal,
            before: false,
            environment: None,
        }))
        .await;
    assert_eq!(
        split,
        Response::SplitWindow(rmux_proto::SplitWindowResponse {
            pane: PaneTarget::with_window(alpha, 5, 1),
        })
    );
    let split_frame = recv_render_frame(&mut control_rx, "split refresh").await;
    assert!(split_frame.contains('│'));
}

#[tokio::test]
async fn attach_session_upgrade_renders_only_the_active_window() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");

    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: alpha.clone(),
                detached: true,
                size: Some(TerminalSize {
                    cols: 120,
                    rows: 40,
                }),
                environment: None,
            }))
            .await,
    );
    assert!(matches!(
        handler
            .handle(Request::SplitWindow(SplitWindowRequest {
                target: SplitWindowTarget::Session(alpha.clone()),
                direction: rmux_proto::SplitDirection::Vertical,
                before: false,
                environment: None,
            }))
            .await,
        Response::SplitWindow(_)
    ));

    let ready_marker = format!("RMUX_ATTACH_ACTIVE_READY_{}", std::process::id());
    let quiet_command = rmux_proto::ProcessCommand::Argv(quiet_ready_command(&ready_marker));
    let mut state = handler.state.lock().await;
    let mut session = state
        .sessions
        .session_setup(&alpha)
        .expect("session exists");
    session
        .insert_window_with_initial_pane(5, TerminalSize { cols: 90, rows: 30 })
        .expect("window 5 insert succeeds");
    session.select_window(5).expect("window 5 select succeeds");
    state
        .insert_window_terminal(
            &alpha,
            5,
            crate::pane_terminals::WindowSpawnOptions {
                start_directory: None,
                command: Some(&quiet_command),
                socket_path: Path::new("/tmp/rmux-test.sock"),
                spawn_environment: None,
                environment_overrides: None,
                respawn_shell: None,
                respawn_environment: None,
                pane_alert_callback: None,
                pane_exit_callback: None,
            },
        )
        .expect("window 5 terminal insert succeeds");
    drop(state);

    wait_for_capture_containing(
        &handler,
        PaneTarget::with_window(alpha.clone(), 5, 0),
        &ready_marker,
        "active window fixture should settle before transcript replacement",
    )
    .await;
    replace_transcript_contents(
        &handler,
        &PaneTarget::with_window(alpha.clone(), 5, 0),
        TerminalSize { cols: 90, rows: 30 },
        b"\x1b]0;pane-host\x07visible-active-pane\r\n",
    )
    .await;

    let outcome = handler
        .dispatch(
            std::process::id(),
            Request::AttachSession(rmux_proto::AttachSessionRequest { target: alpha }),
        )
        .await;

    assert!(matches!(outcome.response, Response::AttachSession(_)));
    let render_frame =
        String::from_utf8(outcome.attach.expect("attach upgrade").target.render_frame)
            .expect("render frame must be utf-8");
    assert!(render_frame.contains("[alpha]"));
    assert!(
        render_frame.contains("visible-active-pane"),
        "attach must replay the active pane screen, got {render_frame:?}"
    );
    #[cfg(windows)]
    {
        let host_short = crate::host_name::local_hostname()
            .and_then(|host| {
                host.split('.')
                    .next()
                    .filter(|part| !part.is_empty())
                    .map(ToOwned::to_owned)
            })
            .expect("host name");
        let status_host: String = host_short.chars().take(21).collect();
        assert!(
            render_frame.contains(&format!("\"{status_host}\"")),
            "attach status must render the host name, got {render_frame:?}"
        );
        assert!(
            !render_frame.contains("\"pane-host\""),
            "attach status must not render the pane title in status-right, got {render_frame:?}"
        );
    }
    #[cfg(not(windows))]
    {
        assert!(
            render_frame.contains("\"pane-host\""),
            "attach status must render the pane title in status-right, got {render_frame:?}"
        );
    }
    assert!(!render_frame.contains('┬'));
    assert!(!render_frame.contains('┴'));
    assert!(!render_frame.contains('│'));
}

#[tokio::test]
async fn attach_session_render_frame_positions_cursor_at_active_pane_cursor() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");

    create_quiet_session(&handler, &alpha).await;

    replace_transcript_contents(
        &handler,
        &PaneTarget::with_window(alpha.clone(), 0, 0),
        TerminalSize { cols: 80, rows: 23 },
        b"PROMPT> \x1b[1;9H",
    )
    .await;

    let outcome = handler
        .dispatch(
            std::process::id(),
            Request::AttachSession(rmux_proto::AttachSessionRequest { target: alpha }),
        )
        .await;

    assert!(matches!(outcome.response, Response::AttachSession(_)));
    let render_frame =
        String::from_utf8(outcome.attach.expect("attach upgrade").target.render_frame)
            .expect("render frame must be utf-8");
    assert!(
        render_frame.contains("\x1b[1;9H"),
        "attach frame must restore the active pane cursor, got {render_frame:?}"
    );
}

#[tokio::test]
async fn attach_session_active_pane_geometry_tracks_top_status_offset() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");

    create_quiet_session(&handler, &alpha).await;
    assert!(matches!(
        handler
            .handle(Request::SetOption(SetOptionRequest {
                scope: ScopeSelector::Global,
                option: OptionName::StatusPosition,
                value: "top".to_owned(),
                mode: SetOptionMode::Replace,
            }))
            .await,
        Response::SetOption(_)
    ));

    let outcome = handler
        .dispatch(
            std::process::id(),
            Request::AttachSession(rmux_proto::AttachSessionRequest { target: alpha }),
        )
        .await;

    assert!(matches!(outcome.response, Response::AttachSession(_)));
    let target = outcome.attach.expect("attach upgrade").target;
    assert_eq!(
        target.active_pane_geometry.y(),
        1,
        "kitty passthrough coordinates must share the renderer's top-status content offset"
    );
    assert_eq!(target.active_pane_geometry.rows(), 23);
}

#[tokio::test]
async fn attach_session_replays_all_visible_pane_screens() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    let top_ready = "RMUX_ATTACH_REPLAY_TOP_READY";
    let bottom_ready = "RMUX_ATTACH_REPLAY_BOTTOM_READY";

    create_session_with_command(&handler, &alpha, quiet_ready_command(top_ready)).await;
    assert!(matches!(
        handler
            .handle(Request::SplitWindowExt(Box::new(SplitWindowExtRequest {
                target: SplitWindowTarget::Session(alpha.clone()),
                direction: rmux_proto::SplitDirection::Vertical,
                before: false,
                environment: None,
                command: Some(quiet_ready_command(bottom_ready)),
                process_command: None,
                start_directory: None,
                keep_alive_on_exit: None,
                detached: false,
                size: None,
                preserve_zoom: false,
                full_size: false,
                stdin_payload: None,
            })))
            .await,
        Response::SplitWindow(_)
    ));
    wait_for_capture_containing(
        &handler,
        PaneTarget::with_window(alpha.clone(), 0, 0),
        top_ready,
        "top pane quiet command should be settled before transcript replacement",
    )
    .await;
    wait_for_capture_containing(
        &handler,
        PaneTarget::with_window(alpha.clone(), 0, 1),
        bottom_ready,
        "bottom pane quiet command should be settled before transcript replacement",
    )
    .await;

    replace_transcript_contents(
        &handler,
        &PaneTarget::with_window(alpha.clone(), 0, 0),
        TerminalSize { cols: 39, rows: 23 },
        b"left-pane\r\n",
    )
    .await;
    replace_transcript_contents(
        &handler,
        &PaneTarget::with_window(alpha.clone(), 0, 1),
        TerminalSize { cols: 40, rows: 23 },
        b"right-pane\r\n",
    )
    .await;

    let outcome = handler
        .dispatch(
            std::process::id(),
            Request::AttachSession(rmux_proto::AttachSessionRequest {
                target: alpha.clone(),
            }),
        )
        .await;

    assert!(matches!(outcome.response, Response::AttachSession(_)));
    let render_frame =
        String::from_utf8(outcome.attach.expect("attach upgrade").target.render_frame)
            .expect("render frame must be utf-8");
    assert!(
        render_frame.contains("left-pane"),
        "attach frame must include left pane transcript, got {render_frame:?}"
    );
    assert!(
        render_frame.contains("right-pane"),
        "attach frame must include right pane transcript, got {render_frame:?}"
    );
}

#[tokio::test]
async fn attach_session_uses_client_size_before_first_frame() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");

    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: alpha.clone(),
                detached: true,
                size: Some(TerminalSize { cols: 80, rows: 24 }),
                environment: None,
            }))
            .await,
    );

    let outcome = handler
        .dispatch(
            std::process::id(),
            Request::AttachSessionExt2(Box::new(AttachSessionExt2Request {
                target: Some(alpha.clone()),
                target_spec: Some(alpha.to_string()),
                detach_other_clients: false,
                kill_other_clients: false,
                read_only: false,
                skip_environment_update: false,
                flags: None,
                working_directory: None,
                client_terminal: rmux_proto::ClientTerminalContext::default(),
                client_size: Some(TerminalSize { cols: 80, rows: 24 }),
            })),
        )
        .await;

    assert!(matches!(outcome.response, Response::AttachSession(_)));
    let state = handler.state.lock().await;
    let session = state.sessions.session(&alpha).expect("session exists");
    assert_eq!(session.terminal_size(), TerminalSize { cols: 80, rows: 24 });
    assert_eq!(session.window().size(), TerminalSize { cols: 80, rows: 23 });
    drop(state);
    assert_eq!(
        pane_terminal_size(&handler, &alpha, 0, 0).await,
        TerminalSize { cols: 80, rows: 23 }
    );
}

#[tokio::test]
async fn attach_session_target_spec_selects_requested_window_and_pane_before_attach() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");

    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: alpha.clone(),
                detached: true,
                size: Some(TerminalSize { cols: 80, rows: 24 }),
                environment: None,
            }))
            .await,
    );
    assert!(matches!(
        handler
            .handle(Request::NewWindow(Box::new(rmux_proto::NewWindowRequest {
                target: alpha.clone(),
                name: Some("w1".to_owned()),
                detached: true,
                environment: None,
                command: None,
                process_command: None,
                start_directory: None,
                target_window_index: None,
                insert_at_target: false,
            })))
            .await,
        Response::NewWindow(_)
    ));
    assert!(matches!(
        handler
            .handle(Request::SplitWindow(SplitWindowRequest {
                target: SplitWindowTarget::Pane(PaneTarget::with_window(alpha.clone(), 1, 0)),
                direction: rmux_proto::SplitDirection::Horizontal,
                before: false,
                environment: None,
            }))
            .await,
        Response::SplitWindow(_)
    ));

    let outcome = handler
        .dispatch(
            std::process::id(),
            Request::AttachSessionExt2(Box::new(AttachSessionExt2Request {
                target: Some(alpha.clone()),
                target_spec: Some("alpha:1.1".to_owned()),
                detach_other_clients: false,
                kill_other_clients: false,
                read_only: false,
                skip_environment_update: false,
                flags: None,
                working_directory: None,
                client_terminal: rmux_proto::ClientTerminalContext::default(),
                client_size: Some(TerminalSize { cols: 80, rows: 24 }),
            })),
        )
        .await;

    assert!(matches!(outcome.response, Response::AttachSession(_)));
    let state = handler.state.lock().await;
    let session = state.sessions.session(&alpha).expect("session exists");
    assert_eq!(session.active_window_index(), 1);
    assert_eq!(
        session
            .window_at(1)
            .expect("window 1 exists")
            .active_pane_index(),
        1
    );
}

#[tokio::test]
async fn legacy_attach_request_disables_render_stream_frames() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");

    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: alpha.clone(),
                detached: true,
                size: Some(TerminalSize { cols: 80, rows: 24 }),
                environment: None,
            }))
            .await,
    );

    let outcome = handler
        .dispatch(
            std::process::id(),
            Request::AttachSessionExt2(Box::new(AttachSessionExt2Request {
                target: Some(alpha.clone()),
                target_spec: Some(alpha.to_string()),
                detach_other_clients: false,
                kill_other_clients: false,
                read_only: false,
                skip_environment_update: false,
                flags: None,
                working_directory: None,
                client_terminal: rmux_proto::ClientTerminalContext::default(),
                client_size: Some(TerminalSize { cols: 80, rows: 24 }),
            })),
        )
        .await;

    assert!(matches!(outcome.response, Response::AttachSession(_)));
    assert!(
        !outcome.attach.expect("attach upgrade").render_stream,
        "Ext2 clients cannot decode AttachMessage::Render"
    );
}

#[tokio::test]
async fn attach_render_capability_enables_render_stream_frames() {
    let handler = RequestHandler::new();
    let alpha = session_name("alpha");

    crate::session_fixture::assert_new_session(
        &handler
            .handle(Request::NewSession(NewSessionRequest {
                session_name: alpha.clone(),
                detached: true,
                size: Some(TerminalSize { cols: 80, rows: 24 }),
                environment: None,
            }))
            .await,
    );

    let request = AttachSessionExt3Request::from_ext2(
        AttachSessionExt2Request {
            target: Some(alpha.clone()),
            target_spec: Some(alpha.to_string()),
            detach_other_clients: false,
            kill_other_clients: false,
            read_only: false,
            skip_environment_update: false,
            flags: None,
            working_directory: None,
            client_terminal: rmux_proto::ClientTerminalContext::default(),
            client_size: Some(TerminalSize { cols: 80, rows: 24 }),
        },
        vec![CAPABILITY_ATTACH_RENDER.to_owned()],
    );
    let outcome = handler
        .dispatch(
            std::process::id(),
            Request::AttachSessionExt3(Box::new(request)),
        )
        .await;

    assert!(matches!(outcome.response, Response::AttachSession(_)));
    assert!(
        outcome.attach.expect("attach upgrade").render_stream,
        "Ext3 clients explicitly opted into AttachMessage::Render"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn attach_render_skips_unused_client_user_lookup() {
    use crate::server_access::USER_NAME_LOOKUPS;

    let handler = RequestHandler::new();
    let alpha = session_name("alpha");
    create_quiet_session(&handler, &alpha).await;
    let repeated = "#{?client_user,ONE,NO}/#{?client_user,TWO,NO}";

    for (template, lookups) in [(None, 0), (Some(repeated), 1)] {
        if let Some(template) = template {
            super::set_titles_support::set_global(&handler, OptionName::StatusRight, template)
                .await;
        }
        USER_NAME_LOOKUPS.set(0);
        let outcome = handler
            .dispatch(
                std::process::id(),
                Request::AttachSession(rmux_proto::AttachSessionRequest {
                    target: alpha.clone(),
                }),
            )
            .await;
        let frame = outcome.attach.expect("attach upgrade").target.render_frame;
        assert_eq!(USER_NAME_LOOKUPS.get(), lookups, "{template:?}");
        if template.is_some() {
            assert!(String::from_utf8_lossy(&frame).contains("ONE/TWO"));
        }
    }
}
