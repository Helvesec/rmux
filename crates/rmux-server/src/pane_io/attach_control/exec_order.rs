//! Orders that make an attached client run a command or stop its own terminal.
//!
//! A client that has ever been read-only must never receive them: its viewer
//! did not consent to run a socket holder's command. The refusal is latched per
//! attach generation and enforced in the single enqueue path, so a producer
//! that forgets its own check is still refused instead of delivered.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::AttachControl;

impl AttachControl {
    /// Whether delivering this control makes the client execute a command
    /// (`detach-client -E`, the lock command) or suspend its own terminal.
    ///
    /// The match is exhaustive on purpose: a new control must be classified
    /// here before it can be enqueued.
    pub(crate) const fn is_client_exec_order(&self) -> bool {
        match self {
            Self::DetachExecShellCommand(_) | Self::LockShellCommand(_) | Self::Suspend => true,
            Self::Detach
            | Self::Exited
            | Self::DetachKill
            | Self::InteractiveInput
            | Self::Refresh
            | Self::Switch(_)
            | Self::AdvancePersistentOverlayState(_)
            | Self::Overlay(_)
            | Self::CoalescedPopupOverlay(_)
            | Self::Write(_)
            | Self::ClipboardWrite { .. } => false,
        }
    }
}

/// Sticky refusal of client exec orders for one attach generation.
///
/// It can only be latched, never cleared: removing `read-only` later must not
/// turn a viewer back into a command runner.
#[derive(Clone, Debug, Default)]
pub(crate) struct ClientExecOrderLatch(Arc<AtomicBool>);

impl ClientExecOrderLatch {
    pub(crate) fn latch(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub(crate) fn is_latched(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Arc;

    use rmux_proto::AttachShellCommand;
    use tokio::sync::mpsc;

    use super::super::{AttachControl, AttachControlSendError, AttachControlSender};

    fn sender() -> (AttachControlSender, mpsc::UnboundedReceiver<AttachControl>) {
        let (inner, rx) = mpsc::unbounded_channel();
        let sender = AttachControlSender::new(
            inner,
            Arc::new(AtomicUsize::new(0)),
            16,
            Arc::new(AtomicBool::new(false)),
        );
        (sender, rx)
    }

    fn shell_command() -> AttachShellCommand {
        AttachShellCommand::new(
            "touch marker".to_owned(),
            "/bin/sh".to_owned(),
            "/".to_owned(),
        )
    }

    fn exec_orders() -> [AttachControl; 3] {
        [
            AttachControl::DetachExecShellCommand(shell_command()),
            AttachControl::LockShellCommand(shell_command()),
            AttachControl::Suspend,
        ]
    }

    #[test]
    fn unlatched_sender_delivers_exec_orders() {
        let (sender, mut rx) = sender();
        assert!(!sender.refuses_client_exec_orders());
        for control in exec_orders() {
            sender
                .send(control)
                .expect("ordinary client receives the order");
        }
        let mut delivered = 0;
        while let Ok(control) = rx.try_recv() {
            assert!(control.is_client_exec_order());
            delivered += 1;
        }
        assert_eq!(delivered, 3);
    }

    #[test]
    fn latched_sender_refuses_exec_orders_with_a_typed_error_and_stays_open() {
        let (sender, mut rx) = sender();
        sender.exec_order_latch().latch();
        for control in exec_orders() {
            assert!(matches!(
                sender.send(control),
                Err(AttachControlSendError::ExecOrderRefused)
            ));
        }
        assert!(rx.try_recv().is_err(), "a refused order is never enqueued");
        // The refusal is not a stale client: ordinary controls still flow.
        sender
            .send(AttachControl::Detach)
            .expect("plain detach is still delivered");
        assert!(matches!(rx.try_recv(), Ok(AttachControl::Detach)));
    }

    #[test]
    fn latch_is_shared_by_clones_and_never_clears() {
        let (sender, _rx) = sender();
        let clone = sender.clone();
        let latch = sender.exec_order_latch();
        latch.latch();
        latch.latch();
        assert!(sender.refuses_client_exec_orders());
        assert!(clone.refuses_client_exec_orders());
        assert!(matches!(
            clone.send(AttachControl::Suspend),
            Err(AttachControlSendError::ExecOrderRefused)
        ));
    }
}
