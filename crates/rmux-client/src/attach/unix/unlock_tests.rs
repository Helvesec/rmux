//! Observe the state at the transport publication boundary, before the server
//! can respond. Checking after handle_attach_action returns misses the race.
use super::{
    handle_attach_action, io, Arc, AttachActionContext, AttachLockState, AttachMessage,
    AttachScreenTracker, AttachTerminalPolicy, ClientAttachAction, RawTerminal, Write,
};
use crate::attach::unix::tests::{
    run_selected_test_with_controlling_tty, CONTROLLING_TTY_CASE_ENV,
};
use rmux_proto::{encode_attach_message, AttachShellCommand};

struct UnlockObserver<'a> {
    locked: &'a AttachLockState,
    screen: &'a AttachScreenTracker,
    observations: Vec<(bool, bool)>,
    bytes: Vec<u8>,
}

impl Write for UnlockObserver<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.observations
            .push((self.locked.is_locked(), self.screen.was_stopped()));
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn check_unlock_publication(
    policy: AttachTerminalPolicy,
    terminal: Option<&RawTerminal>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut observations = Vec::new();
    for label in ["lock", "lock-shell", "suspend"] {
        let locked = Arc::new(AttachLockState::default());
        locked.lock();
        let screen = AttachScreenTracker::default();
        let generation = Some(screen.mark_stopped());
        let action = match label {
            "lock" => ClientAttachAction::Lock {
                command: "true".to_owned(),
                stop_generation: generation,
            },
            "lock-shell" => ClientAttachAction::LockShell {
                command: AttachShellCommand::new(
                    "true".to_owned(),
                    "/bin/sh".to_owned(),
                    std::env::current_dir()?.to_string_lossy().into_owned(),
                ),
                stop_generation: generation,
            },
            _ => ClientAttachAction::Suspend {
                stop_generation: generation,
            },
        };
        let mut observer = UnlockObserver {
            locked: &locked,
            screen: &screen,
            observations: Vec::new(),
            bytes: Vec::new(),
        };
        handle_attach_action(
            AttachActionContext {
                raw_terminal: terminal,
                locked: &locked,
                screen_tracker: &screen,
                policy,
            },
            &mut observer,
            action,
        )?;
        assert_eq!(
            observer.bytes,
            encode_attach_message(&AttachMessage::Unlock)?
        );
        observations.push((label, observer.observations));
    }
    assert!(
        observations
            .iter()
            .all(|(_, states)| states == &[(false, false)]),
        "Unlock must publish only after input/output and screen resume: {observations:?}"
    );
    Ok(())
}

#[test]
fn hardened_unlock_resumes_before_transport_publication() -> Result<(), Box<dyn std::error::Error>>
{
    check_unlock_publication(AttachTerminalPolicy::hardened(), None)
}

#[test]
fn ordinary_unlock_resumes_before_transport_publication() -> Result<(), Box<dyn std::error::Error>>
{
    const CASE: &str = "ordinary-unlock-publication";
    if std::env::var(CONTROLLING_TTY_CASE_ENV).as_deref() != Ok(CASE) {
        return run_selected_test_with_controlling_tty(
            module_path!(),
            "ordinary_unlock_resumes_before_transport_publication",
            CASE,
        );
    }
    extern "C" fn observe_suspend(_: libc::c_int) {}
    // SAFETY: this isolated controlling-TTY child installs a no-op handler so
    // suspend/resume completes even when its process group is orphaned.
    let previous = unsafe {
        libc::signal(
            libc::SIGTSTP,
            observe_suspend as *const () as libc::sighandler_t,
        )
    };
    assert_ne!(previous, libc::SIG_ERR);
    let terminal = RawTerminal::from_fd(&io::stdin())?;
    check_unlock_publication(AttachTerminalPolicy::ordinary(), Some(&terminal))
}
