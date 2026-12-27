use std::collections::VecDeque;
use std::future::pending;
use std::io;
use std::sync::atomic::AtomicUsize;

use rmux_core::{events::OutputCursorItem, TerminalPassthrough};
use rmux_proto::AttachMessage;
use tokio::sync::mpsc;

use super::attach_control::{release_attach_control_backlog, AttachControl, QueuedAttachTarget};
use super::attach_transport::AttachTransport;
use super::deferred_passthrough::{
    clear_deferred_passthroughs_if_target_changed, take_passthrough_frame_for_client,
    DeferredPassthroughQueue, PaneOutputGeneration,
};
use super::exit_log::AttachExitReason;
use super::persistent_overlay::{
    accept_persistent_overlay_state, advance_persistent_overlay_state, clear_then_base_frame,
    defer_persistent_clear, discard_stale_persistent_overlays, is_stale_persistent_switch,
    persistent_overlay_replacement_pending, popup_frame_delta,
    replacement_persistent_overlay_frame, switch_requires_screen_clear,
    take_pending_persistent_overlay_for_state, undelivered_client_title_bytes,
    update_persistent_overlay_cache, CachedPersistentOverlay,
};
use super::refresh_scheduler::AttachRefreshScheduler;
use super::types::{AttachTarget, OpenAttachTarget, OverlayFrame};
use super::wire::{
    emit_attach_bytes, emit_attach_message, emit_attach_stop, emit_detached_attach_stop,
    emit_render_frame, open_attach_target,
};

mod pending_attach_input;
pub(super) use pending_attach_input::PendingAttachInputState;

pub(super) fn preserves_live_output(
    current_target: &OpenAttachTarget,
    next_target: &AttachTarget,
) -> bool {
    // Deliberately the plain-refresh predicate, not the coalescible one: a
    // frame carrying OSC 0 is kept out of the queue's replaceable slot, but it
    // still re-renders the same pane, so the live passthroughs buffered behind
    // it must survive rather than be dropped as if the pane had changed.
    next_target.is_plain_render_refresh()
        && current_target
            .pane_output
            .as_ref()
            .is_some_and(|current_output| {
                current_output.shares_pane_source_with(&next_target.pane_output)
            })
}

pub(super) fn should_emit_overlay(
    render_generation: u64,
    current_overlay_generation: &mut u64,
    overlay: &OverlayFrame,
) -> bool {
    if overlay.render_generation < render_generation {
        return false;
    }
    if overlay.overlay_generation < *current_overlay_generation {
        return false;
    }

    *current_overlay_generation = overlay.overlay_generation;
    true
}

pub(super) async fn recv_attach_control(
    deferred_controls: &mut VecDeque<AttachControl>,
    control_rx: Option<&mut mpsc::UnboundedReceiver<AttachControl>>,
    control_backlog: &AtomicUsize,
) -> Option<AttachControl> {
    if let Some(control) = deferred_controls.pop_front() {
        return Some(control);
    }
    match control_rx {
        Some(control_rx) => {
            let control = control_rx.recv().await;
            if let Some(control) = control.as_ref() {
                release_attach_control_backlog(control_backlog, control.received_backlog_units());
            }
            control.map(AttachControl::materialize_received)
        }
        None => pending().await,
    }
}

pub(super) fn try_recv_attach_control(
    control_rx: &mut mpsc::UnboundedReceiver<AttachControl>,
    control_backlog: &AtomicUsize,
) -> Result<AttachControl, mpsc::error::TryRecvError> {
    let control = control_rx.try_recv()?;
    release_attach_control_backlog(control_backlog, control.received_backlog_units());
    Ok(control.materialize_received())
}

pub(super) fn coalesce_render_switches(
    target: QueuedAttachTarget,
    deferred_controls: &mut VecDeque<AttachControl>,
    mut control_rx: Option<&mut mpsc::UnboundedReceiver<AttachControl>>,
    control_backlog: &AtomicUsize,
) -> (Box<AttachTarget>, u64) {
    let (mut target, mut switch_count) = target.into_target_with_count();
    if !target.is_coalescible_render_refresh() {
        return (target, switch_count);
    }

    while deferred_controls
        .front()
        .is_some_and(AttachControl::is_coalescible_render_switch)
    {
        let Some(AttachControl::Switch(next_target)) = deferred_controls.pop_front() else {
            unreachable!("front was checked as a coalescible switch");
        };
        let (next_target, next_switch_count) = next_target.into_target_with_count();
        target = next_target;
        switch_count = switch_count.saturating_add(next_switch_count);
    }

    let Some(control_rx) = control_rx.as_mut() else {
        return (target, switch_count);
    };
    loop {
        match try_recv_attach_control(control_rx, control_backlog) {
            Ok(AttachControl::Switch(next_target))
                if next_target.is_coalescible_render_refresh() =>
            {
                let (next_target, next_switch_count) = next_target.into_target_with_count();
                target = next_target;
                switch_count = switch_count.saturating_add(next_switch_count);
            }
            Ok(control) => {
                deferred_controls.push_back(control);
                break;
            }
            Err(mpsc::error::TryRecvError::Empty | mpsc::error::TryRecvError::Disconnected) => {
                break;
            }
        }
    }

    (target, switch_count)
}

pub(super) async fn switch_attach_target(
    stream: &AttachTransport,
    current_target: &mut OpenAttachTarget,
    next_target: AttachTarget,
    clear_from_persistent_overlay: bool,
    replacement_frame: Option<&[u8]>,
) -> io::Result<()> {
    let previous_terminal = current_target.outer_terminal.clone();
    let previous_cursor_style = current_target.cursor_style;
    let render_stream = current_target.render_stream;
    *current_target = open_attach_target(next_target, render_stream)?;
    emit_attach_bytes(
        stream,
        &current_target
            .outer_terminal
            .transition_sequence_from(&previous_terminal),
    )
    .await?;
    if let Some(sequence) = current_target
        .outer_terminal
        .render_cursor_state_transition(Some(previous_cursor_style), current_target.cursor_style)
    {
        emit_attach_bytes(stream, sequence.as_bytes()).await?;
    }
    if let Some(overlay_frame) = replacement_frame {
        let mut frame = Vec::with_capacity(current_target.render_frame.len() + overlay_frame.len());
        frame.extend_from_slice(&current_target.render_frame);
        frame.extend_from_slice(overlay_frame);
        emit_render_frame(stream, &current_target.outer_terminal, &frame).await
    } else if clear_from_persistent_overlay {
        let frame = clear_then_base_frame(current_target);
        emit_render_frame(stream, &current_target.outer_terminal, &frame).await
    } else {
        emit_render_frame(
            stream,
            &current_target.outer_terminal,
            &current_target.render_frame,
        )
        .await
    }
}

pub(super) enum PendingAttachAction {
    Exit(PendingAttachExit),
    Continue {
        target_changed: bool,
    },
    InteractiveInput,
    Refresh {
        target_changed: bool,
        source_invalidated: bool,
    },
    Write,
}

pub(super) struct PendingAttachExit {
    pub(super) reason: AttachExitReason,
    pub(super) drop_pending_output: bool,
    pub(super) snapshot_covered_output_before_sequence: Option<u64>,
}

/// `deferred_passthroughs` and `pane_refresh` are the attach loop's own queue
/// and refresh deadline. A switch handled here can retain positioned work
/// exactly like the loop's other dispatch sites, so it must go through the same
/// owner rather than emitting passthroughs of its own.
#[allow(clippy::too_many_arguments)]
pub(super) async fn apply_pending_attach_controls(
    deferred_controls: &mut VecDeque<AttachControl>,
    attach_controls: Option<&mut mpsc::UnboundedReceiver<AttachControl>>,
    control_backlog: &AtomicUsize,
    current_target: &mut OpenAttachTarget,
    stream: &AttachTransport,
    deferred_passthroughs: &mut DeferredPassthroughQueue,
    pane_refresh: &mut AttachRefreshScheduler,
    render_generation: &mut u64,
    overlay_generation: &mut u64,
    persistent_overlay: &mut Option<CachedPersistentOverlay>,
    persistent_overlay_visible: &mut bool,
    persistent_overlay_state_id: &mut Option<u64>,
    locked: &mut bool,
    mut pending_input: Option<PendingAttachInputState<'_>>,
) -> io::Result<PendingAttachAction> {
    let Some(control_rx) = attach_controls else {
        return Ok(PendingAttachAction::Write);
    };

    let mut should_drop_output = false;
    let mut snapshot_covered_output_before_sequence = None;
    let mut target_changed = false;
    loop {
        let control = deferred_controls
            .pop_front()
            .map(Ok)
            .unwrap_or_else(|| try_recv_attach_control(control_rx, control_backlog));
        match control {
            Ok(AttachControl::Detach) => {
                emit_detached_attach_stop(stream, current_target).await?;
                return Ok(PendingAttachAction::Exit(PendingAttachExit {
                    reason: AttachExitReason::AttachControlDetach,
                    drop_pending_output: should_drop_output,
                    snapshot_covered_output_before_sequence,
                }));
            }
            Ok(AttachControl::Exited) => {
                return Ok(PendingAttachAction::Exit(PendingAttachExit {
                    reason: AttachExitReason::AttachControlExited,
                    drop_pending_output: should_drop_output,
                    snapshot_covered_output_before_sequence,
                }));
            }
            Ok(AttachControl::DetachKill) => {
                emit_attach_stop(stream, current_target).await?;
                emit_attach_message(stream, &AttachMessage::DetachKill).await?;
                return Ok(PendingAttachAction::Exit(PendingAttachExit {
                    reason: AttachExitReason::AttachControlDetachKill,
                    drop_pending_output: should_drop_output,
                    snapshot_covered_output_before_sequence,
                }));
            }
            Ok(AttachControl::DetachExecShellCommand(command)) => {
                emit_attach_stop(stream, current_target).await?;
                emit_attach_message(stream, &AttachMessage::DetachExecShellCommand(command))
                    .await?;
                return Ok(PendingAttachAction::Exit(PendingAttachExit {
                    reason: AttachExitReason::AttachControlDetachExec,
                    drop_pending_output: should_drop_output,
                    snapshot_covered_output_before_sequence,
                }));
            }
            Ok(AttachControl::InteractiveInput) => {
                return Ok(PendingAttachAction::InteractiveInput);
            }
            Ok(AttachControl::Refresh) => {
                return Ok(PendingAttachAction::Refresh {
                    target_changed,
                    source_invalidated: should_drop_output,
                });
            }
            Ok(AttachControl::Switch(next_target)) => {
                let (next_target, switch_count) = coalesce_render_switches(
                    next_target,
                    deferred_controls,
                    Some(control_rx),
                    control_backlog,
                );
                let drop_live_output = !preserves_live_output(current_target, &next_target);
                if is_stale_persistent_switch(*persistent_overlay_state_id, next_target.as_ref()) {
                    *render_generation = (*render_generation).saturating_add(switch_count);
                    // The frame is stale, but its OSC 0 / OSC 7 are not: the
                    // next render already deduplicates against them.
                    if let Some(bytes) = undelivered_client_title_bytes(next_target.as_ref()) {
                        emit_attach_bytes(stream, bytes).await?;
                    }
                    continue;
                }
                if drop_live_output {
                    snapshot_covered_output_before_sequence = None;
                } else if !should_drop_output {
                    // Keep the earliest snapshot boundary for the batch that was
                    // dequeued before control processing. A later same-source
                    // receiver may already forward the interval between two
                    // refreshes, so advancing this boundary would replay it on
                    // exit.
                    let next_boundary = next_target.pane_output_start_sequence;
                    snapshot_covered_output_before_sequence = Some(
                        snapshot_covered_output_before_sequence
                            .map_or(next_boundary, |boundary| boundary.min(next_boundary)),
                    );
                }
                let (pending_generation, pending_passthroughs) = if drop_live_output {
                    (PaneOutputGeneration::unsubscribed(), Vec::new())
                } else {
                    take_pending_live_passthroughs(
                        current_target,
                        next_target.pane_output_start_sequence,
                    )
                };
                if let Some(pending_input) = pending_input.as_mut() {
                    pending_input
                        .clear_if_pane_source_changed(current_target, next_target.as_ref());
                }
                // A positioned payload queued against the old source cannot be
                // drawn on the replacement, so it is discarded before the
                // switch rather than emitted against the wrong pane.
                clear_deferred_passthroughs_if_target_changed(
                    drop_live_output,
                    deferred_passthroughs,
                );
                *render_generation = (*render_generation).saturating_add(switch_count);
                let pending_overlay = take_pending_persistent_overlay_for_state(
                    Some(control_rx),
                    deferred_controls,
                    next_target.persistent_overlay_state_id,
                    *render_generation,
                    *overlay_generation,
                    control_backlog,
                );
                let replacement_frame = pending_overlay
                    .as_ref()
                    .map(|overlay| overlay.frame.clone())
                    .or_else(|| {
                        replacement_persistent_overlay_frame(
                            persistent_overlay,
                            *persistent_overlay_visible,
                            next_target.as_ref(),
                        )
                    });
                let clear_screen = switch_requires_screen_clear(
                    *persistent_overlay_visible,
                    persistent_overlay.is_some(),
                    *persistent_overlay_state_id,
                    current_target.persistent_overlay_state_id,
                    next_target.persistent_overlay_state_id,
                );
                if replacement_frame.is_none() {
                    persistent_overlay.take();
                    *persistent_overlay_visible = false;
                }
                if let Some(overlay) = pending_overlay.as_ref() {
                    *overlay_generation = overlay.overlay_generation;
                }
                switch_attach_target(
                    stream,
                    current_target,
                    *next_target,
                    clear_screen,
                    replacement_frame.as_deref(),
                )
                .await?;
                if !pending_passthroughs.is_empty() || !deferred_passthroughs.is_empty() {
                    // The replacement frame was published above, so this is
                    // the frame the queue must decide against.
                    let passthrough_frame = take_passthrough_frame_for_client(
                        current_target,
                        deferred_passthroughs,
                        pane_refresh,
                        pending_generation,
                        pending_passthroughs,
                    );
                    emit_attach_bytes(stream, &passthrough_frame).await?;
                }
                target_changed = true;
                if let Some(overlay) = pending_overlay {
                    update_persistent_overlay_cache(
                        persistent_overlay,
                        persistent_overlay_visible,
                        &overlay,
                    );
                }
                *persistent_overlay_state_id = current_target.persistent_overlay_state_id;
                if let Some(barrier_state_id) = *persistent_overlay_state_id {
                    discard_stale_persistent_overlays(
                        Some(control_rx),
                        deferred_controls,
                        barrier_state_id,
                        control_backlog,
                    );
                }
                should_drop_output |= drop_live_output;
            }
            Ok(AttachControl::AdvancePersistentOverlayState(state_id)) => {
                let previous_overlay_state_id = *persistent_overlay_state_id;
                advance_persistent_overlay_state(
                    persistent_overlay_state_id,
                    Some(control_rx),
                    deferred_controls,
                    state_id,
                    control_backlog,
                );
                redraw_after_persistent_overlay_state_advance(
                    stream,
                    current_target,
                    persistent_overlay,
                    persistent_overlay_visible,
                    previous_overlay_state_id,
                    *persistent_overlay_state_id,
                    persistent_overlay_replacement_pending(
                        deferred_controls,
                        *persistent_overlay_state_id,
                    ),
                )
                .await?;
            }
            Ok(AttachControl::Overlay(overlay)) => {
                if !accept_persistent_overlay_state(persistent_overlay_state_id, &overlay) {
                    continue;
                }
                let persistent_clear = overlay.persistent && overlay.frame.is_empty();
                if persistent_clear
                    || should_emit_overlay(*render_generation, overlay_generation, &overlay)
                {
                    let delta = popup_frame_delta(
                        persistent_overlay.as_deref(),
                        *persistent_overlay_visible,
                        &overlay,
                    );
                    update_persistent_overlay_cache(
                        persistent_overlay,
                        persistent_overlay_visible,
                        &overlay,
                    );
                    if defer_persistent_clear(
                        persistent_clear,
                        deferred_controls,
                        *persistent_overlay_state_id,
                    ) {
                        continue;
                    }
                    let clear_frame = (persistent_clear || overlay.repaint_background).then(|| {
                        let mut frame = clear_then_base_frame(current_target);
                        if overlay.repaint_background {
                            if let Some(live_pane) = current_target.live_pane.as_ref() {
                                frame.extend_from_slice(&live_pane.delivered_screen_frame());
                            }
                        }
                        frame.extend_from_slice(&overlay.frame);
                        frame
                    });
                    emit_render_frame(
                        stream,
                        &current_target.outer_terminal,
                        clear_frame
                            .as_deref()
                            .or(delta.as_deref())
                            .unwrap_or(&overlay.frame),
                    )
                    .await?;
                }
            }
            Ok(AttachControl::CoalescedPopupOverlay(_)) => {
                unreachable!("received popup overlays are materialized before dispatch")
            }
            Ok(AttachControl::Write(bytes)) => {
                emit_attach_bytes(stream, &bytes).await?;
            }
            Ok(AttachControl::ClipboardWrite { bytes, reservation }) => {
                emit_attach_bytes(stream, &bytes).await?;
                drop(reservation);
            }
            Ok(AttachControl::LockShellCommand(command)) => {
                if let Some(pending_input) = pending_input.as_mut() {
                    pending_input.clear();
                }
                *locked = true;
                emit_attach_stop(stream, current_target).await?;
                emit_attach_message(stream, &AttachMessage::LockShellCommand(command)).await?;
                should_drop_output = true;
                snapshot_covered_output_before_sequence = None;
            }
            Ok(AttachControl::Suspend) => {
                if let Some(pending_input) = pending_input.as_mut() {
                    pending_input.clear();
                }
                *locked = true;
                emit_attach_stop(stream, current_target).await?;
                emit_attach_message(stream, &AttachMessage::Suspend).await?;
                should_drop_output = true;
                snapshot_covered_output_before_sequence = None;
            }
            Err(mpsc::error::TryRecvError::Empty) => break,
            Err(mpsc::error::TryRecvError::Disconnected) => break,
        }
    }

    if should_drop_output {
        Ok(PendingAttachAction::Continue { target_changed })
    } else {
        Ok(PendingAttachAction::Write)
    }
}

pub(super) fn take_pending_live_passthroughs(
    current_target: &mut OpenAttachTarget,
    before_sequence: u64,
) -> (PaneOutputGeneration, Vec<TerminalPassthrough>) {
    let Some(pane_output) = current_target.pane_output.as_mut() else {
        return (PaneOutputGeneration::unsubscribed(), Vec::new());
    };
    let Some(first) = pane_output.try_recv_drained() else {
        return (PaneOutputGeneration::unsubscribed(), Vec::new());
    };
    let generation = first.generation;
    let mut passthroughs = Vec::new();
    let mut item = Some(first.item);
    while let Some(next) = item {
        if let OutputCursorItem::Event(event) = next {
            if event.sequence() >= before_sequence {
                break;
            }
            passthroughs.extend(event.into_passthroughs());
        }
        // A gap advances the cursor to the retained range. The snapshot
        // covers missing screen bytes, but not the retained side effects
        // before its boundary; keep draining those in the same generation.
        item = pane_output
            .try_recv_for_generation(generation)
            .map(|drained| drained.item);
    }
    (PaneOutputGeneration::subscribed(generation), passthroughs)
}

pub(super) async fn redraw_after_persistent_overlay_state_advance(
    _stream: &AttachTransport,
    _current_target: &OpenAttachTarget,
    _persistent_overlay: &mut Option<CachedPersistentOverlay>,
    persistent_overlay_visible: &mut bool,
    previous_state_id: Option<u64>,
    current_state_id: Option<u64>,
    replacement_pending: bool,
) -> io::Result<()> {
    if !*persistent_overlay_visible || previous_state_id == current_state_id {
        return Ok(());
    }

    if replacement_pending {
        // State advance is only an ordering barrier when a replacement repaint
        // is queued. Keep the current overlay on screen to avoid flashing a
        // stale base pane between choose-tree frames.
        return Ok(());
    }

    // A state advance is a barrier, not a fresh base snapshot. Dismiss paths
    // queue a switch repaint after the mode tree state is removed; clearing here
    // can repaint an older attach target while that fresh switch is still being
    // produced.
    Ok(())
}
