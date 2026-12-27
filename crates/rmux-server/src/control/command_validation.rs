use rmux_core::command_parser::{
    check_argv_length, check_tmux_arguments, CommandArgument, ParsedCommand, ParsedCommands,
};
use rmux_proto::RmuxError;

const CONTROL_COMMAND_MAX_ARGUMENTS: usize = 1000;
const CONTROL_COMMAND_MAX_COUNT: usize = 1024;

pub(super) fn validate_control_command_arguments(
    commands: ParsedCommands,
) -> Result<ParsedCommands, RmuxError> {
    let mut command_count = 0;
    validate_control_commands(&commands, &mut command_count)?;
    Ok(commands)
}

fn validate_control_commands(
    commands: &ParsedCommands,
    command_count: &mut usize,
) -> Result<(), RmuxError> {
    for command in commands.commands() {
        *command_count = command_count.saturating_add(1);
        if *command_count > CONTROL_COMMAND_MAX_COUNT {
            return Err(RmuxError::Server(format!(
                "too many commands: {command_count} (maximum {CONTROL_COMMAND_MAX_COUNT})"
            )));
        }
        validate_control_command(command, command_count)?;
    }
    Ok(())
}

fn validate_control_command(
    command: &ParsedCommand,
    command_count: &mut usize,
) -> Result<(), RmuxError> {
    let argument_count = command.arguments().len();
    if argument_count > CONTROL_COMMAND_MAX_ARGUMENTS {
        if command.name() != "send-keys" {
            return Err(RmuxError::Server(format!(
                "too many arguments: {argument_count} (maximum {CONTROL_COMMAND_MAX_ARGUMENTS})"
            )));
        }
        // Hex writes need one argument per byte. Admit larger key lists within
        // the CLI budget without shrinking control's existing long-literal allowance.
        check_argv_length(command).map_err(|error| RmuxError::Server(error.to_string()))?;
    }

    for argument in command.arguments() {
        if let CommandArgument::Commands(nested) = argument {
            validate_control_commands(nested, command_count)?;
        }
    }
    // tmux builds nested brace blocks before the command that carries them,
    // and rejects the whole line as a parse error before anything runs.
    check_tmux_arguments(command).map_err(|error| RmuxError::Server(error.to_string()))
}

#[cfg(test)]
mod tests {
    use rmux_core::command_parser::CommandParser;

    use super::{validate_control_command_arguments, CONTROL_COMMAND_MAX_COUNT};

    async fn assert_control_hex_delivery(count: usize) {
        use crate::control::{ControlModeUpgrade, CONTROL_SERVER_EVENT_CAPACITY};
        use crate::handler::RequestHandler;
        use crate::test_shell::final_sink::{create_final_sink_session, FinalSinkSlot};
        use rmux_proto::{ControlMode, PaneTarget, SessionName};
        use std::fmt::Write;

        let handler = RequestHandler::new();
        let session = SessionName::new("control").unwrap();
        // Printable bytes also round-trip through the Windows console child.
        let expected: Vec<_> = (b'a'..=b'z').cycle().take(count).collect();
        let mut line = String::from("send-keys -t control:0.0 -H");
        for byte in &expected {
            write!(line, " {byte:02x}").unwrap();
        }
        let commands = handler
            .parse_control_commands(&line)
            .await
            .and_then(validate_control_command_arguments)
            .expect("control accepts the complete hex write");

        let slot = FinalSinkSlot::new("control-hex", &expected, false);
        create_final_sink_session(&handler, &session, &slot).await;
        handler
            .wait_for_pane_startup_to_finish_for_test(&PaneTarget::new(session.clone(), 0))
            .await;
        slot.wait_until_ready();

        let pid = std::process::id();
        let (tx, _rx) = tokio::sync::mpsc::channel(CONTROL_SERVER_EVENT_CAPACITY);
        handler
            .register_control_with_closing(
                pid,
                ControlModeUpgrade {
                    mode: ControlMode::Plain,
                    terminal_context: Default::default(),
                    initial_command_count: 0,
                },
                tx,
                Default::default(),
            )
            .await;
        let attach = handler
            .parse_control_commands("attach-session -t control")
            .await
            .unwrap();
        let result = handler.execute_control_commands(pid, attach).await;
        assert!(result.error.is_none(), "{result:?}");
        let result = handler.execute_control_commands(pid, commands).await;
        assert!(result.error.is_none(), "{result:?}");
        slot.assert_application_bytes("send-keys -H through control mode");
    }

    #[tokio::test]
    async fn control_hex_delivers_997_bytes() {
        assert_control_hex_delivery(997).await;
    }

    #[tokio::test]
    async fn control_hex_delivers_998_bytes() {
        assert_control_hex_delivery(998).await;
    }

    #[tokio::test]
    async fn control_hex_delivers_2048_bytes() {
        assert_control_hex_delivery(2048).await;
    }

    #[tokio::test]
    async fn large_control_send_keys_obeys_the_cli_byte_limit() {
        let handler = crate::handler::RequestHandler::new();
        let keys = " 61".repeat(5452);
        // Only the target length changes, so both commands have the same argc.
        let at_limit = format!("send-keys -t control1:0.0 -H{keys}");
        let over_limit = format!("send-keys -t control12:0.0 -H{keys}");
        assert_eq!(at_limit.len(), 16 * 1024);
        let cli = CommandParser::new();
        cli.parse_arguments(at_limit.split_ascii_whitespace())
            .unwrap();
        let error = cli
            .parse_arguments(over_limit.split_ascii_whitespace())
            .unwrap_err();

        let parsed = handler.parse_control_commands(&at_limit).await.unwrap();
        validate_control_command_arguments(parsed).unwrap();
        let parsed = handler.parse_control_commands(&over_limit).await.unwrap();
        assert_eq!(
            validate_control_command_arguments(parsed).unwrap_err(),
            rmux_proto::RmuxError::Server(error.to_string())
        );
        // A single long literal was already valid within the control line budget.
        let literal = format!("send-keys -l {}", "x".repeat(16 * 1024));
        let parsed = handler.parse_control_commands(&literal).await.unwrap();
        validate_control_command_arguments(parsed).unwrap();
    }

    #[test]
    fn large_send_keys_preserves_aliases_nested_checks_and_sibling_limits() {
        let keys = " 61".repeat(1001);
        let validate = |line: &str| {
            validate_control_command_arguments(CommandParser::new().parse(line).unwrap())
        };
        validate(&format!("if-shell -F 1 {{ send -H{keys} }}")).unwrap();
        validate(&format!("send-keys -l{keys}")).unwrap();
        assert_eq!(
            validate(&format!("send-keys -Q{keys}")).unwrap_err(),
            rmux_proto::RmuxError::Server("command send-keys: unknown flag -Q".into())
        );
        for name in ["send-prefix", "display-message", "bind-key"] {
            assert_eq!(
                validate(&format!("{name}{keys}")).unwrap_err(),
                rmux_proto::RmuxError::Server("too many arguments: 1001 (maximum 1000)".into())
            );
        }
    }

    #[test]
    fn aggregate_command_limit_counts_nested_lists() {
        let nested = "start-server;".repeat(CONTROL_COMMAND_MAX_COUNT);
        let parsed = CommandParser::new()
            .parse(&format!("if-shell -F 1 {{ {nested} }}"))
            .expect("large nested command list parses");

        let error = validate_control_command_arguments(parsed)
            .expect_err("outer and nested commands must share one aggregate limit");
        assert!(error.to_string().contains("too many commands"), "{error}");
    }

    #[test]
    fn tmux_argument_errors_reject_the_line_nested_blocks_first() {
        for (line, cause) in [
            (
                "display-message -p -:",
                "command display-message: invalid flag -:",
            ),
            (
                "display-message -p FIRST ; display-message -Q",
                "command display-message: unknown flag -Q",
            ),
            (
                "if-shell -F 1 -Z { display-message -Q }",
                "command display-message: unknown flag -Q",
            ),
        ] {
            let parsed = CommandParser::new().parse(line).expect("line parses");
            let error = validate_control_command_arguments(parsed)
                .expect_err("tmux rejects this line before running it");
            assert_eq!(
                error,
                rmux_proto::RmuxError::Server(cause.to_owned()),
                "{line}"
            );
        }
    }
}
