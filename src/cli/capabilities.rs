use std::ffi::OsString;
use std::io::{self, ErrorKind, Write};

use rmux_core::formats::tmux_format_variable_descriptors;
use rmux_proto::{capabilities_for_features, RMUX_WIRE_VERSION};
use serde_json::json;

use super::scripting_contract::{BINARY_CONTRACT_VERSION, CONTROL_NOTIFICATIONS, JSON_COMMANDS};
use super::ExitFailure;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapabilitiesFormat {
    Human,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CapabilitiesInvocation {
    format: CapabilitiesFormat,
}

pub(super) fn parse_invocation(
    arguments: &[OsString],
) -> Result<Option<CapabilitiesInvocation>, ExitFailure> {
    let Some(command_index) = crate::cli_top_level::top_level_command_index(arguments) else {
        return Ok(None);
    };
    let Some(command) = arguments
        .get(command_index)
        .and_then(|value| value.to_str())
    else {
        return Ok(None);
    };
    if command != "capabilities" {
        return Ok(None);
    }

    let format = parse_capabilities_format(&arguments[command_index + 1..])?;
    Ok(Some(CapabilitiesInvocation { format }))
}

pub(super) fn run(invocation: CapabilitiesInvocation) -> Result<i32, ExitFailure> {
    match invocation.format {
        CapabilitiesFormat::Human => write_stdout(&render_human()),
        CapabilitiesFormat::Json => write_json(),
    }
}

fn parse_capabilities_format(arguments: &[OsString]) -> Result<CapabilitiesFormat, ExitFailure> {
    let mut format = None;
    for argument in arguments {
        match argument.to_str() {
            Some("--human") => set_format(&mut format, CapabilitiesFormat::Human)?,
            Some("--json") => set_format(&mut format, CapabilitiesFormat::Json)?,
            Some("--help") => {
                return Err(ExitFailure::new_stdout(
                    0,
                    "usage: rmux capabilities [--human|--json]\n\n\
                     --json: Emit JSON results on stdout; command errors use text on stderr \
                     with a nonzero exit and empty stdout. Supported unsuccessful results remain JSON",
                ));
            }
            Some(other) => {
                return Err(ExitFailure::new(
                    1,
                    format!("rmux capabilities: unknown argument '{other}'"),
                ));
            }
            None => {
                return Err(ExitFailure::new(
                    1,
                    "rmux capabilities: arguments must be valid UTF-8",
                ));
            }
        }
    }

    Ok(format.unwrap_or(CapabilitiesFormat::Human))
}

fn set_format(
    current: &mut Option<CapabilitiesFormat>,
    next: CapabilitiesFormat,
) -> Result<(), ExitFailure> {
    if current.is_some_and(|current| current != next) {
        return Err(ExitFailure::new(
            1,
            "rmux capabilities: choose only one of --human or --json",
        ));
    }
    *current = Some(next);
    Ok(())
}

fn render_human() -> String {
    let mut output = String::new();
    output.push_str("rmux capabilities\n");
    output.push_str(&format!("version: {}\n", env!("CARGO_PKG_VERSION")));
    output.push_str(&format!(
        "binary_contract_version: {BINARY_CONTRACT_VERSION}\n"
    ));
    output.push_str(&format!("wire_version: {RMUX_WIRE_VERSION}\n"));
    output.push_str("public_contract:\n");
    output.push_str("  - cli\n  - json-output\n  - format-tokens\n  - control-mode\n");
    output.push_str("json_commands:\n");
    for command in JSON_COMMANDS {
        output.push_str(&format!("  - {command}\n"));
    }
    output
}

fn write_json() -> Result<i32, ExitFailure> {
    let report = capabilities_report();

    write_json_value(&report)
}

fn capabilities_report() -> serde_json::Value {
    let capabilities = compiled_protocol_capabilities()
        .into_iter()
        .chain(["scripting.binary_contract.v1", "scripting.json.v1"])
        .collect::<Vec<_>>();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "binary_contract_version": BINARY_CONTRACT_VERSION,
        "wire_version": RMUX_WIRE_VERSION,
        "public_contract": ["cli", "json-output", "format-tokens", "control-mode"],
        "capabilities": capabilities,
        "json_commands": JSON_COMMANDS,
        "format_tokens": tmux_format_variable_descriptors()
            .map(|descriptor| descriptor.name())
            .collect::<Vec<_>>(),
        "control_notifications": CONTROL_NOTIFICATIONS,
        "control_mode": control_mode_contract(),
    })
}

fn compiled_protocol_capabilities() -> Vec<&'static str> {
    capabilities_for_features(cfg!(all(any(unix, windows), feature = "web")))
}

fn control_mode_contract() -> serde_json::Value {
    json!({
        "entrypoint": "rmux -C",
        "line_ending": "\\n",
        "unknown_percent_lines": "ignore",
        "extensions": {
            "%pane-exited": {
                "client_flag": "pane-exited",
                "disable_flag": "!pane-exited",
                "default_enabled": false,
                "scope": "all-sessions",
                "unknown_value": "-",
                "retained_dead_panes": false
            }
        },
        "output_escape": {
            "encoding": "tmux-octal",
            "pattern": "\\ooo",
            "applies_to": ["%output", "%extended-output"]
        },
        "guard_lines": {
            "%begin": ["%begin", "timestamp", "sequence", "flags"],
            "%end": ["%end", "timestamp", "sequence", "flags"],
            "%error": ["%error", "timestamp", "sequence", "flags"]
        },
        "line_shapes": {
            "%output": ["%output", "pane_id", "octal_escaped_bytes"],
            "%extended-output": ["%extended-output", "pane_id", "age", "octal_escaped_bytes"],
            "%pause": ["%pause", "pane_id"],
            "%pane-exited": ["%pane-exited", "pane_id", "status_or_dash", "signal_or_dash"],
            "%continue": ["%continue", "pane_id"],
            "%exit": ["%exit", "reason"],
            "%message": ["%message", "message"],
            "%config-error": ["%config-error", "message"]
        }
    })
}

fn write_json_value(value: &serde_json::Value) -> Result<i32, ExitFailure> {
    let mut stdout = io::stdout().lock();
    match serde_json::to_writer_pretty(&mut stdout, value) {
        Ok(()) => Ok(0),
        Err(error) if error.is_io() && error.io_error_kind() == Some(ErrorKind::BrokenPipe) => {
            Ok(0)
        }
        Err(error) => Err(ExitFailure::new(
            1,
            format!("failed to write capabilities JSON: {error}"),
        )),
    }?;
    match stdout.write_all(b"\n") {
        Ok(()) => Ok(0),
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(0),
        Err(error) => Err(ExitFailure::new(
            1,
            format!("failed to write capabilities JSON: {error}"),
        )),
    }
}

fn write_stdout(output: &str) -> Result<i32, ExitFailure> {
    match io::stdout().lock().write_all(output.as_bytes()) {
        Ok(()) => Ok(0),
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(0),
        Err(error) => Err(ExitFailure::new(
            1,
            format!("failed to write capabilities output: {error}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        capabilities_report, compiled_protocol_capabilities, parse_invocation, CapabilitiesFormat,
    };
    use rmux_core::formats::TMUX_FORMAT_TABLE_NAMES;
    use rmux_proto::CAPABILITY_WEB_SHARE;
    use std::ffi::OsString;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_after_top_level_socket_flags() {
        let invocation = parse_invocation(&args(&["-Ldemo", "capabilities", "--json"]))
            .expect("parse succeeds")
            .expect("capabilities invocation");

        assert_eq!(invocation.format, CapabilitiesFormat::Json);
    }

    #[test]
    fn ignores_other_commands() {
        assert!(parse_invocation(&args(&["list-sessions"]))
            .expect("parse succeeds")
            .is_none());
    }

    #[test]
    fn local_inventory_reports_compiled_web_capability() {
        assert_eq!(
            compiled_protocol_capabilities().contains(&CAPABILITY_WEB_SHARE),
            cfg!(all(any(unix, windows), feature = "web"))
        );
    }

    #[test]
    fn json_format_tokens_are_registered_tmux_inventory_only() {
        let report = capabilities_report();
        let tokens = report["format_tokens"]
            .as_array()
            .expect("format_tokens array")
            .iter()
            .map(|value| value.as_str().expect("string token"))
            .collect::<Vec<_>>();

        assert_eq!(tokens, TMUX_FORMAT_TABLE_NAMES);
        assert!(!tokens.contains(&"command"));
        assert!(!tokens.contains(&"pane_created"));
        assert!(!tokens.contains(&"session_width"));
    }
    #[test]
    fn pane_exit_extension_advertises_explicit_connection_consent_and_fixed_fields() {
        let report = capabilities_report();
        let contract = &report["control_mode"];
        let extension = &contract["extensions"]["%pane-exited"];
        assert_eq!(extension["default_enabled"], false);
        assert_eq!(extension["client_flag"], "pane-exited");
        assert_eq!(extension["disable_flag"], "!pane-exited");
        assert_eq!(extension["scope"], "all-sessions");
        assert_eq!(extension["unknown_value"], "-");
        assert_eq!(extension["retained_dead_panes"], false);
        assert_eq!(
            contract["line_shapes"]["%pane-exited"],
            serde_json::json!([
                "%pane-exited",
                "pane_id",
                "status_or_dash",
                "signal_or_dash"
            ])
        );
        assert!(report["control_notifications"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("%pane-exited")));
    }
}
