//! T-tiny: the fast `attach-session` path hardens `-r` and leaves `-f` to the
//! full CLI, whose request carries the flags into the same policy rule.

use super::*;
use crate::attach_policy::attach_terminal_policy;

#[test]
fn tiny_attach_read_only_switch_selects_the_hardened_policy() {
    for args in [
        &["-r"][..],
        &["-r", "-t", "demo"][..],
        &["-t", "demo", "-r"][..],
    ] {
        let request = parse_attach_session(&os_args(args)).expect("tiny attach -r fast path");
        assert!(request.read_only, "{args:?}");
        assert!(attach_terminal_policy(&request).is_hardened(), "{args:?}");
    }
    assert_tiny_direct(
        &["rmux", "attach-session", "-r", "-t", "demo"],
        "attach-session",
    );
}

#[test]
fn tiny_attach_without_read_only_keeps_the_ordinary_policy() {
    for args in [&[][..], &["-t", "demo"][..], &["-d", "-t", "demo"][..]] {
        let request = parse_attach_session(&os_args(args)).expect("tiny attach fast path");
        assert!(!attach_terminal_policy(&request).is_hardened(), "{args:?}");
    }
}

#[test]
fn tiny_attach_with_client_flags_falls_back_to_the_full_cli() {
    for args in [
        &["-f", "read-only", "-t", "demo"][..],
        &["-f", "read-only"][..],
        &["-r", "-f", "ignore-size"][..],
    ] {
        assert!(
            parse_attach_session(&os_args(args)).is_none(),
            "{args:?} must reach the full CLI"
        );
    }
    assert_tiny_fallback(&["rmux", "attach-session", "-f", "read-only", "-t", "demo"]);
}
