//! Windows half of the 0.11.1 read-only hardening: the action worker never
//! runs a lock, suspend or detach-exec order under the hardened policy.

use rmux_proto::AttachShellCommand;

use crate::ClientError;

use super::{
    run_attach_action_under_policy, AttachAction, AttachActionExecutor, AttachActionOutcome,
    AttachTerminalPolicy,
};

#[derive(Debug, Default)]
struct RecordingActions {
    calls: Vec<&'static str>,
}

impl AttachActionExecutor for RecordingActions {
    fn handle_lock(&mut self, _command: &AttachShellCommand) -> Result<(), ClientError> {
        self.calls.push("lock");
        Ok(())
    }

    fn handle_legacy_lock(&mut self, _command: &str) -> Result<(), ClientError> {
        self.calls.push("legacy-lock");
        Ok(())
    }

    fn handle_mouse_input_enabled(&mut self, _enabled: bool) -> Result<(), ClientError> {
        self.calls.push("mouse");
        Ok(())
    }

    fn handle_suspend(&mut self) -> Result<(), ClientError> {
        self.calls.push("suspend");
        Ok(())
    }

    fn handle_detach_kill(&mut self) -> Result<(), ClientError> {
        self.calls.push("restore");
        Ok(())
    }

    fn handle_detach_exec(&mut self, _command: &AttachShellCommand) -> Result<(), ClientError> {
        self.calls.push("detach-exec");
        Ok(())
    }

    fn handle_legacy_detach_exec(&mut self, _command: &str) -> Result<(), ClientError> {
        self.calls.push("legacy-detach-exec");
        Ok(())
    }
}

fn shell_command() -> AttachShellCommand {
    AttachShellCommand::new(
        "echo x > marker".to_owned(),
        "cmd.exe".to_owned(),
        "C:\\".to_owned(),
    )
}

fn run(
    policy: AttachTerminalPolicy,
    action: AttachAction,
) -> (AttachActionOutcome, Vec<&'static str>) {
    let mut actions = RecordingActions::default();
    let outcome = run_attach_action_under_policy(&mut actions, policy, action)
        .expect("recording actions never fail");
    (outcome, actions.calls)
}

#[test]
fn hardened_lock_and_suspend_unlock_without_running_anything() {
    for action in [
        AttachAction::Lock(shell_command()),
        AttachAction::LegacyLock("echo x > marker".to_owned()),
        AttachAction::Suspend,
    ] {
        let label = format!("{action:?}");
        let (outcome, calls) = run(AttachTerminalPolicy::hardened(), action);
        assert_eq!(outcome, AttachActionOutcome::Unlock, "{label}");
        assert!(calls.is_empty(), "{label}: {calls:?}");
    }
}

#[test]
fn hardened_detach_exec_restores_and_exits_without_the_command() {
    for action in [
        AttachAction::DetachExec(shell_command()),
        AttachAction::LegacyDetachExec("echo x > marker".to_owned()),
    ] {
        let label = format!("{action:?}");
        let (outcome, calls) = run(AttachTerminalPolicy::hardened(), action);
        assert_eq!(outcome, AttachActionOutcome::Exit, "{label}");
        assert_eq!(calls, ["restore"], "{label}");
    }
}

#[test]
fn hardened_policy_keeps_non_command_actions() {
    let (outcome, calls) = run(
        AttachTerminalPolicy::hardened(),
        AttachAction::MouseInputEnabled(true),
    );
    assert_eq!(outcome, AttachActionOutcome::Continue);
    assert_eq!(calls, ["mouse"]);
    let (outcome, calls) = run(AttachTerminalPolicy::hardened(), AttachAction::DetachKill);
    assert_eq!(outcome, AttachActionOutcome::Exit);
    assert_eq!(calls, ["restore"]);
}

#[test]
fn ordinary_policy_still_runs_every_order() {
    let cases = [
        (
            AttachAction::Lock(shell_command()),
            "lock",
            AttachActionOutcome::Unlock,
        ),
        (
            AttachAction::LegacyLock("echo x".to_owned()),
            "legacy-lock",
            AttachActionOutcome::Unlock,
        ),
        (
            AttachAction::Suspend,
            "suspend",
            AttachActionOutcome::Unlock,
        ),
        (
            AttachAction::DetachExec(shell_command()),
            "detach-exec",
            AttachActionOutcome::Exit,
        ),
        (
            AttachAction::LegacyDetachExec("echo x".to_owned()),
            "legacy-detach-exec",
            AttachActionOutcome::Exit,
        ),
    ];
    for (action, call, expected) in cases {
        let (outcome, calls) = run(AttachTerminalPolicy::ordinary(), action);
        assert_eq!(outcome, expected, "{call}");
        assert_eq!(calls, [call]);
    }
}
