//! Terminal-controlled metadata of [`Screen`]: titles, window name, path and program status.

use super::{ProgramStatusPolicy, Screen, ShellEpoch, TITLE_STACK_MAX};
use crate::input::ShellMark;

impl Screen {
    /// Returns the current screen title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the title stack from oldest to newest.
    #[must_use]
    pub fn title_stack(&self) -> &[String] {
        &self.title_stack
    }

    /// Maximum title stack depth accepted by the terminal model.
    #[must_use]
    pub const fn title_stack_limit() -> usize {
        TITLE_STACK_MAX
    }

    /// Sets the current screen title.
    pub fn set_title(&mut self, title: impl Into<String>) {
        let title = title.into();
        if self.title != title {
            self.title = title;
            self.bump_metadata_revision();
        }
    }

    /// Returns the revision of terminal-controlled metadata.
    #[must_use]
    pub const fn metadata_revision(&self) -> u64 {
        self.metadata_revision
    }

    pub(super) fn bump_metadata_revision(&mut self) {
        self.metadata_revision = self.metadata_revision.saturating_add(1);
    }

    /// Drains the window-rename requests accepted since the last drain.
    ///
    /// Every accepted request is kept, in the order the pane emitted it: an
    /// empty name and a name identical to the previous one are requests in
    /// their own right, because tmux's effects and its `window-renamed`
    /// notification follow the request, not a difference of stored name. The
    /// owner drains after every feed, exactly like the parser replies.
    pub fn take_window_rename_requests(&mut self) -> Vec<String> {
        std::mem::take(&mut self.window_rename_requests)
    }

    pub(crate) fn record_window_rename_request(&mut self, name: &str) {
        self.window_rename_requests.push(name.to_owned());
    }

    /// Terminal-local OSC 7501 records, unaffected by alternate-screen switching.
    #[must_use]
    pub fn program_status(&self) -> &crate::ProgramStatus {
        &self.program_status
    }

    /// Opt into OSC 133 command boundaries in addition to prompt expiry.
    pub fn enable_program_status_epochs(&mut self) {
        self.shell_epoch = ShellEpoch::AwaitPrompt;
    }

    /// A always starts a prompt. Only a matching C and then D can close
    /// the next two epochs. These boundaries order bytes without identifying writers.
    pub(super) fn advance_program_status_epoch(&mut self, mark: ShellMark) {
        self.shell_epoch = match (self.shell_epoch, mark) {
            (ShellEpoch::Disabled, ShellMark::Prompt) => ShellEpoch::Disabled,
            (_, ShellMark::Prompt) => ShellEpoch::Prompt,
            (ShellEpoch::Prompt, ShellMark::Output) => ShellEpoch::Command,
            (ShellEpoch::Command, ShellMark::Finished) => ShellEpoch::AwaitPrompt,
            _ => return,
        };
        self.expire_program_status();
    }

    /// Expire active/idle reports at a lifecycle boundary.
    pub fn expire_program_status(&mut self) {
        self.program_status.expire_active();
    }

    /// Ignore reports from an ambiguous foreground drain, while still answering
    /// capability queries. This ingestion policy survives terminal resets.
    pub fn set_program_status_reports_suppressed(&mut self, suppressed: bool) {
        self.program_status_policy = if suppressed {
            ProgramStatusPolicy::Suppress
        } else {
            ProgramStatusPolicy::Accept
        };
    }

    /// During a foreground handoff, an ambiguous clear or result must not
    /// erase saved state. A valid input request can be the only one sent.
    pub fn begin_program_status_handoff(&mut self, after_probe_gap: bool) {
        self.program_status.expire_on_handoff(after_probe_gap);
        self.program_status_policy = ProgramStatusPolicy::RequestsOnly;
    }

    /// Whether the foreground drain is still filtering reports.
    #[must_use]
    pub fn program_status_handoff_pending(&self) -> bool {
        self.program_status_policy == ProgramStatusPolicy::RequestsOnly
    }

    /// Returns the most recent OSC 7 path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }
}
