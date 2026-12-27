//! The flags of one attached client generation, and their only writer.

use std::ops::Deref;

use rmux_proto::RmuxError;

use super::state::ActiveAttach;
use crate::client_flags::ClientFlags;
use crate::pane_io::{AttachControlSender, ClientExecOrderLatch};

impl ActiveAttach {
    /// Whether this generation refuses exec orders. Callers read it under the
    /// `active_attach` lock they enqueue under, before any state change such
    /// as `suspended`; the sender enforces the same latch as a typed backstop.
    pub(in crate::handler) fn refuses_client_exec_orders(&self) -> bool {
        self.control_tx.refuses_client_exec_orders()
    }
}

/// A targeted `lock-client` or `suspend-client` refused without any effect.
pub(in crate::handler) fn read_only_exec_order_refused(command_name: &str) -> RmuxError {
    RmuxError::Server(format!("client is read-only: {command_name} refused"))
}

/// A targeted `detach-client -E`: the client was detached, without the command.
pub(in crate::handler) fn read_only_detach_exec_refused() -> RmuxError {
    RmuxError::Server("client is read-only: -E refused, client detached without command".to_owned())
}

/// Flags of one attached client generation.
///
/// Every write goes through [`AttachedClientFlags::replace`]. A value that
/// carries `READONLY` latches the client's refusal of exec orders
/// (`detach-client -E`, the lock command, `suspend-client`) in the client's
/// control sender. Removing `READONLY` later, by `refresh-client -f`,
/// `switch-client -r`, `server-access -w` or a nested `attach-session`, never
/// clears that latch. Reads deref to the plain [`ClientFlags`] value, so the
/// type only removes the ability to assign flags around the latch.
#[derive(Debug)]
pub(in crate::handler) struct AttachedClientFlags {
    flags: ClientFlags,
    exec_orders: ClientExecOrderLatch,
}

impl AttachedClientFlags {
    /// Binds the flags to the latch of the sender registered with them.
    pub(super) fn new(flags: ClientFlags, control_tx: &AttachControlSender) -> Self {
        let mut attached = Self {
            flags: ClientFlags::default(),
            exec_orders: control_tx.exec_order_latch(),
        };
        attached.replace(flags);
        attached
    }

    pub(in crate::handler) const fn get(&self) -> ClientFlags {
        self.flags
    }

    /// The single writer of an attached client's flags.
    pub(in crate::handler) fn replace(&mut self, flags: ClientFlags) {
        if flags.contains(ClientFlags::READONLY) {
            self.exec_orders.latch();
        }
        self.flags = flags;
    }

    pub(in crate::handler) fn toggle_read_only(&mut self) -> ClientFlags {
        let mut flags = self.flags;
        flags.toggle_read_only();
        self.replace(flags);
        flags
    }

    #[cfg(test)]
    pub(in crate::handler) fn insert(&mut self, flag: ClientFlags) {
        let mut flags = self.flags;
        flags.insert(flag);
        self.replace(flags);
    }

    #[cfg(test)]
    pub(in crate::handler) fn remove(&mut self, flag: ClientFlags) {
        let mut flags = self.flags;
        flags.remove(flag);
        self.replace(flags);
    }
}

impl Deref for AttachedClientFlags {
    type Target = ClientFlags;

    fn deref(&self) -> &ClientFlags {
        &self.flags
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Arc;

    use tokio::sync::mpsc;

    use super::{AttachedClientFlags, ClientFlags};
    use crate::pane_io::AttachControlSender;

    fn sender() -> AttachControlSender {
        let (inner, _rx) = mpsc::unbounded_channel();
        AttachControlSender::new(
            inner,
            Arc::new(AtomicUsize::new(0)),
            16,
            Arc::new(AtomicBool::new(false)),
        )
    }

    #[test]
    fn ordinary_flags_do_not_latch() {
        let control_tx = sender();
        let mut flags = AttachedClientFlags::new(ClientFlags::default(), &control_tx);
        flags.replace(ClientFlags::IGNORESIZE);
        assert!(!control_tx.refuses_client_exec_orders());
        assert_eq!(flags.get(), ClientFlags::IGNORESIZE);
    }

    #[test]
    fn read_only_at_registration_latches() {
        let control_tx = sender();
        let flags = AttachedClientFlags::new(ClientFlags::default().with_read_only(), &control_tx);
        assert!(flags.contains(ClientFlags::READONLY));
        assert!(control_tx.refuses_client_exec_orders());
    }

    #[test]
    fn every_later_read_only_insertion_latches_and_removal_never_clears() {
        let control_tx = sender();
        let mut flags = AttachedClientFlags::new(ClientFlags::default(), &control_tx);
        assert_eq!(
            flags.toggle_read_only(),
            ClientFlags::default().with_read_only()
        );
        assert!(control_tx.refuses_client_exec_orders());
        assert_eq!(flags.toggle_read_only(), ClientFlags::default());
        flags.replace(ClientFlags::default());
        assert!(!flags.contains(ClientFlags::READONLY));
        assert!(control_tx.refuses_client_exec_orders());
    }
}
