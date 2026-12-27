use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::Path;
use std::sync::Mutex as StdMutex;

use rmux_core::{
    BufferStore, EnvironmentStore, HookStore, KeyBindingStore, ManagedSessionStore, OptionStore,
    PaneId,
};
use rmux_proto::{
    KillPaneResponse, KillWindowResponse, OptionName, PaneTarget, ProcessCommand, RmuxError,
    SessionName, WindowTarget,
};
#[cfg(windows)]
use rmux_pty::WindowsConsoleKeyEvent;

#[cfg(unix)]
use crate::pane_io::PaneOutputReaderTask;
use crate::pane_io::{PaneAlertCallback, PaneExitCallback, PaneOutputSender};
#[cfg(unix)]
use crate::pane_reader_runtime::PaneReaderRuntime;
use crate::pane_transcript::SharedPaneTranscript;
use crate::status_jobs::StatusJobRuntime;
#[cfg(windows)]
use crate::terminal::TerminalProfile;

mod allow_rename;
mod applied_window_resize;
mod cursor_style;
#[cfg(windows)]
mod deferred_initial;
#[cfg(windows)]
pub(crate) use deferred_initial::{DeferredInputTally, DEFERRED_INPUT_PANE_STOPPED};
#[cfg(test)]
mod initial_pane_tests;
mod lifecycle_state;
mod marked_pane;
mod new_pane_command;
mod pane_geometry;
mod theme;
use pane_geometry::PaneWindowGeometry;
#[cfg(test)]
mod input_capture_tests_support;
mod pane_access;
#[cfg(test)]
pub(crate) use input_capture_tests_support::CommittedFocusInputForTest;
mod pane_lifecycle;
mod pane_option_rekey;
mod pane_option_targets;
mod pane_outputs;
mod pane_pipe;
mod pane_program_status;
mod pane_terminal_store;
mod pane_transcripts;
mod pane_transfer;
mod pipes;
mod rollback;
mod scroll_on_clear;
mod session_mutation;
mod sixel;
#[cfg(feature = "web")]
mod web_render;
pub(crate) use session_mutation::SessionTransferSnapshot;
#[cfg(feature = "web")]
pub(crate) use web_render::WebRenderState;
mod session_runtime;
mod terminal_shutdown;
pub(crate) use terminal_shutdown::PaneTerminalShutdown;
mod window_indices;
mod window_layout;
mod window_listing;
mod window_rename_request;
pub(crate) use window_listing::{ListWindowsAllSelection, ListWindowsSelection};
mod window_link_runtime;
mod window_links;
mod window_selection;
pub(crate) use window_selection::WindowRuntimeResizeScope;
#[cfg(test)]
#[path = "pane_terminals/window_selection_fixture.rs"]
mod window_selection_fixture;
// The process-free in-memory state the G6 multiple-links observation uses; it lives here because
// the pane terminal store is private to this module.
#[cfg(test)]
#[path = "pane_terminals/g6_multiple_links_fixture.rs"]
mod g6_multiple_links_fixture;
mod window_support;

pub(crate) use applied_window_resize::{AppliedWindowResize, AppliedWindowResizeQueue};
pub(crate) use lifecycle_state::PaneLifecycleProcessState;
use lifecycle_state::PaneLifecycleSpawn;
pub(crate) use lifecycle_state::PaneLifecycleState;
use marked_pane::MarkedPane;
pub(crate) use new_pane_command::resolve_new_pane_process_command;
pub(in crate::pane_terminals) use pane_lifecycle::{
    terminate_removed_terminals, LinkedWindowTransferRemovalPlan,
};
pub(crate) use pane_lifecycle::{SplitExitPolicyOverride, SplitPaneProcess};
pub(crate) use pane_outputs::PaneExitMetadata;
use pane_outputs::PaneExitObservation;
use pane_outputs::{AttachedSubmittedLine, PaneOutputSpawn, RemovedPaneOutputs};
use pane_pipe::PanePipeStore;
#[cfg(test)]
pub(crate) use pane_pipe::PipeProcessGroupProbe;
#[cfg(all(test, target_os = "macos"))]
pub(crate) use pane_terminal_store::native_resize::tests::ResizeCase;
use pane_terminal_store::PaneTerminalStore;
#[cfg_attr(windows, allow(unused_imports))]
pub(crate) use pane_transcripts::PaneCaptureRequest;
pub(crate) use window_links::WindowLinkOccurrenceId;
use window_links::{WindowLinkGroup, WindowLinkSlot};

#[derive(Clone, Copy)]
enum WindowNameApplication {
    Initial,
    AutomaticUpdate,
}

#[derive(Clone)]
pub(crate) struct WindowSpawnOptions<'a> {
    pub(crate) start_directory: Option<&'a Path>,
    pub(crate) command: Option<&'a ProcessCommand>,
    pub(crate) socket_path: &'a Path,
    pub(crate) spawn_environment: Option<&'a HashMap<String, String>>,
    pub(crate) environment_overrides: Option<&'a [String]>,
    pub(crate) respawn_shell: Option<&'a Path>,
    pub(crate) respawn_environment: Option<&'a [String]>,
    pub(crate) pane_alert_callback: Option<PaneAlertCallback>,
    pub(crate) pane_exit_callback: Option<PaneExitCallback>,
}

pub(crate) struct InitialPaneSpawnOptions<'a> {
    pub(crate) socket_path: &'a Path,
    pub(crate) spawn_environment: Option<&'a HashMap<String, String>>,
    pub(crate) raw_spawn_environment: Option<&'a [(OsString, OsString)]>,
    pub(crate) environment_overrides: Option<&'a [String]>,
    pub(crate) command: Option<&'a ProcessCommand>,
    pub(crate) pane_alert_callback: Option<PaneAlertCallback>,
    pub(crate) pane_exit_callback: Option<PaneExitCallback>,
}

#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct DeferredInitialPaneSpawn {
    pub(crate) runtime_session_name: SessionName,
    pub(crate) visible_session_name: SessionName,
    pub(crate) identity: DeferredInitialPaneIdentity,
    pub(crate) geometry: rmux_core::PaneGeometry,
    pub(crate) profile: TerminalProfile,
    pub(crate) runtime_window_name: Option<String>,
    pub(crate) command: Option<ProcessCommand>,
    pub(crate) pane_alert_callback: Option<PaneAlertCallback>,
    pub(crate) pane_exit_callback: Option<PaneExitCallback>,
    pub(crate) pane_shell: crate::pane_terminal_process::PaneShell,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DeferredInitialPaneIdentity {
    pane_id: PaneId,
    generation: u64,
}

#[cfg(windows)]
impl DeferredInitialPaneIdentity {
    fn new(pane_id: PaneId, generation: u64) -> Self {
        Self {
            pane_id,
            generation,
        }
    }

    pub(crate) fn pane_id(self) -> PaneId {
        self.pane_id
    }

    pub(crate) fn generation(self) -> u64 {
        self.generation
    }
}

#[cfg(windows)]
pub(crate) struct CompletedDeferredInitialPane {
    pub(crate) runtime_session_name_hint: SessionName,
    pub(crate) identity: DeferredInitialPaneIdentity,
    pub(crate) pane_pid: u32,
    pub(crate) input_writer: Option<rmux_pty::PtyMaster>,
    pub(crate) queued_input: Vec<DeferredInitialPaneInput>,
}

#[cfg(windows)]
pub(crate) struct DeferredInitialPaneInputFlush {
    pub(crate) input_writer: rmux_pty::PtyMaster,
    pub(crate) pane_pid: u32,
    pub(crate) queued_input: Vec<DeferredInitialPaneInput>,
}

#[cfg(windows)]
pub(crate) enum DeferredInitialPaneInputDrain {
    Flush {
        runtime_session_name: SessionName,
        flush: DeferredInitialPaneInputFlush,
    },
    Finished {
        runtime_session_name: SessionName,
    },
    Missing,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DeferredInitialPaneConsoleInputAction {
    Key(WindowsConsoleKeyEvent),
    KeyThenInterrupt(WindowsConsoleKeyEvent),
    Interrupt,
}

/// Whether a pasted payload carries the bracketed-paste delimiters.
///
/// A pasted body must reach its destination byte for byte either way, so both
/// dispositions take the same Windows paste sink; a legacy ConPTY parses and
/// consumes control sequences written through the raw input pipe whether or
/// not an envelope surrounds them. The disposition only decides what a payload
/// the console records cannot represent means: losing an envelope leaves a
/// paste the destination asked for delivered as live input, while a bare body
/// has no envelope to lose and keeps the byte-oriented path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PasteDelimiters {
    /// The destination announced `?2004h`, so the payload is wrapped.
    Wrapped,
    /// The destination never announced it, so the payload is the bare body.
    Bare,
}

#[cfg(windows)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DeferredInitialPaneInput {
    Bytes(Vec<u8>),
    Paste {
        bytes: Vec<u8>,
        delimiters: PasteDelimiters,
    },
    Console {
        action: DeferredInitialPaneConsoleInputAction,
        byte_len: usize,
    },
}

#[cfg(windows)]
impl DeferredInitialPaneInput {
    fn byte_len(&self) -> usize {
        match self {
            Self::Bytes(bytes) | Self::Paste { bytes, .. } => bytes.len(),
            Self::Console { byte_len, .. } => *byte_len,
        }
    }
}

#[cfg(windows)]
#[derive(Debug)]
struct StartingPane {
    profile: TerminalProfile,
    runtime_window_name: Option<String>,
    generation: u64,
    queued_input: VecDeque<DeferredInitialPaneInput>,
    queued_input_bytes: usize,
}

pub(crate) struct NewWindowOptions<'a> {
    pub(crate) name: Option<String>,
    pub(crate) detached: bool,
    pub(crate) spawn: WindowSpawnOptions<'a>,
}

pub(crate) struct RespawnWindowOptions<'a> {
    pub(crate) kill: bool,
    pub(crate) spawn: WindowSpawnOptions<'a>,
}

#[derive(Debug, Default)]
pub(crate) struct HandlerState {
    pub(crate) sessions: ManagedSessionStore,
    pub(crate) options: OptionStore,
    pub(crate) environment: EnvironmentStore,
    pub(crate) hooks: HookStore,
    pub(crate) buffers: BufferStore,
    pub(crate) key_bindings: KeyBindingStore,
    /// Backend every pane and popup spawn of this server goes through.
    pub(crate) pane_shell: crate::pane_terminal_process::PaneShell,
    pub(crate) retained_lifecycle_targets:
        StdMutex<crate::handler::RetainedLifecycleTargetRegistry>,
    pub(crate) message_log: VecDeque<MessageEntry>,
    /// Windows whose stored geometry this server changed and whose
    /// `window-layout-changed` / `window-resized` notifications have not been
    /// published yet.
    ///
    /// tmux 3.7b concentrates both notifications in `resize_window()`, so every
    /// applied resize publishes them exactly once. RMUX applies window geometry
    /// through synchronous single-window mutation helpers and an all-window
    /// stable-identity snapshot around join/move transfers, but has to publish
    /// asynchronously. Those boundaries record the applied resize here and
    /// `RequestHandler::publish_applied_window_resizes` drains it.
    applied_window_resizes: AppliedWindowResizeQueue,
    lifecycle_commit_order: crate::lifecycle_commit_order::LifecycleCommitOrder,
    status_jobs: StatusJobRuntime,
    startup_config_files: String,
    next_message_number: u64,
    terminals: PaneTerminalStore,
    #[cfg(windows)]
    starting_panes: HashMap<SessionName, HashMap<PaneId, StartingPane>>,
    transcripts: HashMap<SessionName, HashMap<PaneId, SharedPaneTranscript>>,
    pane_outputs: HashMap<SessionName, HashMap<PaneId, PaneOutputSender>>,
    #[cfg(unix)]
    pane_output_readers: HashMap<SessionName, HashMap<PaneId, PaneOutputReaderTask>>,
    pane_output_generations: HashMap<SessionName, HashMap<PaneId, u64>>,
    pane_lifecycle: HashMap<PaneId, PaneLifecycleState>,
    attached_submitted_rows: HashMap<SessionName, HashMap<PaneId, AttachedSubmittedLine>>,
    attached_terminal_geometry: HashMap<SessionName, rmux_proto::TerminalGeometry>,
    input_disabled_panes: HashSet<PaneId>,
    /// Attached clients with a display-popup admission between its overlay check and its
    /// installation; see `handler_overlay/admission.rs`.
    pub(crate) popup_admissions: std::sync::Arc<StdMutex<HashSet<u32>>>,
    #[cfg(test)]
    pane_input_captures: StdMutex<HashMap<String, Vec<u8>>>,
    #[cfg(test)]
    pane_focus_input_captures: StdMutex<HashMap<String, Vec<CommittedFocusInputForTest>>>,
    #[cfg(test)]
    window_runtime_resize_count: u64,
    #[cfg(test)]
    respawn_startup_output_for_test: Option<Vec<u8>>,
    dead_panes: HashMap<SessionName, HashMap<PaneId, PaneExitObservation>>,
    kept_dead_pane_preparations: HashMap<SessionName, HashMap<PaneId, u64>>,
    marked_pane: Option<MarkedPane>,
    pipes: PanePipeStore,
    auto_named_windows: HashSet<(SessionName, u32)>,
    window_link_groups: HashMap<u64, WindowLinkGroup>,
    window_link_slots: HashMap<WindowLinkSlot, u64>,
    window_link_occurrences: HashMap<WindowLinkSlot, WindowLinkOccurrenceId>,
    next_window_link_group_id: u64,
    next_window_link_occurrence_id: u64,
    #[cfg(test)]
    fail_link_window_after_attach: bool,
    #[cfg(unix)]
    pane_reader_runtime: Option<PaneReaderRuntime>,
    pub(crate) control_colour_clients: crate::control_colours::ControlColourClients,
    pub(crate) theme_clients: Vec<crate::theme::SessionThemeClient>,
    pub(crate) sixel_sessions: Vec<rmux_proto::SessionId>,
    pub(crate) pane_output_read_demand: crate::pane_io::PaneOutputReadDemandRegistry,
}

mod message_log;
pub(crate) use message_log::MessageEntry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KilledPaneHookContext {
    pub(crate) target: PaneTarget,
    pub(crate) pane_id: u32,
    pub(crate) window_id: u32,
    pub(crate) window_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KilledPaneResult {
    pub(crate) response: KillPaneResponse,
    pub(crate) hook_context: KilledPaneHookContext,
    pub(crate) session_destroyed: bool,
    pub(crate) removed_session_id: Option<u32>,
    pub(crate) removed_pane_ids: Vec<PaneId>,
    pub(crate) affected_sessions: Vec<SessionName>,
    pub(crate) destroyed_sessions: Vec<(SessionName, u32)>,
    pub(crate) reindexed_windows: Vec<(SessionName, BTreeMap<u32, u32>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemovedWindowHookContext {
    pub(crate) target: WindowTarget,
    pub(crate) window_id: u32,
    pub(crate) window_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KilledWindowResult {
    pub(crate) response: KillWindowResponse,
    pub(crate) removed_windows: Vec<RemovedWindowHookContext>,
    pub(crate) removed_pane_ids: Vec<PaneId>,
    pub(crate) destroyed_sessions: Vec<(SessionName, rmux_proto::SessionId)>,
    pub(crate) removed_window_ids: Vec<rmux_proto::WindowId>,
    pub(crate) reindexed_windows: Vec<(SessionName, BTreeMap<u32, u32>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkedWindowResult {
    pub(crate) response: rmux_proto::LinkWindowResponse,
    pub(crate) removed_pane_ids: Vec<PaneId>,
    pub(crate) reindexed_windows: BTreeMap<u32, u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MovedWindowResult {
    pub(crate) response: rmux_proto::MoveWindowResponse,
    pub(crate) unlinked_window: Option<RemovedWindowHookContext>,
    pub(crate) removed_pane_ids: Vec<PaneId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnlinkedWindowResult {
    pub(crate) response: rmux_proto::UnlinkWindowResponse,
    pub(crate) removed_window: RemovedWindowHookContext,
    pub(crate) removed_pane_ids: Vec<PaneId>,
    pub(crate) removed_timer_targets: Vec<WindowTarget>,
    pub(crate) reindexed_windows: Vec<(SessionName, BTreeMap<u32, u32>)>,
}

impl HandlerState {
    /// Records that `target`'s stored geometry changed and still owes its
    /// `window-layout-changed` / `window-resized` pair.
    ///
    /// Linked window aliases share one window identity, so the same window is
    /// only ever recorded once per publication round.
    pub(crate) fn record_applied_window_resize(&mut self, target: WindowTarget) {
        let window_id = self.window_id_at(&target);
        self.applied_window_resizes.record(target, window_id);
    }

    /// Gives an explicit layout event ownership of the layout half of a
    /// pending applied resize. The resize half remains pending.
    pub(crate) fn claim_applied_resize_layout_change(&mut self, target: &WindowTarget) {
        let window_id = self.window_id_at(target);
        self.applied_window_resizes
            .claim_layout_change(target, window_id);
    }

    pub(crate) fn take_applied_window_resizes(&mut self) -> Vec<AppliedWindowResize> {
        self.applied_window_resizes.take()
    }

    pub(crate) fn take_applied_window_resize(
        &mut self,
        target: &WindowTarget,
    ) -> Option<AppliedWindowResize> {
        let window_id = self.window_id_at(target);
        self.applied_window_resizes
            .take_for_window(target, window_id)
    }

    fn window_id_at(&self, target: &WindowTarget) -> Option<rmux_core::WindowId> {
        self.sessions
            .session(target.session_name())
            .and_then(|session| session.window_at(target.window_index()))
            .map(rmux_core::Window::id)
    }

    pub(crate) fn reserve_lifecycle_commit_order(
        &self,
    ) -> Option<crate::lifecycle_commit_order::LifecycleCommitTicket> {
        self.lifecycle_commit_order.try_reserve()
    }

    pub(crate) fn track_unordered_lifecycle_publication(
        &self,
    ) -> Option<crate::lifecycle_commit_order::LifecyclePublicationGuard> {
        self.lifecycle_commit_order.track_unordered_publication()
    }

    pub(crate) fn close_lifecycle_commit_order(
        &self,
    ) -> crate::lifecycle_commit_order::LifecycleCommitPending {
        self.lifecycle_commit_order.close()
    }

    pub(crate) fn seal_lifecycle_publications(
        &self,
    ) -> crate::lifecycle_commit_order::LifecycleCommitPending {
        self.lifecycle_commit_order.seal_publications()
    }

    pub(crate) fn status_jobs(&self) -> &StatusJobRuntime {
        &self.status_jobs
    }

    pub(crate) fn set_startup_config_files(&mut self, paths: &[String]) {
        self.startup_config_files = paths.join(",");
    }

    pub(crate) fn startup_config_files(&self) -> &str {
        &self.startup_config_files
    }

    #[cfg(unix)]
    pub(crate) fn set_pane_reader_runtime(&mut self, runtime: PaneReaderRuntime) {
        self.pane_reader_runtime = Some(runtime);
    }

    #[cfg(unix)]
    pub(in crate::pane_terminals) fn pane_reader_runtime(
        &self,
    ) -> Result<PaneReaderRuntime, RmuxError> {
        let runtime = self.pane_reader_runtime.clone();
        #[cfg(test)]
        let runtime = runtime.or_else(PaneReaderRuntime::current);

        runtime.ok_or_else(|| {
            RmuxError::Server(
                "cannot spawn Unix pane output reader without the server Tokio runtime".to_owned(),
            )
        })
    }

    #[cfg(test)]
    pub(crate) fn shutdown_terminals_for_test(&mut self) {
        let mut runtime_sessions = self
            .sessions
            .iter()
            .map(|session| (session.name(), session))
            .map(|(session_name, _)| self.runtime_session_name(session_name))
            .collect::<Vec<_>>();
        runtime_sessions.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        runtime_sessions.dedup();

        for session_name in runtime_sessions {
            for pipe in self.remove_session_pipes(&session_name).into_values() {
                pipe.stop();
            }
            self.remove_session_pane_outputs(&session_name);
            let _ = self.terminals.remove_session(&session_name);
        }
        self.auto_named_windows.clear();
        self.attached_submitted_rows.clear();
        self.attached_terminal_geometry.clear();
        self.dead_panes.clear();
        self.pane_lifecycle.clear();
    }

    #[cfg(test)]
    pub(crate) fn set_attached_terminal_pixels(
        &mut self,
        session_name: &SessionName,
        pixels: Option<rmux_proto::TerminalPixels>,
    ) {
        let mut geometry = rmux_proto::TerminalGeometry::new(80, 24);
        geometry.pixels = pixels;
        self.set_attached_terminal_geometry(session_name, geometry);
    }

    pub(crate) fn set_attached_terminal_geometry(
        &mut self,
        session_name: &SessionName,
        geometry: rmux_proto::TerminalGeometry,
    ) {
        match geometry.pixels {
            Some(_) => {
                self.attached_terminal_geometry
                    .insert(session_name.clone(), geometry);
            }
            None => {
                self.attached_terminal_geometry.remove(session_name);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn attached_terminal_pixels_for_test(
        &self,
        session_name: &SessionName,
    ) -> Option<rmux_proto::TerminalPixels> {
        self.attached_terminal_geometry
            .get(session_name)
            .and_then(|geometry| geometry.pixels)
    }

    #[cfg(test)]
    pub(crate) const fn window_runtime_resize_count_for_test(&self) -> u64 {
        self.window_runtime_resize_count
    }

    #[cfg(unix)]
    pub(crate) fn continue_stopped_panes(&mut self) {
        self.terminals.continue_stopped_panes();
    }

    fn apply_window_name(
        &mut self,
        session_name: &SessionName,
        window_index: u32,
        candidate_name: Option<String>,
        application: WindowNameApplication,
    ) -> Result<(), RmuxError> {
        let Some(window_name) = candidate_name else {
            return Ok(());
        };
        let tracked = self.tracks_auto_named_window(session_name, window_index);
        let session = self
            .sessions
            .session(session_name)
            .ok_or_else(|| session_not_found(session_name))?;
        let should_update = match session.window_at(window_index) {
            Some(window) if window.name().is_none() => match application {
                WindowNameApplication::Initial => true,
                WindowNameApplication::AutomaticUpdate => {
                    crate::automatic_rename::window_allows_automatic_rename(
                        &self.options,
                        session_name,
                        window_index,
                        window,
                        tracked,
                    )
                }
            },
            Some(_) => false,
            None => {
                return Err(RmuxError::invalid_target(
                    format!("{session_name}:{window_index}"),
                    "window index does not exist in session",
                ))
            }
        };
        if !should_update {
            return Ok(());
        }
        let _ = self.sessions.set_automatic_window_name(
            &WindowTarget::with_window(session_name.clone(), window_index),
            window_name,
        )?;
        self.mark_auto_named_window(session_name, window_index);
        self.synchronize_linked_window_from_slot(session_name, window_index)?;
        self.synchronize_session_group_from(session_name)?;
        Ok(())
    }
}

pub(crate) fn session_not_found(session_name: &SessionName) -> RmuxError {
    RmuxError::SessionNotFound(session_name.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{HandlerState, InitialPaneSpawnOptions, PaneWindowGeometry};
    use crate::session_fixture::SessionFixture;
    use rmux_core::PaneGeometry;
    use rmux_proto::{
        HookLifecycle, HookName, OptionName, PaneTarget, RmuxError, ScopeSelector, SessionName,
        SetOptionMode, TerminalSize, WindowTarget,
    };

    fn session_name(value: &str) -> SessionName {
        SessionName::new(value).expect("valid session name")
    }

    #[test]
    fn session_content_rows_are_not_reconverted_from_terminal_status() {
        let alpha = session_name("alpha");
        let mut session = SessionFixture::new(alpha.clone(), TerminalSize { cols: 80, rows: 24 });
        session.resize_active_window_geometry(
            TerminalSize { cols: 80, rows: 24 },
            TerminalSize { cols: 80, rows: 22 },
        );
        let mut state = HandlerState::default();

        state
            .options
            .set(
                ScopeSelector::Session(alpha.clone()),
                OptionName::Status,
                "2".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("session status set succeeds");
        assert_eq!(
            PaneWindowGeometry::new(session.name(), 0, session.window()).content_rows(),
            22
        );

        state
            .options
            .set(
                ScopeSelector::Session(alpha.clone()),
                OptionName::Status,
                "5".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("session status set succeeds");
        assert_eq!(
            PaneWindowGeometry::new(session.name(), 0, session.window()).content_rows(),
            22
        );

        state
            .options
            .set(
                ScopeSelector::Session(alpha),
                OptionName::Status,
                "off".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("session status set succeeds");
        assert_eq!(
            PaneWindowGeometry::new(session.name(), 0, session.window()).content_rows(),
            22
        );
    }

    #[test]
    fn content_sized_session_does_not_reserve_status_rows_after_attach() {
        let alpha = session_name("alpha");
        let mut session = SessionFixture::new(alpha.clone(), TerminalSize { cols: 80, rows: 24 });
        session.touch_attached();
        let mut state = HandlerState::default();
        state
            .options
            .set(
                ScopeSelector::Session(alpha),
                OptionName::Status,
                "3".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("session status set succeeds");

        assert_eq!(
            PaneWindowGeometry::new(session.name(), 0, session.window()).content_rows(),
            24
        );
    }

    #[test]
    fn pane_terminal_geometry_tracks_scrollbar_mode_position_and_alternate_screen() {
        let alpha = session_name("alpha");
        let session = SessionFixture::new(alpha.clone(), TerminalSize { cols: 20, rows: 8 });
        let mut state = HandlerState::default();
        let target = WindowTarget::with_window(alpha.clone(), 0);
        state
            .options
            .set(
                ScopeSelector::Window(target.clone()),
                OptionName::PaneScrollbars,
                "on".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("scrollbar mode");
        state
            .options
            .set(
                ScopeSelector::Window(target.clone()),
                OptionName::PaneScrollbarsPosition,
                "left".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("scrollbar position");
        state
            .options
            .set(
                ScopeSelector::Window(target.clone()),
                OptionName::PaneScrollbarsStyle,
                "width=2,pad=1".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("scrollbar style");

        assert_eq!(
            PaneWindowGeometry::new(session.name(), 0, session.window()).content_geometry(
                &state.options,
                0,
                PaneGeometry::new(0, 0, 20, 8),
                false,
                false,
            ),
            PaneGeometry::new(3, 0, 17, 8)
        );
        assert_eq!(
            PaneWindowGeometry::new(session.name(), 0, session.window()).content_geometry(
                &state.options,
                0,
                PaneGeometry::new(0, 0, 20, 8),
                true,
                false,
            ),
            PaneGeometry::new(0, 0, 20, 8),
            "alternate screen restores the full PTY width"
        );

        state
            .options
            .set(
                ScopeSelector::Window(target),
                OptionName::PaneScrollbars,
                "modal".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("modal scrollbar mode");
        assert_eq!(
            PaneWindowGeometry::new(session.name(), 0, session.window()).content_geometry(
                &state.options,
                0,
                PaneGeometry::new(0, 0, 20, 8),
                false,
                false,
            ),
            PaneGeometry::new(0, 0, 20, 8)
        );
        assert_eq!(
            PaneWindowGeometry::new(session.name(), 0, session.window()).content_geometry(
                &state.options,
                0,
                PaneGeometry::new(0, 0, 20, 8),
                false,
                true,
            ),
            PaneGeometry::new(3, 0, 17, 8)
        );
    }

    #[tokio::test]
    async fn rename_session_rolls_back_previous_store_migrations_on_runtime_state_error() {
        let mut state = HandlerState::default();
        let alpha = session_name("alpha");
        let gamma = session_name("gamma");

        state
            .sessions
            .create_session(alpha.clone(), TerminalSize { cols: 80, rows: 24 })
            .expect("session create succeeds");
        state
            .insert_initial_session_terminal(
                &alpha,
                InitialPaneSpawnOptions {
                    socket_path: std::path::Path::new("/tmp/rmux-test.sock"),
                    spawn_environment: None,
                    raw_spawn_environment: None,
                    environment_overrides: None,
                    command: None,
                    pane_alert_callback: None,
                    pane_exit_callback: None,
                },
            )
            .expect("initial terminals exist");
        state
            .options
            .set(
                ScopeSelector::Session(alpha.clone()),
                OptionName::Status,
                "off".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("session option set succeeds");
        state
            .options
            .set(
                ScopeSelector::Window(WindowTarget::with_window(alpha.clone(), 0)),
                OptionName::MainPaneWidth,
                "90".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("window option set succeeds");
        state
            .options
            .set(
                ScopeSelector::Pane(PaneTarget::with_window(alpha.clone(), 0, 0)),
                OptionName::WindowStyle,
                "default,bold".to_owned(),
                SetOptionMode::Replace,
            )
            .expect("pane option set succeeds");
        state.environment.set(
            ScopeSelector::Session(alpha.clone()),
            "TERM".to_owned(),
            "screen".to_owned(),
        );
        state
            .hooks
            .set(
                ScopeSelector::Session(alpha.clone()),
                HookName::AfterSendKeys,
                "true".to_owned(),
                HookLifecycle::Persistent,
            )
            .expect("hook set succeeds");
        state.pane_outputs.insert(gamma.clone(), HashMap::new());

        let error = state
            .rename_session(&alpha, &gamma)
            .expect_err("conflicting runtime state rejects rename");

        assert_eq!(
            error,
            RmuxError::Server("pane output channels already exist for session gamma".to_owned())
        );
        assert!(state.sessions.contains_session(&alpha));
        assert!(!state.sessions.contains_session(&gamma));
        assert_eq!(
            state
                .sessions
                .session(&alpha)
                .expect("original session still exists")
                .name(),
            &alpha
        );
        assert_eq!(
            state.options.resolve(Some(&alpha), OptionName::Status),
            Some("off")
        );
        assert_eq!(
            state
                .options
                .resolve_for_window(&alpha, 0, OptionName::MainPaneWidth),
            Some("90")
        );
        assert_eq!(
            state
                .options
                .resolve_for_pane(&alpha, 0, 0, OptionName::WindowStyle),
            Some("default,bold")
        );
        assert_eq!(
            state.environment.session_value(&alpha, "TERM"),
            Some("screen")
        );
        assert_eq!(
            state.hooks.session_command(&alpha, HookName::AfterSendKeys),
            Some("true")
        );
        assert!(state.contains_session_terminals(&alpha));
        assert!(state.transcripts.contains_key(&alpha));
        assert!(state.pane_outputs.contains_key(&alpha));
        assert!(state.pane_outputs.contains_key(&gamma));
    }

    #[tokio::test]
    async fn rename_session_migrates_runtime_output_generations() {
        let mut state = HandlerState::default();
        let alpha = session_name("alpha");
        let beta = session_name("beta");

        state
            .sessions
            .create_session(alpha.clone(), TerminalSize { cols: 80, rows: 24 })
            .expect("session create succeeds");
        state
            .insert_initial_session_terminal(
                &alpha,
                InitialPaneSpawnOptions {
                    socket_path: std::path::Path::new("/tmp/rmux-test.sock"),
                    spawn_environment: None,
                    raw_spawn_environment: None,
                    environment_overrides: None,
                    command: None,
                    pane_alert_callback: None,
                    pane_exit_callback: None,
                },
            )
            .expect("initial terminals exist");

        let pane_id = state
            .sessions
            .session(&alpha)
            .and_then(|session| session.active_pane())
            .map(|pane| pane.id())
            .expect("initial pane exists");
        let generation = state.pane_output_generation(&alpha, pane_id);
        assert!(generation > 0);
        #[cfg(unix)]
        assert!(
            state
                .pane_output_readers
                .get(&alpha)
                .is_some_and(|readers| readers.contains_key(&pane_id)),
            "initial pane reader task must be owned by the runtime session"
        );

        state
            .rename_session(&alpha, &beta)
            .expect("rename succeeds");

        assert!(!state.pane_output_generations.contains_key(&alpha));
        #[cfg(unix)]
        {
            assert!(!state.pane_output_readers.contains_key(&alpha));
            assert!(
                state
                    .pane_output_readers
                    .get(&beta)
                    .is_some_and(|readers| readers.contains_key(&pane_id)),
                "rename must re-key pane reader ownership for cleanup"
            );
        }
        assert_eq!(
            state.pane_output_generation(&beta, pane_id),
            generation,
            "rename must preserve pane output generations for stale reader callbacks"
        );
        state.shutdown_terminals_for_test();
    }
}

mod attached_window_resizes;
pub(crate) use attached_window_resizes::AttachedWindowResize;
