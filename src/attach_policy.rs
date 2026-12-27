//! Local attach-terminal policy chosen from the command line of an attach.
//!
//! Every terminal attach entry (`attach-session` on the fast and full paths,
//! and `new-session` when it attaches) builds an [`AttachSessionExt2Request`];
//! this module turns that request into the client-side policy. The rule is
//! sticky and conservative: any read-only or restricted-writer request hardens
//! the client, even when a later `!read-only` token cancels it for the server.
//! Over-hardening never runs a server-chosen command; under-hardening could.

use rmux_client::AttachTerminalPolicy;
use rmux_proto::request::AttachSessionExt2Request;

/// Client-flag names whose presence makes the attached client a spectator.
const HARDENING_FLAG_NAMES: [&str; 3] = ["read-only", "readonly", "restricted-writer"];

/// Returns the local policy for the terminal attach described by `request`.
pub(crate) fn attach_terminal_policy(request: &AttachSessionExt2Request) -> AttachTerminalPolicy {
    if request.read_only || requests_hardening_flag(request.flags.as_deref()) {
        AttachTerminalPolicy::hardened()
    } else {
        AttachTerminalPolicy::ordinary()
    }
}

fn requests_hardening_flag(flags: Option<&[String]>) -> bool {
    flags
        .unwrap_or_default()
        .iter()
        .flat_map(|raw| raw.split(','))
        .any(|name| HARDENING_FLAG_NAMES.contains(&name))
}

#[cfg(test)]
mod tests {
    use rmux_proto::request::AttachSessionExt2Request;

    use super::attach_terminal_policy;

    fn request(read_only: bool, flags: Option<&[&str]>) -> AttachSessionExt2Request {
        AttachSessionExt2Request {
            target: None,
            target_spec: None,
            detach_other_clients: false,
            kill_other_clients: false,
            read_only,
            skip_environment_update: false,
            flags: flags.map(|flags| flags.iter().map(|flag| (*flag).to_owned()).collect()),
            working_directory: None,
            client_terminal: Default::default(),
            client_size: None,
        }
    }

    #[test]
    fn ordinary_attach_requests_keep_the_ordinary_policy() {
        for flags in [
            None,
            Some(&["ignore-size"][..]),
            Some(&["active-pane,no-detach-on-destroy"][..]),
            Some(&["!read-only"][..]),
            Some(&["read-onlyx"][..]),
        ] {
            assert!(
                !attach_terminal_policy(&request(false, flags)).is_hardened(),
                "{flags:?}"
            );
        }
    }

    #[test]
    fn read_only_switch_and_hardening_flags_harden_the_client() {
        assert!(attach_terminal_policy(&request(true, None)).is_hardened());
        for flags in [
            &["read-only"][..],
            &["readonly"][..],
            &["restricted-writer"][..],
            &["ignore-size,read-only"][..],
            &["ignore-size", "readonly"][..],
            // Sticky: a later cancellation never softens the local policy.
            &["read-only,!read-only"][..],
            &["read-only", "!read-only"][..],
        ] {
            assert!(
                attach_terminal_policy(&request(false, Some(flags))).is_hardened(),
                "{flags:?}"
            );
        }
    }
}
