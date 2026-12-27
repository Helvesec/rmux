//! Local attach-terminal policy shared by the Unix and Windows clients.
//!
//! A server may order an attached terminal client to run a lock command, to
//! suspend itself, or to detach and run a command. A read-only spectator must
//! never obey those orders, whatever the server version says: the hardened
//! policy is enforced locally so an older server, or a server that has been
//! told to send them anyway, cannot reach a shell through this client.

/// Local enforcement policy for orders an attach server sends to this client.
///
/// Construct it with [`AttachTerminalPolicy::ordinary`] or
/// [`AttachTerminalPolicy::hardened`]; further policies may be added later.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct AttachTerminalPolicy {
    hardened: bool,
}

impl AttachTerminalPolicy {
    /// Obeys every server order, as attach clients always have.
    #[must_use]
    pub const fn ordinary() -> Self {
        Self { hardened: false }
    }

    /// Refuses server orders that would run a command or stop this client.
    ///
    /// Detach-and-exec orders detach safely: the terminal is restored and the
    /// attach returns `Ok(())`, so the client exits 0 without running the
    /// command. Lock and suspend orders are acknowledged with an immediate
    /// unlock, without running a lock command and without suspending.
    #[must_use]
    pub const fn hardened() -> Self {
        Self { hardened: true }
    }

    /// Returns whether this policy refuses command and suspend orders.
    #[must_use]
    pub const fn is_hardened(self) -> bool {
        self.hardened
    }

    pub(crate) const fn disposition(self, order: ServerTerminalOrder) -> ServerOrderDisposition {
        if !self.hardened {
            return ServerOrderDisposition::Obey;
        }
        match order {
            ServerTerminalOrder::Lock | ServerTerminalOrder::Suspend => {
                ServerOrderDisposition::AcknowledgeWithUnlock
            }
            ServerTerminalOrder::DetachExec => ServerOrderDisposition::DetachSafely,
        }
    }
}

/// Options for [`attach_terminal_with_options`](super::attach_terminal_with_options).
///
/// Capability switches must only be enabled after the daemon advertises the
/// matching capability, exactly as for the older dedicated entry points.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct AttachTerminalOptions {
    policy: AttachTerminalPolicy,
    #[cfg(unix)]
    resize_geometry: bool,
    #[cfg(windows)]
    windows_console_key: bool,
}

impl AttachTerminalOptions {
    /// Ordinary policy with every optional attach-stream capability disabled.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            policy: AttachTerminalPolicy::ordinary(),
            #[cfg(unix)]
            resize_geometry: false,
            #[cfg(windows)]
            windows_console_key: false,
        }
    }

    /// Selects the local policy for server orders.
    #[must_use]
    pub const fn with_policy(mut self, policy: AttachTerminalPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Sends resize events with pixel geometry.
    ///
    /// Enable this only after the daemon advertises the
    /// `stream.attach.resize_geometry` capability.
    #[cfg(unix)]
    #[must_use]
    pub const fn with_resize_geometry(mut self, enabled: bool) -> Self {
        self.resize_geometry = enabled;
        self
    }

    /// Sends Windows console-key attach-stream frames.
    ///
    /// Enable this only after the daemon advertises the
    /// `stream.attach.windows_console_key` capability.
    #[cfg(windows)]
    #[must_use]
    pub const fn with_windows_console_key(mut self, enabled: bool) -> Self {
        self.windows_console_key = enabled;
        self
    }

    /// Returns the selected local policy.
    #[must_use]
    pub const fn policy(self) -> AttachTerminalPolicy {
        self.policy
    }

    #[cfg(unix)]
    pub(crate) const fn resize_geometry(self) -> bool {
        self.resize_geometry
    }

    #[cfg(windows)]
    pub(crate) const fn windows_console_key(self) -> bool {
        self.windows_console_key
    }
}

/// Server orders that make a terminal client act outside the attach stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ServerTerminalOrder {
    /// `Lock`, `LockShellCommand` and the Windows legacy lock.
    Lock,
    /// `Suspend`.
    Suspend,
    /// `DetachExec`, `DetachExecShellCommand` and the Windows legacy form.
    DetachExec,
}

/// What the client does with a [`ServerTerminalOrder`] under its policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ServerOrderDisposition {
    /// Run the order as the server asked.
    Obey,
    /// Run nothing and answer `Unlock` at once so the server resumes output.
    AcknowledgeWithUnlock,
    /// Run nothing, restore the terminal and finish the attach successfully.
    DetachSafely,
}

#[cfg(test)]
mod tests {
    use super::{
        AttachTerminalOptions, AttachTerminalPolicy, ServerOrderDisposition, ServerTerminalOrder,
    };

    const ORDERS: [ServerTerminalOrder; 3] = [
        ServerTerminalOrder::Lock,
        ServerTerminalOrder::Suspend,
        ServerTerminalOrder::DetachExec,
    ];

    #[test]
    fn ordinary_policy_obeys_every_server_order() {
        let policy = AttachTerminalPolicy::ordinary();
        assert!(!policy.is_hardened());
        assert_eq!(policy, AttachTerminalPolicy::default());
        for order in ORDERS {
            assert_eq!(policy.disposition(order), ServerOrderDisposition::Obey);
        }
    }

    #[test]
    fn hardened_policy_never_obeys_a_command_or_suspend_order() {
        let policy = AttachTerminalPolicy::hardened();
        assert!(policy.is_hardened());
        assert_eq!(
            policy.disposition(ServerTerminalOrder::Lock),
            ServerOrderDisposition::AcknowledgeWithUnlock
        );
        assert_eq!(
            policy.disposition(ServerTerminalOrder::Suspend),
            ServerOrderDisposition::AcknowledgeWithUnlock
        );
        assert_eq!(
            policy.disposition(ServerTerminalOrder::DetachExec),
            ServerOrderDisposition::DetachSafely
        );
    }

    #[test]
    fn default_options_keep_the_ordinary_policy() {
        let options = AttachTerminalOptions::new();
        assert_eq!(options, AttachTerminalOptions::default());
        assert_eq!(options.policy(), AttachTerminalPolicy::ordinary());
        let hardened = options.with_policy(AttachTerminalPolicy::hardened());
        assert!(hardened.policy().is_hardened());
    }
}
