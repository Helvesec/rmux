use super::*;

fn displayed_row(frame: &[u8], size: TerminalSize, row: usize) -> String {
    let mut screen = Screen::new(size, 0);
    InputParser::new().parse(frame, &mut screen);
    screen
        .absolute_line_view(row)
        .expect("displayed row")
        .cells()
        .iter()
        .map(|cell| if cell.is_padding() { "" } else { cell.text() })
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn overlay_row(text: &str) -> String {
    let size = TerminalSize { cols: 80, rows: 24 };
    let mut state = HandlerState::default();
    state
        .sessions
        .create_session(SessionName::new("test").unwrap(), size)
        .unwrap();
    let mut mode = test_mode(24);
    mode.key_format.clear();
    let build = flat_build(&[text]);
    displayed_row(&render_mode_tree_overlay(&state, &mode, &build), size, 0)
}

#[test]
fn mode_tree_hash_runs_draw_unescaped_cells() {
    for (text, expected) in [
        ("a#b", "a#b"),
        ("a##b", "a#b"),
        ("a###b", "a##b"),
        ("a####b", "a##b"),
        ("a#####b", "a###b"),
        ("a######b", "a###b"),
        ("a##", "a#"),
        ("a###", "a##"),
        ("界##é", "界#é"),
    ] {
        assert_eq!(overlay_row(text), expected, "input {text:?}");
    }
}

#[test]
fn mode_tree_hash_neutral_style_keeps_displayed_cells() {
    for text in ["a##b", "a###b", "a####b", "界##é"] {
        assert_eq!(
            overlay_row(text),
            overlay_row(&format!("#[default]{text}")),
            "a neutral style must not change displayed cells for {text:?}"
        );
    }
}

#[test]
fn mode_tree_hash_style_quoted_session_name_draws_once() {
    let size = TerminalSize { cols: 80, rows: 24 };
    let session = SessionName::new("a#b").unwrap();
    let mut state = HandlerState::default();
    state
        .sessions
        .create_session(session.clone(), size)
        .unwrap();
    state.ensure_live_window_link_occurrences();
    let mut mode = test_mode(24);
    mode.session_name = session.clone();
    mode.session_id = state.sessions.session(&session).unwrap().id();
    mode.key_format.clear();
    mode.tree_depth = TreeDepth::Session;
    for template in ["#{q/e/:session_name}", "#[default]#{q/e/:session_name}"] {
        mode.row_format = Some(template.to_owned());
        let build =
            super::super::mode_tree_tree_build::build_tree_items(&mode, &state, &[]).unwrap();
        assert_eq!(build.visible.len(), 1);
        assert!(build.items[&build.visible[0]].line.contains("a##b"));
        let row = displayed_row(&render_mode_tree_overlay(&state, &mode, &build), size, 0);
        let detail = row.strip_prefix("  ").expect("session-tree leaf padding");
        assert_eq!(detail, "a#b: a#b", "template {template:?}");
    }
}

#[tokio::test]
async fn program_status_tree_search_uses_literal_report_without_draw_guards() {
    let handler = RequestHandler::new();
    let name = SessionName::new("test").unwrap();
    let response = handler
        .handle(Request::NewSession(NewSessionRequest {
            session_name: name.clone(),
            detached: true,
            size: Some(TerminalSize { cols: 80, rows: 24 }),
            environment: None,
        }))
        .await;
    crate::session_fixture::assert_new_session(&response);
    let mut state = handler.state.lock().await;
    let session = state.sessions.session(&name).unwrap();
    let session_id = session.id();
    let pane_id = session.active_pane().unwrap().id();
    state
        .append_bytes_to_runtime_pane_transcript(
            &name,
            pane_id,
            b"\x1b]7501;state=done:title=I1tmZz1yZWRdQUxFUlQ=\x07",
        )
        .unwrap();
    state.ensure_live_window_link_occurrences();
    let mut mode = test_mode(24);
    mode.session_id = session_id;
    mode.row_format = Some("#[fg=green]#{pane_program_status_title}|TAIL".to_owned());
    mode.filter_text = Some("#[fg=red]ALERT".to_owned());
    let build = super::super::mode_tree_tree_build::build_tree_items(&mode, &state, &[]).unwrap();
    assert!(
        !build.visible.is_empty(),
        "literal search must retain the pane"
    );
    let pane = build.items.values().find(|item| item.depth == 2).unwrap();
    assert!(pane.search_text.contains("#[fg=red]ALERT|TAIL"));
    assert!(!pane.search_text.contains('\0'));
    mode.expanded.extend(build.items.keys().cloned());
    let build = super::super::mode_tree_tree_build::build_tree_items(&mode, &state, &[]).unwrap();
    let row_index = build
        .visible
        .iter()
        .position(|id| build.items[id].depth == 2)
        .unwrap();
    let row = displayed_row(
        &render_mode_tree_overlay(&state, &mode, &build),
        TerminalSize { cols: 80, rows: 24 },
        row_index,
    );
    assert!(row.contains("#[fg=red]ALERT|TAIL"), "{row:?}");
}
