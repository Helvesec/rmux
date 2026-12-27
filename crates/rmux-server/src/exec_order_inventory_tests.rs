//! Inventory of the client exec orders a read-only client must never receive.
//! The hardened behaviour itself is tested in `hardened_exec_orders_tests`.

use super::*;

/// Inventory of every production mention of a client exec order, as an
/// internal control or as a wire message. Adding a producer or a consumer
/// changes this list and must be reviewed: a producer has to check
/// `refuses_client_exec_orders()` under the `active_attach` lock before any
/// state change, and must not treat `AttachControlSendError::ExecOrderRefused`
/// as a stale client.
#[test]
fn client_exec_order_mentions_are_inventoried() {
    const NAMES: [&str; 8] = [
        "AttachControl::DetachExecShellCommand",
        "AttachControl::LockShellCommand",
        "AttachControl::Suspend",
        "AttachMessage::DetachExecShellCommand",
        "AttachMessage::DetachExec(",
        "AttachMessage::LockShellCommand",
        "AttachMessage::Lock(",
        "AttachMessage::Suspend",
    ];
    fn walk(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("source directory is readable") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                walk(&path, files);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                files.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut found = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(&root)
            .expect("walked below the source root")
            .to_string_lossy()
            .replace('\\', "/");
        if relative.contains("test") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("source file is readable");
        for name in NAMES {
            let count = source.matches(name).count();
            if count > 0 {
                found.push(format!("{relative} {name} {count}"));
            }
        }
    }
    found.sort();
    let expected = [
        // Delivery: downgrades `-E` for a refusing client under the send lock.
        "handler/attach_support/control_delivery.rs AttachControl::DetachExecShellCommand 3",
        // Producers, each guarded before any state change.
        "handler/client_support/detach.rs AttachControl::DetachExecShellCommand 2",
        "handler/client_support/suspend.rs AttachControl::Suspend 1",
        "handler/lock_support.rs AttachControl::LockShellCommand 1",
        // The idle-lock unit test inside the timer module.
        "handler/lock_support/session_lock_timer.rs AttachControl::LockShellCommand 1",
        // Rejected when received from a client.
        "pane_io/attach_input_dispatch.rs AttachMessage::DetachExec( 1",
        "pane_io/attach_input_dispatch.rs AttachMessage::DetachExecShellCommand 1",
        "pane_io/attach_input_dispatch.rs AttachMessage::Lock( 1",
        "pane_io/attach_input_dispatch.rs AttachMessage::LockShellCommand 1",
        "pane_io/attach_input_dispatch.rs AttachMessage::Suspend 1",
        // The sender backstop's own unit tests.
        "pane_io/attach_control/exec_order.rs AttachControl::DetachExecShellCommand 1",
        "pane_io/attach_control/exec_order.rs AttachControl::LockShellCommand 1",
        "pane_io/attach_control/exec_order.rs AttachControl::Suspend 2",
        // Consumers translating a delivered control into its wire message.
        "pane_io/control.rs AttachControl::DetachExecShellCommand 1",
        "pane_io/control.rs AttachControl::LockShellCommand 1",
        "pane_io/control.rs AttachControl::Suspend 1",
        "pane_io/control.rs AttachMessage::DetachExecShellCommand 1",
        "pane_io/control.rs AttachMessage::LockShellCommand 1",
        "pane_io/control.rs AttachMessage::Suspend 1",
        "pane_io/forward/control.rs AttachControl::DetachExecShellCommand 1",
        "pane_io/forward/control.rs AttachControl::LockShellCommand 1",
        "pane_io/forward/control.rs AttachControl::Suspend 1",
        "pane_io/forward/control.rs AttachMessage::DetachExecShellCommand 1",
        "pane_io/forward/control.rs AttachMessage::LockShellCommand 1",
        "pane_io/forward/control.rs AttachMessage::Suspend 1",
        "pane_io/lifecycle.rs AttachControl::DetachExecShellCommand 1",
        "pane_io/lifecycle.rs AttachControl::LockShellCommand 1",
        "pane_io/lifecycle.rs AttachControl::Suspend 1",
        "pane_io/lifecycle.rs AttachMessage::DetachExecShellCommand 1",
        // The wire framing unit test.
        "pane_io/wire.rs AttachMessage::DetachExecShellCommand 1",
        // The web share view never forwards them to a browser.
        "handler/web_support/stream.rs AttachMessage::DetachExec( 1",
        "handler/web_support/stream.rs AttachMessage::DetachExecShellCommand 1",
        "handler/web_support/stream.rs AttachMessage::Lock( 1",
        "handler/web_support/stream.rs AttachMessage::LockShellCommand 1",
        "handler/web_support/stream.rs AttachMessage::Suspend 1",
    ];
    let mut expected = expected.map(str::to_owned).to_vec();
    expected.sort();
    assert_eq!(found, expected);
}
