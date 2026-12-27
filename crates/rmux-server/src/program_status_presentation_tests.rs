use super::{run_commands, session_name, RequestHandler};
use rmux_proto::{NewSessionRequest, Request, TerminalSize};

const SIZE: TerminalSize = TerminalSize { cols: 80, rows: 8 };

async fn session() -> RequestHandler {
    let handler = RequestHandler::new();
    let response = handler
        .handle(Request::NewSession(NewSessionRequest {
            session_name: session_name("work"),
            detached: true,
            size: Some(SIZE),
            environment: None,
        }))
        .await;
    crate::session_fixture::assert_new_session(&response);
    handler
}

#[tokio::test]
async fn program_status_json_indices_target_the_reported_panes() {
    let handler = session().await;
    run_commands(&handler, "set -gw pane-base-index 1").await;
    run_commands(&handler, "split-window -d -t work:0").await;
    run_commands(&handler, "new-window -d -t work:4").await;
    run_commands(&handler, "set -w -t work:4 pane-base-index 7").await;
    let json = run_commands(
        &handler,
        "list-sessions -F '#{session_program_status_json}'",
    )
    .await;
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    let panes = json["panes"].as_array().unwrap();
    assert_eq!(panes.len(), 3);
    for pane in panes {
        let target = format!("work:{}.{}", pane["window_index"], pane["pane_index"]);
        let id = run_commands(
            &handler,
            &format!("display-message -p -t {target} '#{{pane_id}}'"),
        )
        .await;
        assert_eq!(id.trim_end(), pane["pane_id"], "{target}");
    }
}

async fn status_screen(handler: &RequestHandler) -> rmux_core::Screen {
    let state = handler.state.lock().await;
    let frame = crate::renderer::render_with_attached_count_prompt_and_pane_title(
        state.sessions.session(&session_name("work")).unwrap(),
        &state.options,
        0,
        crate::renderer::StatusRenderContext {
            state: Some(&state),
            ..Default::default()
        },
    );
    let mut screen = rmux_core::Screen::new(SIZE, 0);
    rmux_core::input::InputParser::new().parse(&frame, &mut screen);
    screen
}

async fn status_row(handler: &RequestHandler) -> String {
    let screen = status_screen(handler).await;
    let mut line = String::new();
    assert!(screen.visit_visible_line_cells(7, 80, |cell| {
        if !cell.is_padding() {
            line.push_str(cell.text());
        }
    }));
    line.trim_end().to_owned()
}

#[tokio::test]
async fn program_status_label_names_only_the_pane_for_declared_and_inherited_apps() {
    let handler = session().await;
    run_commands(
        &handler,
        "set -g status-format[0] '#{pane_program_status_label}'",
    )
    .await;
    assert_eq!(status_row(&handler).await, "");
    let id = run_commands(&handler, "display-message -p '#{pane_id}'").await;
    let id = id.trim_end();
    report(&handler, b"\x1b]7501;state=working:app=parent\x07").await;
    assert_eq!(
        status_row(&handler).await,
        format!("Pane {id} reported working (author unknown)")
    );
    report(
        &handler,
        b"\x1b]7501;state=blocked:id=child:msg=RkFLRQ==\x1b\\",
    )
    .await;
    assert_eq!(
        status_row(&handler).await,
        format!("Pane {id} reported an input request (author unknown)")
    );

    let output = run_commands(
        &handler,
        concat!(
            "display-message -p '#{pane_program_status_app}|",
            "#{pane_program_status_json}|#{session_program_status_json}'",
        ),
    )
    .await;
    let mut fields = output.split('|');
    assert_eq!(fields.next(), Some("parent"));
    let pane: serde_json::Value = serde_json::from_str(fields.next().unwrap()).unwrap();
    let session: serde_json::Value = serde_json::from_str(fields.next().unwrap()).unwrap();
    let entry = &session["panes"][0];
    for value in [&pane, entry] {
        assert_eq!(value["pane_id"], id);
        assert_eq!(value["scope"], "pane");
        assert_eq!(value["author_verified"], false);
        assert_eq!(value["summary"]["app"], "parent");
        assert_eq!(value["summary"]["message"], "FAKE");
    }
    assert_eq!(pane["summary"], entry["summary"]);
    assert!(pane["records"][1]["app"].is_null());
    report(&handler, b"\x1b]133;A\x07").await;
    assert_eq!(status_row(&handler).await, "");
}

#[tokio::test]
async fn program_status_modifiers_preserve_literal_text_and_suffix_style() {
    let handler = session().await;
    // Both fields report "#[fg=red]ALERT".
    report(
        &handler,
        b"\x1b]7501;state=done:title=I1tmZz1yZWRdQUxFUlQ=:msg=I1tmZz1yZWRdQUxFUlQ=\x07",
    )
    .await;
    run_commands(&handler, "set -g status-style fg=white,bg=black").await;
    let mut failures = Vec::new();
    for field in ["pane_program_status_title", "pane_program_status_message"] {
        for body in [
            field.to_owned(),
            format!("#{{{field}}}"),
            format!("#{{?pane_active,#{{{field}}},wrong}}"),
        ] {
            for (modifier, expected) in [
                ("", "#[fg=red]ALERT"),
                ("p20:", "#[fg=red]ALERT      "),
                ("p-20:", "      #[fg=red]ALERT"),
                ("s/ALERT/TEST/:", "#[fg=red]TEST"),
                ("s/foo/bar/:", "#[fg=red]ALERT"),
                ("b:", "#[fg=red]ALERT"),
                ("=30:", "#[fg=red]ALERT"),
                ("=5:", "#[fg="),
                ("=30;p20:", "#[fg=red]ALERT      "),
            ] {
                let template = format!(
                    "#{{{modifier}{body}}}|#{{session_name}}:#{{window_index}}.#{{pane_index}}"
                );
                run_commands(&handler, &format!("set -g status-format[0] '{template}'")).await;
                let screen = status_screen(&handler).await;
                let mut text = String::new();
                let mut colours = Vec::new();
                assert!(screen.visit_visible_line_cells(7, 80, |cell| {
                    if !cell.is_padding() {
                        text.push_str(cell.text());
                        colours.push(cell.fg());
                    }
                }));
                if text.trim_end() != format!("{expected}|work:0.0")
                    || colours.iter().any(|&fg| fg != 7)
                {
                    failures.push(format!("{template}: {text:?}, fg={colours:?}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    // Protection must not bypass basename's normal lookup transformation.
    report(&handler, b"\x1b]7501;state=done:title=L3RtcC8jW2ZnPXJlZF1BTEVSVA==:msg=L3RtcC8jW2ZnPXJlZF1BTEVSVA==\x07").await;
    for field in ["pane_program_status_title", "pane_program_status_message"] {
        run_commands(
            &handler,
            &format!("set -g status-format[0] '#{{b:{field}}}|'"),
        )
        .await;
        assert_eq!(status_row(&handler).await, "#[fg=red]ALERT|");
    }
}

#[tokio::test]
async fn program_status_substitution_matches_literal_hashes_and_preserves_captures() {
    let handler = session().await;
    run_commands(&handler, "set -g status-style fg=white,bg=black").await;
    let mut failures = Vec::new();
    for (wire, duplicated, replaced) in [
        (
            b"\x1b]7501;state=done:title=Zm9vI2Jhcg==:msg=Zm9vI2Jhcg==\x07".as_slice(),
            "foo##bar",
            "fooXbar",
        ),
        (
            b"\x1b]7501;state=done:title=I1tmZz1yZWRdRkFLRQ==:msg=I1tmZz1yZWRdRkFLRQ==\x07"
                .as_slice(),
            "##[fg=red]FAKE",
            "X[fg=red]FAKE",
        ),
    ] {
        report(&handler, wire).await;
        for field in ["pane_program_status_title", "pane_program_status_message"] {
            for body in [field.to_owned(), format!("#{{{field}}}")] {
                for (modifier, expected) in [
                    ("s/##/X/", replaced),
                    (r"s/(##)/\1\1/", duplicated),
                    (r"s/(##)/\1/;s/##/X/", replaced),
                ] {
                    let template = format!("#{{{modifier}:{body}}}|#{{session_name}}:#{{window_index}}.#{{pane_index}}");
                    run_commands(&handler, &format!("set -g status-format[0] '{template}'")).await;
                    let screen = status_screen(&handler).await;
                    let mut text = String::new();
                    let mut colours = Vec::new();
                    assert!(screen.visit_visible_line_cells(7, 80, |cell| {
                        if !cell.is_padding() {
                            text.push_str(cell.text());
                            colours.push(cell.fg());
                        }
                    }));
                    if text.trim_end() != format!("{expected}|work:0.0")
                        || colours.iter().any(|&fg| fg != 7)
                    {
                        failures.push(format!("{template}: {text:?}, fg={colours:?}"));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

async fn report(handler: &RequestHandler, wire: &[u8]) {
    let work = session_name("work");
    let mut state = handler.state.lock().await;
    let pane = state
        .sessions
        .session(&work)
        .unwrap()
        .active_pane()
        .unwrap()
        .id();
    state
        .append_bytes_to_runtime_pane_transcript(&work, pane, wire)
        .unwrap();
}

#[tokio::test]
async fn program_status_text_is_literal_in_the_status_bar() {
    let handler = session().await;
    report(
        &handler,
        b"\x1b]7501;state=idle:title=I1tkZWZhdWx0XSBJZGxl:msg=IyNbYm9sZF0=\x07",
    )
    .await;
    let fields = "#{pane_program_status_title}|#{pane_program_status_message}";
    let expected = "#[default] Idle|##[bold]";
    let raw = run_commands(&handler, &format!("display-message -p '{fields}'")).await;
    assert_eq!(raw.trim_end(), expected);
    run_commands(&handler, "set -g status-left-length 30").await;
    run_commands(&handler, "set -g status-right ''").await;
    run_commands(
        &handler,
        "set -g status-left '#{pane_program_status_title}|'",
    )
    .await;
    run_commands(
        &handler,
        "set -gw window-status-current-format '#{pane_program_status_message}'",
    )
    .await;
    assert_eq!(status_row(&handler).await, expected);
    // A restored global default expands the component options through T and W.
    run_commands(&handler, "set -g status-format[0] unused").await;
    run_commands(&handler, "set -gu status-format").await;
    assert_eq!(status_row(&handler).await, expected);
    for prefix in ["#[bold]", "#[ignore]"] {
        run_commands(
            &handler,
            &format!("set -g status-format[0] '{prefix}{fields}'"),
        )
        .await;
        assert_eq!(status_row(&handler).await, expected, "{prefix}");
    }
    run_commands(&handler, "set -g @reported '#[default] Idle'").await;
    run_commands(&handler, "set -g status-format[0] '#{?#{==:#{pane_program_status_title},#{@reported}},#{pane_program_status_message},wrong}'").await;
    assert_eq!(status_row(&handler).await, "##[bold]");
    run_commands(
        &handler,
        "set -g status-format[0] '#{q/e:pane_program_status_title}'",
    )
    .await;
    assert_eq!(status_row(&handler).await, "#[default] Idle");
}

#[tokio::test]
async fn program_status_fallback_keeps_configured_style() {
    let handler = session().await;
    for field in ["pane_program_status_title", "pane_program_status_message"] {
        run_commands(
            &handler,
            &format!("set-environment -g {field} '#[bold]ALERT'"),
        )
        .await;
    }
    run_commands(&handler, "set -g status-left-length 5").await;
    run_commands(&handler, "set -g status-right ''").await;
    run_commands(&handler, "set -gw window-status-current-format '|'").await;
    for field in ["pane_program_status_title", "pane_program_status_message"] {
        run_commands(&handler, &format!("set -g status-left '#{{{field}}}'")).await;
        assert_eq!(status_row(&handler).await, "ALERT|");
    }
    // The same bytes have different origins when only the title was reported.
    report(&handler, b"\x1b]7501;state=idle:title=I1tib2xkXUFMRVJU\x07").await;
    run_commands(&handler, "set -g status-format[0] '#{=5:pane_program_status_title}|#{=5:pane_program_status_message}'").await;
    assert_eq!(status_row(&handler).await, "#[bol|ALERT");
}

#[tokio::test]
async fn program_status_width_counts_literal_cells() {
    let handler = session().await;
    // Title is "#[default] Idle", message is "表#[2".
    report(
        &handler,
        b"\x1b]7501;state=idle:title=I1tkZWZhdWx0XSBJZGxl:msg=6KGoI1sy\x07",
    )
    .await;
    for (field, width, expected) in [
        ("title", "40", "#[default] Idle"),
        ("title", "5", "#[def"),
        ("title", "-8", "lt] Idle"),
        ("message", "40", "表#[2"),
        ("message", "3", "表#"),
        ("message", "-3", "#[2"),
        ("message", "/3/#[bold]~/", "表#~"),
        ("message", "/-3/~/", "~#[2"),
    ] {
        let key = format!("pane_program_status_{field}");
        for body in [key.clone(), format!("#{{{key}}}")] {
            let template =
                format!("#{{={width}:{body}}}|#{{session_name}}:#{{window_index}}.#{{pane_index}}");
            run_commands(&handler, &format!("set -g status-format[0] '{template}'")).await;
            assert_eq!(
                status_row(&handler).await,
                format!("{expected}|work:0.0"),
                "{template}"
            );
        }
    }
}

#[tokio::test]
async fn program_status_truncation_marker_stays_literal() {
    let handler = session().await;
    report(
        &handler,
        b"\x1b]7501;state=done:title=QnVpbGQgI1sy:msg=I1tkZWZhdWx0XSBJZGxl\x07",
    )
    .await;
    run_commands(&handler, "set -g @label ABCDEFGHIJ").await;
    for (width, body, expected) in [
        (8, "pane_program_status_message", "#[defaulBuild #[2"),
        (-8, "pane_program_status_message", "Build #[2lt] Idle"),
        (8, "@label", "ABCDEFGHBuild #[2"),
        (40, "pane_program_status_message", "#[default] Idle"),
    ] {
        let format = format!("#{{=/{width}/#{{pane_program_status_title}}/:{body}}}|#{{session_name}}:#{{window_index}}.#{{pane_index}}");
        run_commands(&handler, &format!("set -g status-format[0] '{format}'")).await;
        assert_eq!(
            status_row(&handler).await,
            format!("{expected}|work:0.0"),
            "{format}"
        );
    }
}

fn literal_regions(screen: &rmux_core::Screen, needle: &str) -> usize {
    (0..usize::from(screen.size().rows))
        .filter(|&row| {
            let mut text = String::new();
            let mut colours = Vec::new();
            screen.visit_visible_line_cells(row, usize::from(SIZE.cols), |cell| {
                if !cell.is_padding() {
                    text.push_str(cell.text());
                    colours.push(cell.fg());
                }
            });
            text.find(needle).is_some_and(|start| {
                colours[text[..start].chars().count()..text[..start].chars().count() + needle.len()]
                    .iter()
                    .all(|fg| *fg == 2)
            })
        })
        .count()
}

#[tokio::test]
async fn program_status_all_format_draw_consumers_keep_reported_text_literal() {
    use crate::pane_io::AttachControl;
    let mut failures = Vec::new();
    for (wire, reported) in [
        (
            b"\x1b]7501;state=done:title=I1tmZz1yZWRdQUxFUlQ=:msg=I1tmZz1yZWRdQUxFUlQ=\x07"
                .as_slice(),
            "#[fg=red]ALERT",
        ),
        (
            b"\x1b]7501;state=done:title=Zm9vI2Jhcg==:msg=Zm9vI2Jhcg==\x07".as_slice(),
            "foo#bar",
        ),
    ] {
        for field in ["pane_program_status_title", "pane_program_status_message"] {
            let template = format!("#[fg=green]#{{{field}}}|TAIL");
            for (name, command) in [
            ("border", format!("set -gw pane-border-status top; set -gw pane-border-format '{template}'")),
            ("window-list", format!("set -g status-left ''; set -g status-right ''; set -gw window-status-current-format '{template}'")),
            ("status", format!("set -g status-format[0] '{template}'")),
            ("message", format!("display-message '{template}'")),
            ("message-format", format!("set -g message-format '#[fg=green]#{{message}}|TAIL'; display-message '#{{{field}}}'")),
            ("message-format-truncated", format!("set -g message-format '#[fg=green]#{{=5:message}}|TAIL'; display-message '#{{{field}}}'")),
            ("menu", format!("display-menu -M -T '{template}' '{template}' x 'wait-for -S unused'")),
            ("popup-title", format!("display-popup -N -w 60 -h 5 -T '{template}'")),
            ("choose-tree", format!("choose-tree -F '{template}'")),
        ] {
            let handler = session().await;
            report(&handler, wire).await;
            let raw = run_commands(&handler, &format!("display-message -p '#{{{field}}}'")).await;
            assert_eq!(raw.trim_end(), reported);
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            handler.register_attach(std::process::id(), session_name("work"), tx).await;
            tokio::time::timeout(std::time::Duration::from_secs(5), run_commands(&handler, &command)).await.expect("format presentation command completed");
            let mut screen = status_screen(&handler).await;
            if name == "border" {
                let state = handler.state.lock().await;
                let bytes = crate::renderer::render_pane_border_status_lines(
                    state.sessions.session(&session_name("work")).unwrap(),
                    &state.options,
                    Some(&state),
                );
                rmux_core::input::InputParser::new().parse(&bytes, &mut screen);
            }
            let backlog = {
                let active = handler.active_attach.lock().await;
                std::sync::Arc::clone(&active.by_pid[&std::process::id()].control_backlog)
            };
            let mut parser = rmux_core::input::InputParser::new();
            while let Ok(control) = rx.try_recv() {
                crate::pane_io::release_attach_control_backlog(&backlog, control.received_backlog_units());
                match control.materialize_received() {
                    AttachControl::Overlay(frame) => parser.parse(&frame.frame, &mut screen),
                    AttachControl::Write(bytes) => parser.parse(&bytes, &mut screen),
                    _ => {},
                }
            }
            let expected = if name == "message-format-truncated" {
                format!("{}|TAIL", reported.chars().take(5).collect::<String>())
            } else {
                format!("{reported}|TAIL")
            };
            if literal_regions(&screen, &expected) < if name == "menu" { 2 } else { 1 } {
                let rows: Vec<_> = (0..usize::from(SIZE.rows)).map(|row| {
                    let mut text = String::new();
                    let mut fg = Vec::new();
                    screen.visit_visible_line_cells(row, usize::from(SIZE.cols), |cell| { text.push_str(cell.text()); fg.push(cell.fg()); });
                    format!("{row}: {text:?} {fg:?}")
                }).collect();
                failures.push(format!("{name}/{field}/{reported}: literal text and configured green suffix missing\n{}", rows.join("\n")));
            }
        }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(unix)]
#[tokio::test]
async fn program_status_dead_pane_footer_keeps_reported_text_literal() {
    use rmux_proto::{PaneTarget, RespawnPaneRequest, Response};
    let handler = session().await;
    run_commands(&handler, "set -g remain-on-exit on; set -gw remain-on-exit-format '#[fg=green]#{pane_program_status_title}|TAIL'").await;
    let target = PaneTarget::with_window(session_name("work"), 0, 0);
    let response = handler
        .handle(Request::RespawnPane(Box::new(RespawnPaneRequest {
            target: target.clone(),
            kill: true,
            start_directory: None,
            environment: None,
            command: Some(vec![
                "printf '\\033]7501;state=done:title=I1tmZz1yZWRdQUxFUlQ=\\007'; read ready"
                    .to_owned(),
            ]),
            process_command: None,
        })))
        .await;
    assert!(matches!(response, Response::RespawnPane(_)));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while run_commands(
        &handler,
        "display-message -p '#{pane_program_status_title}'",
    )
    .await
    .trim_end()
        != "#[fg=red]ALERT"
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "child report not read"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    run_commands(&handler, "send-keys -t work:0.0 Enter").await;
    while run_commands(&handler, "display-message -p '#{pane_dead}'")
        .await
        .trim_end()
        != "1"
    {
        assert!(tokio::time::Instant::now() < deadline, "child not reaped");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let state = handler.state.lock().await;
    let screen = state
        .transcript_handle(&target)
        .unwrap()
        .lock()
        .clone_screen();
    assert!(literal_regions(&screen, "#[fg=red]ALERT|TAIL") >= 1);
}

#[tokio::test]
async fn program_status_terminal_title_keeps_plain_text_without_draw_markers() {
    let handler = session().await;
    report(
        &handler,
        b"\x1b]7501;state=done:title=I1tmZz1yZWRdQUxFUlQ=\x07",
    )
    .await;
    run_commands(
        &handler,
        "set -g set-titles on; set -g set-titles-string '#{pane_program_status_title}|TITLE'",
    )
    .await;
    let state = handler.state.lock().await;
    let title = crate::renderer::expand_client_title(
        state.sessions.session(&session_name("work")).unwrap(),
        &state.options,
        &crate::renderer::ClientTitleContext {
            state: Some(&state),
            attached_count: 1,
            key_table: None,
            socket_path: None,
            client: None,
            client_loop_snapshots: None,
        },
    );
    assert_eq!(title.as_deref(), Some("#[fg=red]ALERT|TITLE"));
}
