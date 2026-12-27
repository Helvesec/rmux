use rmux_proto::TerminalSize;

use crate::{GridRenderOptions, ScreenCaptureRange, TerminalScreen};

fn capture(screen: &crate::Screen) -> Vec<u8> {
    screen.capture_transcript(ScreenCaptureRange::default(), GridRenderOptions::default())
}

#[test]
fn fragmented_synchronized_output_keeps_one_stable_presentation_until_release() {
    let mut terminal = TerminalScreen::new(TerminalSize { cols: 48, rows: 4 }, 100);
    terminal.feed(b"\x1b[2J\x1b[HSTABLE_BEFORE_SYNC");

    terminal.feed(b"\x1b[?20");
    terminal.feed(b"26h\x1b[2J\x1b[HPAUSED_PARTIAL_ONLY");

    assert!(terminal.synchronized_output_active());
    assert!(capture(terminal.screen())
        .windows(b"PAUSED_PARTIAL_ONLY".len())
        .any(|window| window == b"PAUSED_PARTIAL_ONLY"));
    assert!(capture(terminal.presentation_screen())
        .windows(b"STABLE_BEFORE_SYNC".len())
        .any(|window| window == b"STABLE_BEFORE_SYNC"));

    terminal.feed(b"\x1b[2J\x1b[HPAUSED_FINAL\x1b[?20");
    assert!(capture(terminal.presentation_screen())
        .windows(b"STABLE_BEFORE_SYNC".len())
        .any(|window| window == b"STABLE_BEFORE_SYNC"));
    terminal.feed(b"26l");

    assert!(!terminal.synchronized_output_active());
    let released = capture(terminal.presentation_screen());
    assert!(released
        .windows(b"PAUSED_FINAL".len())
        .any(|window| window == b"PAUSED_FINAL"));
    assert!(!released
        .windows(b"PAUSED_PARTIAL_ONLY".len())
        .any(|window| window == b"PAUSED_PARTIAL_ONLY"));
}

#[test]
fn resize_updates_stable_and_pending_synchronized_screens() {
    let mut terminal = TerminalScreen::new(TerminalSize { cols: 24, rows: 3 }, 100);
    terminal.feed(b"STABLE\x1b[?2026h\x1b[2J\x1b[HPENDING");

    terminal.resize(TerminalSize { cols: 12, rows: 2 });

    assert_eq!(
        terminal.presentation_screen().size(),
        TerminalSize { cols: 12, rows: 2 }
    );
    assert_eq!(terminal.screen().size(), TerminalSize { cols: 12, rows: 2 });
    assert!(capture(terminal.presentation_screen())
        .windows(b"STABLE".len())
        .any(|window| window == b"STABLE"));
    assert!(!capture(terminal.presentation_screen())
        .windows(b"PENDING".len())
        .any(|window| window == b"PENDING"));

    terminal.feed(b"\x1b[?2026l");
    assert!(capture(terminal.presentation_screen())
        .windows(b"PENDING".len())
        .any(|window| window == b"PENDING"));
}

#[test]
fn ris_preserves_cursor_shape_but_returns_it_to_steady() {
    for (blinking, steady) in [(1, 2), (3, 4), (5, 6)] {
        let mut terminal = TerminalScreen::new(TerminalSize { cols: 24, rows: 3 }, 100);
        terminal.feed(format!("\x1b[{blinking} q\x1bc").as_bytes());

        assert_eq!(
            terminal.screen().resolved_cursor_style(),
            steady,
            "RIS must retain shape and reset blink for DECSCUSR {blinking}"
        );
    }
}

mod conpty_tests {
    //! Derived system ConPTY build 26200 fixtures with neutralized OSC titles.
    //! Control bytes and lengths match the originals; native qualification is separate.
    use super::TerminalScreen;
    use crate::{GridRenderOptions, ScreenCaptureRange};
    use rmux_proto::TerminalSize;

    const ESC_K: &[u8] = include_bytes!("fixtures/conpty-esc-k.bin");
    const DA: &[u8] = include_bytes!("fixtures/conpty-da.bin");

    fn terminal(conpty: bool, enabled: bool) -> TerminalScreen {
        let mut terminal = TerminalScreen::new(
            TerminalSize {
                cols: 240,
                rows: 24,
            },
            100,
        );
        terminal.set_allow_rename(enabled);
        if conpty {
            terminal.set_system_conpty_output(true);
        }
        terminal
    }

    fn visible(terminal: &TerminalScreen, marker: &[u8]) -> bool {
        terminal
            .screen()
            .capture_transcript(ScreenCaptureRange::default(), GridRenderOptions::default())
            .windows(marker.len())
            .any(|part| part == marker)
    }

    #[test]
    fn conpty_exact_derived_esc_k_preserves_output_at_every_split() {
        assert_eq!(ESC_K.len(), 228);
        for enabled in [false, true] {
            for split in 0..=ESC_K.len() {
                let mut terminal = terminal(true, enabled);
                terminal.feed(&ESC_K[..split]);
                terminal.feed(&ESC_K[split..]);
                assert!(
                    visible(&terminal, b"AA-DONE"),
                    "split={split}, allow-rename={enabled}"
                );
                assert!(terminal.pending_bytes().is_empty());
                assert!(terminal.take_window_rename_requests().is_empty());
            }
        }
    }

    #[test]
    fn conpty_exact_derived_da_preserves_markers_without_parser_replies() {
        assert_eq!(DA.len(), 233);
        for split in 0..=DA.len() {
            let mut terminal = terminal(true, true);
            terminal.feed(&DA[..split]);
            terminal.feed(&DA[split..]);
            assert!(visible(&terminal, b"DA-BEGINDA-END"));
            assert!(
                terminal.take_replies().is_empty(),
                "ConPTY consumed DA upstream"
            );
        }
    }

    #[test]
    fn conpty_profile_survives_parser_resets_and_bytewise_feeds() {
        let mut terminal = terminal(true, true);
        for _ in 0..2 {
            terminal.reset_parser();
            terminal.parser.reset_to_ground();
            terminal.ground_timer_expired();
            for byte in ESC_K {
                terminal.feed(std::slice::from_ref(byte));
            }
            assert!(visible(&terminal, b"AA-DONE"));
            assert!(terminal.pending_bytes().is_empty());
        }
    }

    #[test]
    fn portable_parser_keeps_rename_strings_and_other_conpty_controls_work() {
        let mut portable = terminal(false, true);
        portable.feed(b"\x1bkname\x1b\\VISIBLE");
        assert_eq!(portable.take_window_rename_requests(), ["name"]);
        assert!(visible(&portable, b"VISIBLE"));
        // The exact malformed capture establishes the pre-fix loss independently
        // of the Windows transport profile: portable ESC k still waits for ST.
        let mut portable = terminal(false, true);
        portable.feed(ESC_K);
        assert!(!visible(&portable, b"AA-DONE"));

        let mut replacement = terminal(true, true);
        replacement.set_system_conpty_output(false);
        replacement.feed(b"\x1bknew-backend\x1b\\");
        assert_eq!(replacement.take_window_rename_requests(), ["new-backend"]);

        let mut conpty = terminal(true, true);
        conpty.feed(b"\x1b]2;title\x07\x1b[31mRED\x1b[0m\x1b[c");
        assert_eq!(conpty.screen().title(), "title");
        assert!(visible(&conpty, b"RED"));
        assert!(
            !conpty.take_replies().is_empty(),
            "DA still works when forwarded"
        );
    }
}

mod program_status_termination_tests {
    use super::TerminalScreen;
    use rmux_proto::TerminalSize;

    fn terminal() -> TerminalScreen {
        TerminalScreen::new(TerminalSize { cols: 80, rows: 24 }, 10)
    }

    #[test]
    fn program_status_cancelled_or_incomplete_sequences_have_no_effect() {
        for ending in [
            b"\x18".as_slice(),
            b"\x1a",
            b"\x1bX",
            b"\x1b",
            b"\x1b\x18",
            b"\x1b\x1a",
        ] {
            for body in ["state=done:app=invalid", "state=clear", "?"] {
                let mut t = terminal();
                t.feed(b"\x1b]7501;state=working:app=original\x07");
                let before = t.screen().program_status().clone();
                t.feed(format!("\x1b]7501;{body}").as_bytes());
                t.feed(ending);
                assert_eq!(t.screen().program_status(), &before, "{body} {ending:?}");
                assert!(t.take_replies().is_empty(), "{body} {ending:?}");
            }
        }
    }

    #[test]
    fn program_status_complete_terminators_work_at_every_fragment_boundary() {
        for ending in ["\x07", "\x1b\\"] {
            for body in ["state=blocked:app=first", "?"] {
                let bytes = format!("\x1b]7501;{body}{ending}").into_bytes();
                for split in 0..=bytes.len() {
                    let mut t = terminal();
                    t.feed(&bytes[..split]);
                    if split < bytes.len() {
                        assert!(!t.screen().program_status().observed(), "split {split}");
                        assert!(t.take_replies().is_empty(), "split {split}");
                    }
                    t.feed(&bytes[split..]);
                    if body == "?" {
                        let reply = "\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth";
                        assert_eq!(t.take_replies(), format!("{reply}{ending}").as_bytes());
                        assert!(!t.screen().program_status().observed());
                    } else {
                        let status = t.screen().program_status();
                        assert!(status.observed());
                        assert_eq!(status.records().len(), 1);
                        assert_eq!(status.records()[0].state.as_str(), "blocked");
                        assert_eq!(status.records()[0].app.as_deref(), Some("first"));
                        assert!(t.take_replies().is_empty());
                    }
                    assert!(t.pending_bytes().is_empty());
                }
            }
        }
    }

    #[test]
    fn program_status_pending_st_is_cancelled_by_ground_timeout() {
        for body in ["state=done", "?"] {
            let mut t = terminal();
            t.feed(format!("\x1b]7501;{body}\x1b").as_bytes());
            assert!(t.ground_timer_active());
            t.ground_timer_expired();
            t.feed(b"\\");
            assert!(!t.screen().program_status().observed());
            assert!(t.take_replies().is_empty());
        }
    }

    #[test]
    fn program_status_reset_drops_pending_st_and_allows_next_report() {
        for body in ["state=done", "state=clear", "?"] {
            for reset_parser in [false, true] {
                let mut t = terminal();
                t.feed(b"\x1b]7501;state=working:app=original\x07");
                let before = t.screen().program_status().clone();
                t.feed(format!("\x1b]7501;{body}\x1b").as_bytes());
                if reset_parser {
                    t.reset_parser();
                } else {
                    t.ground_timer_expired();
                }
                t.feed(b"\\");
                assert_eq!(t.screen().program_status(), &before);
                assert!(t.take_replies().is_empty());
                assert!(!t.ground_timer_active());
                assert!(t.pending_bytes().is_empty());
                t.feed(b"\x1b]7501;state=done:app=next\x1b\\");
                assert_eq!(
                    t.screen().program_status().records()[0].app.as_deref(),
                    Some("next")
                );
            }
        }
    }

    #[test]
    fn program_status_sequence_cap_includes_padded_prefix_and_full_terminator() {
        // Capability queries bypass report validation: vary only numeric prefix padding.
        for ending in ["\x07", "\x1b\\"] {
            for size in [4096, 4097] {
                let padding = size - (b"\x1b]7501;?".len() + ending.len());
                let bytes = format!("\x1b]{}7501;?{ending}", "0".repeat(padding)).into_bytes();
                assert_eq!(bytes.len(), size);
                let mut t = terminal();
                for byte in &bytes {
                    t.feed(std::slice::from_ref(byte));
                }
                assert_eq!(!t.take_replies().is_empty(), size == 4096);
                assert!(!t.screen().program_status().observed());
                assert!(t.pending_bytes().is_empty());
                assert!(!t.ground_timer_active());
            }
        }
    }

    #[test]
    fn program_status_pending_st_preserves_following_shell_mark_and_title() {
        let mut t = terminal();
        t.feed(b"\x1b]7501;state=working\x1b");
        assert!(!t.screen().program_status().observed());
        t.feed(b"\\\x1b]133;A\x1b");
        assert_eq!(t.screen().program_status().records().len(), 1);
        assert!(t.ground_timer_active());
        t.feed(b"\\\x1b]2;title\x07");
        assert!(t.screen().program_status().records().is_empty());
        assert!(t.screen().program_status().observed());
        assert_eq!(t.screen().title(), "title");
        t.feed(b"\x1b]7501;state=error\x1b]2;next\x07");
        assert!(t.screen().program_status().records().is_empty());
        assert_eq!(t.screen().title(), "next");
        assert!(t.pending_bytes().is_empty());
        assert!(!t.ground_timer_active());
    }

    #[test]
    fn program_status_query_colour_feed_preserves_atomic_termination_in_both_profiles() {
        for conpty in [false, true] {
            let mut t = terminal();
            t.set_system_conpty_output(conpty);
            t.feed_with_query_colours(b"\x1b]7501;state=done\x1b", [None, None]);
            assert!(!t.screen().program_status().observed());
            assert!(t.ground_timer_active());
            t.feed_with_query_colours(b"\\\x1b]7501;?\x1b", [None, None]);
            assert!(t.screen().program_status().observed());
            assert!(t.take_replies().is_empty());
            t.feed_with_query_colours(b"\\", [None, None]);
            assert!(t.take_replies().ends_with(b"\x1b\\"));
            let before = t.screen().program_status().clone();
            t.feed_with_query_colours(b"\x1b]7501;state=clear\x18", [None, None]);
            assert_eq!(t.screen().program_status(), &before);
            assert!(!t.ground_timer_active());
            assert!(t.pending_bytes().is_empty());
        }
    }
}

#[test]
fn winops_default_pixels_match_tmux_37b_at_every_fragment_boundary() {
    // Native detached tmux 3.7b, private socket, no configuration or client pixels.
    let cases: &[(&[u8], &[u8])] = &[
        (b"\x1b[16t", b"\x1b[6;32;16t"),
        (b"\x1b[14t", b"\x1b[4;768;1280t"),
        (b"\x1b[18t", b"\x1b[8;24;80t"),
        (b"\x1b[19t", b"\x1b[9;24;80t"),
        (b"\x1b[16t\x1b[14t", b"\x1b[6;32;16t\x1b[4;768;1280t"),
        (
            b"\x1b[16;14;18;19t",
            b"\x1b[6;32;16t\x1b[4;768;1280t\x1b[8;24;80t\x1b[9;24;80t",
        ),
        (
            b"\x1b[8;40;120;16;14;18t",
            b"\x1b[6;32;16t\x1b[4;768;1280t\x1b[8;24;80t",
        ),
    ];
    for conpty in [false, true] {
        for &(query, expected) in cases {
            for split in 0..=query.len() {
                let mut terminal = TerminalScreen::new(TerminalSize::new(80, 24), 0);
                terminal.set_system_conpty_output(conpty);
                terminal.feed(&query[..split]);
                terminal.feed(&query[split..]);
                assert_eq!(
                    terminal.take_replies(),
                    expected,
                    "{query:?}, {split}, {conpty}"
                );
                assert!(terminal.take_replies().is_empty());
            }
        }
    }
}

#[test]
fn winops_pixels_follow_resize_and_client_geometry_removal() {
    let mut terminal = TerminalScreen::new(TerminalSize::new(80, 24), 0);
    terminal.resize(TerminalSize::new(97, 31));
    terminal.feed(b"\x1b[16t\x1b[14t\x1b[18t\x1b[19t");
    assert_eq!(
        terminal.take_replies(),
        b"\x1b[6;32;16t\x1b[4;992;1552t\x1b[8;31;97t\x1b[9;31;97t"
    );
    terminal
        .screen_mut()
        .set_cell_pixels(Some(rmux_proto::TerminalPixels::new(10, 20)));
    terminal.feed(b"\x1b[16t\x1b[14t");
    assert_eq!(terminal.take_replies(), b"\x1b[6;20;10t\x1b[4;620;970t");
    terminal.screen_mut().set_cell_pixels(None);
    terminal.feed(b"\x1b[16t\x1b[14t");
    assert_eq!(terminal.take_replies(), b"\x1b[6;32;16t\x1b[4;992;1552t");
}
