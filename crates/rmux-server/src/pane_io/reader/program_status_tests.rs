use super::*;
use crate::pane_io::pane_output_channel;
use crate::pane_transcript::PaneTranscript;
use rmux_proto::{SessionName, TerminalSize};

#[test]
fn program_status_transition_batch_accepts_only_requests() {
    for report in [
        "state=working",
        "state=blocked",
        "state=idle",
        "state=done",
        "state=error",
        "state=clear",
    ] {
        let transcript = PaneTranscript::shared(10, TerminalSize { cols: 80, rows: 24 });
        let output = pane_output_channel();
        {
            let mut transcript = transcript.lock();
            transcript.observe_foreground_group(Some(100));
            transcript.append_bytes(b"\x1b]7501;state=done:app=retained\x07");
            transcript.observe_foreground_group(Some(200));
        }
        let retained = transcript.lock().program_status().clone();
        publish_pane_bytes_for_test(
            &transcript,
            &output,
            format!("\x1b]7501;{report}\x07").into_bytes(),
        );
        if report == "state=blocked" {
            let request = transcript.lock().program_status().summary().unwrap();
            assert_eq!(request.state.as_str(), "blocked");
            assert!(request.app.is_none());
        } else {
            assert_eq!(*transcript.lock().program_status(), retained, "{report}");
        }
        // Normal same-ID updates resume after the drain.
        transcript.lock().finish_program_status_drain();
        publish_pane_bytes_for_test(
            &transcript,
            &output,
            b"\x1b]7501;state=working:app=successor\x07".to_vec(),
        );
        assert_eq!(
            transcript
                .lock()
                .program_status()
                .summary()
                .unwrap()
                .app
                .as_deref(),
            Some("successor")
        );
    }
}

#[test]
fn program_status_transition_batch_does_not_observe_a_discarded_first_report() {
    let transcript = PaneTranscript::shared(10, TerminalSize { cols: 80, rows: 24 });
    let output = pane_output_channel();
    {
        let mut transcript = transcript.lock();
        transcript.observe_foreground_group(Some(100));
        transcript.observe_foreground_group(Some(200));
    }
    publish_pane_bytes_for_test(
        &transcript,
        &output,
        b"\x1b]7501;state=working:app=decoy\x07".to_vec(),
    );
    let transcript = transcript.lock();
    assert!(transcript.program_status().records().is_empty());
    assert!(!transcript.program_status().observed());
}

#[test]
fn program_status_eof_and_stale_generation_preserve_lifecycle() {
    let transcript = PaneTranscript::shared(100, TerminalSize { cols: 80, rows: 24 });
    let output = pane_output_channel();
    output.set_generation(1);
    let session = SessionName::new("status-generation").unwrap();
    let context = |generation| PanePublishContext {
        session_name: &session,
        pane_id: PaneId::new(1),
        transcript: &transcript,
        pane_output: &output,
        generation: Some(generation),
        pane_alert_callback: None,
        status_terminal: None,
        emit_no_bell_alert: false,
    };
    publish_pane_bytes(
        context(1),
        b"\x1b]7501;state=working\x07\x1b]7501;state=done:id=result\x07".to_vec(),
    );
    output.reset_generation(2);
    publish_pane_eof(&transcript, &output, Some(1));
    publish_pane_bytes(context(1), b"\x1b]7501;state=clear\x07".to_vec());
    assert_eq!(transcript.lock().program_status().records().len(), 2);
    publish_pane_eof(&transcript, &output, Some(2));
    publish_pane_bytes(context(2), b"\x1b]7501;state=blocked\x07".to_vec());
    let transcript = transcript.lock();
    assert_eq!(transcript.program_status().records().len(), 1);
    assert_eq!(
        transcript
            .program_status()
            .summary()
            .unwrap()
            .state
            .as_str(),
        "done"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn program_status_inline_and_blocking_batches_drain_before_new_reports() {
    assert_program_status_batches_drain_before_new_reports().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn program_status_multithread_batches_drain_before_new_reports() {
    assert_program_status_batches_drain_before_new_reports().await;
}

#[cfg(unix)]
async fn assert_program_status_batches_drain_before_new_reports() {
    for padding in [0, PANE_BLOCKING_PARSE_MIN_BYTES] {
        let transcript = PaneTranscript::shared(10, TerminalSize { cols: 80, rows: 24 });
        let output = pane_output_channel();
        output.set_generation(1);
        let pair = rmux_pty::PtyPair::open().unwrap();
        let context = || OwnedPanePublishContext {
            session_name: SessionName::new("status-batch").unwrap(),
            pane_id: PaneId::new(1),
            transcript: transcript.clone(),
            pane_output: output.clone(),
            generation: Some(1),
            pane_alert_callback: None,
            status_terminal: Some(pair.master().io().try_clone().unwrap()),
            emit_no_bell_alert: false,
        };
        let retained = {
            let mut transcript = transcript.lock();
            transcript.observe_foreground_group(Some(100));
            transcript.append_bytes(b"\x1b]7501;state=done:app=retained\x07");
            let retained = transcript.program_status().clone();
            transcript.observe_foreground_group(Some(200));
            retained
        };
        // The kernel queue is empty, but a reader-owned batch is still pending.
        // Its final report must be suppressed before the drain can be released.
        let mut bytes = vec![b'x'; padding];
        bytes.extend_from_slice(b"\x1b]7501;state=working\x07\x1b]7501;state=done\x07\x1b]7501;state=error\x07\x1b]7501;state=clear\x07");
        publish_pane_bytes_without_blocking_runtime(context(), bytes, true)
            .await
            .unwrap()
            .unwrap();
        {
            let transcript = transcript.lock();
            assert_eq!(*transcript.program_status(), retained);
            assert!(!transcript.program_status_transition_pending());
        }
        publish_pane_bytes_without_blocking_runtime(
            context(),
            b"\x1b]7501;state=working\x07".to_vec(),
            true,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(transcript.lock().program_status().records().len(), 1);

        transcript.lock().observe_foreground_group(Some(300));
        // A nonempty kernel queue keeps suppression armed even after a complete
        // reader-owned batch. Only draining it AND the parser can release it.
        assert_eq!(rustix::io::write(pair.slave(), b"queued").unwrap(), 6);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        // Darwin can report FIONREAD == 0 while the master is readable.
        // Observe readiness without consuming the queued bytes.
        let mut fds = [rustix::event::PollFd::new(
            pair.master().io(),
            rustix::event::PollFlags::IN,
        )];
        let no_wait = rustix::event::Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        while rustix::event::poll(&mut fds, Some(&no_wait)).unwrap() == 0 {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(fds[0].revents(), rustix::event::PollFlags::IN);
        publish_pane_bytes_without_blocking_runtime(
            context(),
            b"\x1b]7501;state=error\x07".to_vec(),
            true,
        )
        .await
        .unwrap()
        .unwrap();
        assert!(transcript.lock().program_status_transition_pending());
        let mut queued = [0; 32];
        assert_eq!(
            rustix::io::read(pair.master().io(), &mut queued).unwrap(),
            6
        );
        assert_eq!(&queued[..6], b"queued");
        assert_eq!(rustix::event::poll(&mut fds, Some(&no_wait)).unwrap(), 0);
        publish_pane_bytes_without_blocking_runtime(
            context(),
            b"\x1b]7501;state=do".to_vec(),
            true,
        )
        .await
        .unwrap()
        .unwrap();
        assert!(transcript.lock().program_status_transition_pending());
        publish_pane_bytes_without_blocking_runtime(context(), b"ne\x07".to_vec(), true)
            .await
            .unwrap()
            .unwrap();
        let transcript = transcript.lock();
        assert!(transcript.program_status().records().is_empty());
        assert!(!transcript.program_status_transition_pending());
    }
}

#[cfg(test)]
mod program_status_matrix {
    use crate::pane_transcript::PaneTranscript;
    use rmux_proto::TerminalSize;

    #[cfg(unix)]
    const QUESTION: &str = "\x1b]7501;state=blocked:app=new:kind=question:msg=T0s/\x1b\\";

    fn handoff(fragment: &[u8]) -> PaneTranscript {
        let mut t = PaneTranscript::new(10, TerminalSize { cols: 80, rows: 24 });
        t.observe_foreground_group(Some(100));
        t.append_bytes(b"\x1b]7501;state=done:id=saved\x07");
        t.append_bytes(fragment);
        t.observe_foreground_group(Some(200));
        t
    }

    #[cfg(unix)]
    #[test]
    fn shell_epochs_expire_only_active_records_at_ordered_boundaries() {
        for end in ["\x07", "\x1b\\"] {
            let mut t = handoff(b"");
            t.finish_program_status_drain();
            t.append_bytes(b"\x1b]7501;state=error:id=failed\x07");
            for mark in ["A", "C;aid=1", "D;7", "A", "C", "D"] {
                t.append_bytes(QUESTION.as_bytes());
                t.append_bytes(
                    b"\x1b]7501;state=working:id=work\x07\x1b]7501;state=idle:id=idle\x07",
                );
                assert_eq!(t.program_status().records().len(), 5);
                let bytes = format!("\x1b]133;{mark}{end}");
                let (last, head) = bytes.as_bytes().split_last().unwrap();
                t.append_bytes(head);
                assert_eq!(t.program_status().records().len(), 5);
                t.append_bytes(&[*last]);
                let records = t.program_status().records();
                assert_eq!(records.len(), 2, "{mark}");
                assert_eq!(records[0].id, "saved");
                assert_eq!(records[1].id, "failed");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn shell_epochs_finish_command_after_ris() {
        for finish in ["D", "D;0", "D;255"] {
            for end in ["\x07", "\x1b\\"] {
                let mut t = handoff(b"\x1b]133;A\x07\x1b]133;C\x07");
                t.finish_program_status_drain();
                t.append_bytes(b"\x1bc");
                assert!(!t.program_status().observed());
                assert!(t.program_status().records().is_empty());
                t.append_bytes(b"\x1b]7501;state=blocked:kind=question:id=q\x07");
                let mark = format!("\x1b]133;{finish}{end}");
                let (last, head) = mark.as_bytes().split_last().unwrap();
                t.append_bytes(head);
                assert_eq!(t.program_status().summary().unwrap().id, "q");
                t.append_bytes(&[*last]);
                assert!(t.program_status().records().is_empty(), "{finish}");
                t.append_bytes(QUESTION.as_bytes());
                t.append_bytes(mark.as_bytes());
                assert_eq!(
                    t.program_status().summary().unwrap().state.as_str(),
                    "blocked"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn shell_epochs_require_valid_order_and_reset_prompt_on_ris() {
        for (prefix, ignored) in [
            ("", "C"),
            ("A", "D;0"),
            ("A", "Cbad"),
            ("A\x07\x1b]133;C", "C"),
            ("A\x07\x1b]133;C", "D;bad"),
            ("A\x07\x1b]133;C", "D;256"),
            ("A\x07\x1bc", "C"),
            ("A\x07\x1bc", "D"),
            ("A\x07\x1b]133;C\x07\x1bc", "D;bad"),
        ] {
            let mut t = handoff(b"");
            t.finish_program_status_drain();
            t.append_bytes(format!("\x1b]133;{prefix}\x07{QUESTION}").as_bytes());
            t.append_bytes(format!("\x1b]133;{ignored}\x07").as_bytes());
            assert_eq!(
                t.program_status().summary().unwrap().message.as_deref(),
                Some("OK?")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn program_status_cancelled_marks_cannot_retire_a_request() {
        for (prefix, mark) in [
            ("", "A"),
            ("\x1b]133;A\x07", "C"),
            ("\x1b]133;A\x07\x1b]133;C\x07", "D;0"),
        ] {
            for invalid in ["\x18", "\x1a", "\x1bX", "\x1b\x18"] {
                let mut t = handoff(prefix.as_bytes());
                t.append_pty_bytes_with_effects(QUESTION.as_bytes(), None);
                let saved = t.program_status().clone();
                assert_eq!(saved.summary().unwrap().state.as_str(), "blocked");
                t.append_pty_bytes_with_effects(
                    format!("\x1b]133;{mark}{invalid}").as_bytes(),
                    Some(0),
                );
                assert_eq!(t.program_status(), &saved);
            }
        }
    }

    #[test]
    fn program_status_requests_survive_every_handoff_split_with_or_without_c() {
        for end in ["\x07", "\x1b\\"] {
            for mark in ["", "\x1b]133;C\x07", "\x1b]133;C\x1b\\"] {
                for kind in ["question", "auth", "permission"] {
                    let request =
                        format!("\x1b]7501;state=working:kind={kind}:id=ask:state=blocked{end}");
                    let bytes = format!("{mark}{request}");
                    for split in 0..bytes.len() {
                        for boundary in [None, Some(0)] {
                            let mut t = handoff(b"\x1b]133;A\x07");
                            let (left, right) = bytes.as_bytes().split_at(split);
                            t.append_pty_bytes_with_effects(left, None);
                            assert_eq!(t.program_status().records().len(), 1);
                            t.append_pty_bytes_with_effects(right, boundary);
                            let records = t.program_status().records();
                            assert_eq!(records.len(), 2, "{mark:?} at {split}, {boundary:?}");
                            assert_eq!(records[0].id, "saved");
                            assert_eq!(records[1].kind.as_deref(), Some(kind));
                        }
                    }
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn program_status_question_published_before_tcsetpgrp_survives_the_handoff() {
        for at_display in [true, false] {
            let mut t = PaneTranscript::new(10, TerminalSize { cols: 80, rows: 24 });
            t.observe_publication_group(Some(100));
            t.append_pty_bytes_with_effects(
                b"\x1b]7501;state=blocked:kind=question:id=q\x07",
                Some(0),
            );
            // The child can write with TOSTOP off before becoming foreground.
            t.observe_foreground_group(Some(100));
            if at_display {
                t.observe_foreground_group(Some(200));
            } else {
                t.observe_publication_group(Some(200));
                t.append_pty_bytes_with_effects(b"output", Some(0));
            }
            t.observe_foreground_group(Some(200));
            assert_eq!(t.program_status().summary().unwrap().id, "q");
            t.observe_foreground_group(Some(100));
            assert!(t.program_status().records().is_empty());
        }
    }

    #[cfg(unix)]
    #[test]
    fn program_status_missing_publication_probe_does_not_expire_question_at_display() {
        let mut t = handoff(b"");
        t.observe_publication_group(None);
        t.append_pty_bytes_with_effects(QUESTION.as_bytes(), None);
        t.finish_program_status_drain();
        t.observe_foreground_group(Some(300));
        assert_eq!(
            t.program_status().summary().unwrap().state.as_str(),
            "blocked"
        );
        t.observe_foreground_group(None);
        t.observe_foreground_group(Some(400));
        assert_eq!(t.program_status().summary().unwrap().id, "saved");
    }

    #[cfg(unix)]
    #[test]
    fn program_status_epochs_expire_preceding_report_and_keep_successor_in_one_feed() {
        for mark in ["A", "C", "D;0"] {
            for end in ["\x07", "\x1b\\"] {
                let prefix = if mark == "C" {
                    "\x1b]133;A\x07"
                } else {
                    "\x1b]133;A\x07\x1b]133;C\x07"
                };
                let wire =
                    format!("\x1b]7501;state=blocked:id=old{end}\x1b]133;{mark}{end}{QUESTION}");
                for split in 0..=wire.len() {
                    let mut t = handoff(prefix.as_bytes());
                    t.append_pty_bytes_with_effects(wire.as_bytes(), Some(split));
                    let records = t.program_status().records();
                    assert_eq!(records.len(), 2, "{mark}/{split}");
                    assert_eq!(records[0].id, "saved");
                    assert_eq!(records[1].message.as_deref(), Some("OK?"));
                }
            }
        }
    }

    #[test]
    fn handoff_fragment_does_not_authorize_a_mutation_or_swallow_the_next_request() {
        for end in ["\x07", "\x1b\\"] {
            for state in ["clear", "error", "done", "working", "?"] {
                let body = if state == "?" {
                    state.to_owned()
                } else {
                    format!("state={state}:app=old")
                };
                let old = format!("\x1b]7501;{body}{end}");
                let request = format!("\x1b]7501;state=blocked:id=ask{end}");
                for split in 1..old.len() {
                    let mut pane = PaneTranscript::new(10, TerminalSize { cols: 80, rows: 8 });
                    pane.observe_foreground_group(Some(1));
                    pane.append_bytes(b"\x1b]7501;state=done:app=saved\x07");
                    pane.append_bytes(&old.as_bytes()[..split]);
                    pane.observe_foreground_group(Some(2));
                    let bytes = format!("{}{}", &old[split..], request);
                    let effects = pane.append_pty_bytes_with_effects(bytes.as_bytes(), Some(0));
                    assert_eq!(!effects.replies.is_empty(), state == "?");
                    let records = pane.program_status().records();
                    assert_eq!(records.len(), 2, "{old:?} split at {split}");
                    assert_eq!(records[0].app.as_deref(), Some("saved"));
                    assert_eq!(records[1].id, "ask");
                    assert_eq!(records[1].state.as_str(), "blocked");
                }
            }
        }
    }

    #[test]
    fn retained_results_survive_ambiguous_reports_and_negotiation_bel_st() {
        for end in ["\x07", "\x1b\\"] {
            for previous in ["done", "error"] {
                for state in [
                    "working",
                    "blocked:state=clear",
                    "idle",
                    "done",
                    "error",
                    "clear",
                ] {
                    let mut t = PaneTranscript::new(10, TerminalSize { cols: 80, rows: 24 });
                    t.observe_foreground_group(Some(100));
                    t.append_bytes(
                        format!("\x1b]7501;state={previous}:app=retained{end}").as_bytes(),
                    );
                    let retained = t.program_status().clone();
                    t.observe_foreground_group(Some(200));
                    t.observe_foreground_group(None);
                    t.observe_foreground_group(Some(0));
                    t.observe_foreground_group(Some(200));
                    let reply = t.append_bytes_and_take_replies(
                        format!("\x1b]7501;?{end}\x1b]7501;state={state}{end}").as_bytes(),
                    );
                    assert!(!reply.replies.is_empty());
                    assert!(t.program_status_transition_pending());
                    assert_eq!(*t.program_status(), retained, "{previous}/{state}");
                    t.finish_program_status_drain();
                    assert!(!t.program_status_transition_pending());
                    t.append_bytes(
                        format!("\x1b]7501;state=working:app=successor{end}").as_bytes(),
                    );
                    assert_eq!(
                        t.program_status().summary().unwrap().app.as_deref(),
                        Some("successor")
                    );
                }
            }
        }
    }

    #[test]
    fn reset_keeps_suppression_and_fragment_keeps_drain_pending() {
        let mut t = PaneTranscript::new(10, TerminalSize { cols: 80, rows: 24 });
        t.observe_foreground_group(Some(100));
        t.observe_foreground_group(Some(200));
        t.reset_terminal_state();
        t.append_bytes(b"\x1b]7501;state=do");
        t.finish_program_status_drain();
        assert!(t.program_status_transition_pending());
        t.append_bytes(b"ne\x07");
        assert!(!t.program_status().observed());
        assert!(t.program_status().records().is_empty());
        t.finish_program_status_drain();
        t.append_bytes(b"\x1b]7501;state=error\x07");
        assert_eq!(t.program_status().records().len(), 1);
        t.expire_program_status();
        t.append_bytes(b"\x1b]7501;state=done:id=tail\x07");
        assert_eq!(t.program_status().records().len(), 2);
    }
}
