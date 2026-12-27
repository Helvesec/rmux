//! Publishes pane mutations and lifecycle boundaries to state subscribers.

use rmux_core::{OptionMutationOutcome, PaneId};
use rmux_proto::PaneStateClosedReason;

use crate::pane_state_journal::PaneStateChange;

use super::RequestHandler;

impl RequestHandler {
    pub(in crate::handler) fn record_pane_state_change(
        &self,
        pane_id: PaneId,
        generation: Option<u64>,
        change: PaneStateChange,
    ) {
        let closes_pane = matches!(change, PaneStateChange::Closed { .. });
        let close_details = match &change {
            PaneStateChange::Closed {
                reason,
                exit_status,
                exit_signal,
            } => Some((*reason, *exit_status, *exit_signal)),
            _ => None,
        };
        {
            let mut journal = self.lock_pane_state_journal();
            if closes_pane && !journal.mark_pane_closed(pane_id) {
                return;
            }
            let revision = journal.push(pane_id, generation, change);
            if let Some((reason, exit_status, exit_signal)) = close_details {
                journal.remember_pane_closed_event(
                    pane_id,
                    reason,
                    revision,
                    exit_status,
                    exit_signal,
                );
            }
        }
        if closes_pane {
            self.remove_foreground_state_cache(pane_id);
        }
        self.pane_state_notify.notify_waiters();
    }

    #[cfg(test)]
    pub(in crate::handler) fn reopen_pane_state(&self, pane_id: PaneId) {
        self.lock_pane_state_journal().reopen_pane(pane_id);
    }

    pub(in crate::handler) fn record_pane_respawn_boundary(&self, pane_id: PaneId) {
        let recorded_close = {
            let mut journal = self.lock_pane_state_journal();
            let recorded_close = journal.mark_pane_closed(pane_id);
            if recorded_close {
                let revision = journal.push(
                    pane_id,
                    None,
                    PaneStateChange::Closed {
                        reason: PaneStateClosedReason::Killed,
                        exit_status: None,
                        exit_signal: None,
                    },
                );
                journal.remember_pane_closed_event(
                    pane_id,
                    PaneStateClosedReason::Killed,
                    revision,
                    None,
                    None,
                );
            }
            journal.reopen_pane(pane_id);
            recorded_close
        };
        self.remove_foreground_state_cache(pane_id);
        if recorded_close {
            self.pane_state_notify.notify_waiters();
        }
    }

    pub(in crate::handler) fn record_panes_closed_as_killed(&self, pane_ids: &[PaneId]) {
        for pane_id in pane_ids {
            self.record_pane_state_change(
                *pane_id,
                None,
                PaneStateChange::Closed {
                    reason: PaneStateClosedReason::Killed,
                    exit_status: None,
                    exit_signal: None,
                },
            );
        }
        self.prune_web_panes(pane_ids);
    }

    pub(in crate::handler) fn record_pane_option_mutation(
        &self,
        pane_id: PaneId,
        generation: Option<u64>,
        outcome: &OptionMutationOutcome,
    ) {
        if !outcome.changed {
            return;
        }
        let change = match outcome.new_explicit.clone() {
            Some(new) => PaneStateChange::OptionSet {
                name: outcome.name.clone(),
                old: outcome.old_explicit.clone(),
                new,
            },
            None => PaneStateChange::OptionUnset {
                name: outcome.name.clone(),
                old: outcome.old_explicit.clone(),
            },
        };
        self.record_pane_state_change(pane_id, generation, change);
    }
}
