use super::*;
#[cfg(not(target_has_atomic = "64"))]
use portable_atomic::AtomicU64;
use rmux_proto::{
    encode_frame, CommandOutput, FrameDecoder, HandshakeResponse, Request,
    RuntimeCommandExecutionResponse, ShowOptionsResponse, CAPABILITY_CLI_RUNTIME_COMMAND_EXPANSION,
};
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
#[cfg(target_has_atomic = "64")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

static NEXT: AtomicU64 = AtomicU64::new(0);

fn accept_probe(listener: UnixListener) -> std::os::unix::net::UnixStream {
    listener.set_nonblocking(true).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                // Darwin inherits O_NONBLOCK from the listener. The protocol
                // probes use blocking reads with deadlines on every Unix host.
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "alias probe never connected"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(error) => panic!("alias probe accept: {error}"),
        }
    }
}

// Exercise the public dispatch decision, not only its final execution helper:
// the regression added an earlier full-argv expansion outside that helper.
fn dispatch(arguments: &[&str], aliases: &str, canonical: Option<&str>) -> RuntimeAliasDispatch {
    dispatch_with_capability(arguments, aliases, canonical, true)
}

fn dispatch_with_capability(
    arguments: &[&str],
    aliases: &str,
    canonical: Option<&str>,
    supports_expansion: bool,
) -> RuntimeAliasDispatch {
    let path = std::env::temp_dir().join(format!(
        "rmux-alias-perf-{}-{}.sock",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let listener = UnixListener::bind(&path).unwrap();
    let expected: Vec<String> = arguments.iter().map(|s| (*s).to_owned()).collect();
    let aliases = aliases.to_owned();
    let canonical = canonical.map(str::to_owned);
    let server = std::thread::spawn(move || {
        let mut stream = accept_probe(listener);
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut decoder = FrameDecoder::new();
        let mut bytes = [0; 8192];
        let mut requests = Vec::new();
        loop {
            let request = loop {
                if let Some(request) = decoder.next_frame::<Request>().unwrap() {
                    break Some(request);
                }
                let n = stream.read(&mut bytes).unwrap();
                if n == 0 {
                    break None;
                }
                decoder.push_bytes(&bytes[..n]);
            };
            let Some(request) = request else { break };
            let response = match request {
                Request::Handshake(_) => {
                    requests.push("handshake");
                    Response::Handshake(HandshakeResponse {
                        wire_version: RMUX_WIRE_VERSION,
                        capabilities: if supports_expansion {
                            vec![CAPABILITY_CLI_RUNTIME_COMMAND_EXPANSION.to_owned()]
                        } else {
                            vec![]
                        },
                    })
                }
                Request::ShowOptions(request) => {
                    requests.push("aliases");
                    assert_eq!(request.name.as_deref(), Some("command-alias"));
                    assert!(request.value_only);
                    let output = if request.value_only {
                        decode_command_alias_definitions(aliases.as_bytes())
                            .unwrap()
                            .join("\n")
                    } else {
                        aliases.clone()
                    };
                    Response::ShowOptions(ShowOptionsResponse {
                        scope: OptionScopeSelector::ServerGlobal,
                        output: CommandOutput::from_stdout(output),
                    })
                }
                Request::SourceFile(_) => {
                    requests.push("expand");
                    // A full-argv expansion with no matching alias is the
                    // deterministic performance failure on the uncorrected head.
                    let canonical = canonical
                        .as_ref()
                        .expect("unaliased argv must not be expanded before execution");
                    Response::SourceFile(SourceFileResponse::from_output(
                        CommandOutput::from_stdout(canonical.clone()),
                    ))
                }
                Request::RuntimeCommandExecutionV2(offer) => {
                    requests.push("execute");
                    assert_eq!(offer.arguments, expected);
                    Response::RuntimeCommandExecution(Box::new(
                        RuntimeCommandExecutionResponse::Complete {
                            command_name: expected[0].clone(),
                            stdout: vec![],
                            error: None,
                            exit_status: 0,
                        },
                    ))
                }
                request => panic!("unexpected request: {request:?}"),
            };
            stream.write_all(&encode_frame(&response).unwrap()).unwrap();
        }
        assert_eq!(requests.iter().filter(|r| **r == "aliases").count(), 1);
        assert_eq!(
            requests.iter().filter(|r| **r == "expand").count(),
            usize::from(canonical.is_some())
        );
        requests
    });
    let mut argv = vec![
        OsString::from("rmux"),
        OsString::from("-S"),
        path.as_os_str().to_owned(),
    ];
    argv.extend(arguments.iter().map(|arg| OsString::from(*arg)));
    let TinyInvocation::Direct(command) = TinyInvocation::parse(&argv) else {
        panic!("direct invocation");
    };
    let mut connection = TinyCommandConnection::disconnected(&path);
    let result = command.runtime_alias_dispatch(&argv, &mut connection);
    drop(connection);
    let requests = server.join();
    std::fs::remove_file(path).unwrap();
    let requests = requests.unwrap();
    let result = result.unwrap();
    assert_eq!(
        requests.iter().filter(|r| **r == "execute").count(),
        usize::from(matches!(result, RuntimeAliasDispatch::Complete(0)))
    );
    result
}

#[test]
fn unaliased_heavy_status_format_is_transferred_only_once() {
    let format = "#{session_name}:#{window_index}:#{pane_index}:#{window_panes}:#{?pane_active,active,inactive}|".repeat(80);
    for aliases in [
        "",
        "command-alias[20] 'display-message-extra=split-window -k'\n",
    ] {
        assert!(matches!(
            dispatch(
                &["display-message", "-p", "-F", &format, "-t", "perf"],
                aliases,
                None
            ),
            RuntimeAliasDispatch::Complete(0)
        ));
    }
}

#[test]
fn sibling_unaliased_commands_skip_argument_expansion() {
    for arguments in [
        &["list-sessions"][..],
        &["has-session", "-t", "perf"],
        &["list-windows", "-t", "perf"],
        &["list-panes", "-t", "perf"],
        &["capture-pane", "-p"],
        &["resize-pane", "-t", "perf", "-x", "100"],
        &["split-window", "-d", "-t", "perf"],
        &["set-option", "-g", "status", "on"],
        &["set-window-option", "-g", "automatic-rename", "off"],
        &["show-options", "-g"],
        &["show-window-options", "-g"],
        &["new-window", "-d", "-t", "perf"],
        &["rename-window", "-t", "perf:0", "renamed"],
        &["select-window", "-t", "perf:0"],
        &["kill-pane", "-t", "perf:0.0"],
        &["join-pane", "-d", "-s", "perf:1.0", "-t", "perf:0.0"],
        &["kill-session", "-t", "perf"],
    ] {
        assert!(matches!(
            dispatch(arguments, "", None),
            RuntimeAliasDispatch::Complete(0)
        ));
    }
}

#[test]
fn aliased_commands_keep_explicit_admission_before_execution() {
    for canonical in [
        "split-window -dk",
        "new-pane -d -x30 -y8 -X3 -Y4",
        "set-pane-placement floating",
        "set-environment -g BEFORE yes ; split-window -k",
    ] {
        assert!(matches!(
            dispatch(
                &["list-sessions"],
                "command-alias[20] 'list-sessions=probe'\n",
                Some(canonical)
            ),
            RuntimeAliasDispatch::FullHelper
        ));
    }
    assert!(matches!(
        dispatch(
            &["list-sessions"],
            "command-alias[20] 'list-sessions=display-message -p hello'\n",
            Some("display-message -p hello")
        ),
        RuntimeAliasDispatch::Complete(0)
    ));
}

#[test]
fn legacy_server_without_expansion_keeps_direct_or_helper_routing() {
    assert!(matches!(
        dispatch_with_capability(&["list-sessions"], "", None, false),
        RuntimeAliasDispatch::Direct
    ));
    assert!(matches!(
        dispatch_with_capability(
            &["list-sessions"],
            "command-alias[20] 'list-sessions=display-message -p hello'\n",
            None,
            false
        ),
        RuntimeAliasDispatch::FullHelper
    ));
}

#[test]
fn multiline_alias_values_conservatively_keep_preflight() {
    // Value-only output loses array entry boundaries; a false positive must
    // retain read-only expansion rather than mistake it for a missing alias.
    assert!(matches!(
        dispatch(
            &["list-sessions"],
            "command-alias[20] \"unrelated=display-message -p \\nlist-sessions=split-window -k\"\n",
            Some("list-sessions")
        ),
        RuntimeAliasDispatch::Complete(0)
    ));
}

// Each step consumes one request. Withhold the handshake reply until both
// pipelined requests arrive, or close without replying to model daemon exit.
fn probe(
    arguments: &[&str],
    steps: Vec<(&'static str, Vec<u8>)>,
) -> Result<RuntimeAliasDispatch, String> {
    let path = env::temp_dir().join(format!(
        "rmux-alias-wire-{}-{}.sock",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let listener = UnixListener::bind(&path).unwrap();
    let server = std::thread::spawn(move || {
        let mut stream = accept_probe(listener);
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut decoder = FrameDecoder::new();
        let mut bytes = [0; 8192];
        for (expected, reply) in steps {
            let request = loop {
                if let Some(request) = decoder.next_frame::<Request>().unwrap() {
                    break request;
                }
                let n = stream.read(&mut bytes).unwrap();
                assert_ne!(n, 0, "missing {expected}");
                decoder.push_bytes(&bytes[..n]);
            };
            assert_eq!(request.command_name(), expected);
            stream.write_all(&reply).unwrap();
        }
        // Darwin reports ENOTCONN if the client already closed after refusal.
        if let Err(error) = stream.shutdown(std::net::Shutdown::Write) {
            assert_eq!(error.kind(), io::ErrorKind::NotConnected);
        }
        assert!(decoder.remaining_bytes().is_empty());
        assert_eq!(
            stream.read(&mut bytes).unwrap(),
            0,
            "unexpected extra request"
        );
    });
    let mut argv = os_args(&["rmux", "-S"]);
    argv.push(path.clone().into());
    argv.extend(os_args(arguments));
    let TinyInvocation::Direct(command) = TinyInvocation::parse(&argv) else {
        panic!("expected direct invocation: {arguments:?}");
    };
    let mut connection = TinyCommandConnection::disconnected(&path);
    let result = command.runtime_alias_dispatch(&argv, &mut connection);
    assert!(
        connection.connection.is_none(),
        "discard the failed connection"
    );
    server.join().unwrap();
    std::fs::remove_file(path).unwrap();
    result
}

fn handshake(expansion: bool) -> Vec<u8> {
    encode_frame(&Response::Handshake(HandshakeResponse {
        wire_version: RMUX_WIRE_VERSION,
        capabilities: if expansion {
            vec![CAPABILITY_CLI_RUNTIME_COMMAND_EXPANSION.to_owned()]
        } else {
            vec![]
        },
    }))
    .unwrap()
}

fn wire_error(got: u32) -> Vec<u8> {
    encode_frame(&Response::Error(ErrorResponse {
        error: RmuxError::UnsupportedWireVersion {
            got,
            minimum: RMUX_WIRE_VERSION,
            maximum: RMUX_WIRE_VERSION,
        },
    }))
    .unwrap()
}

fn snapshot(aliases: &str) -> Vec<u8> {
    encode_frame(&Response::ShowOptions(ShowOptionsResponse {
        scope: OptionScopeSelector::ServerGlobal,
        output: CommandOutput::from_stdout(aliases),
    }))
    .unwrap()
}

fn expect_helper(args: &[&str], steps: Vec<(&'static str, Vec<u8>)>) {
    assert!(
        matches!(
            probe(args, steps).unwrap(),
            RuntimeAliasDispatch::FullHelper
        ),
        "{args:?}"
    );
}

#[test]
fn previous_wire_refusal_during_alias_preflight_keeps_full_helper() {
    for got in 1..RMUX_WIRE_VERSION {
        let steps = vec![("handshake", vec![]), ("show-options", wire_error(got))];
        expect_helper(&["list-sessions"], steps);
    }
}

#[test]
fn previous_wire_refusal_in_alias_snapshot_keeps_full_helper() {
    let replies = [handshake(true), wire_error(1)].concat();
    expect_helper(
        &["ls"],
        vec![("handshake", vec![]), ("show-options", replies)],
    );
}

#[test]
fn previous_wire_refusal_expanding_a_matching_alias_keeps_full_helper() {
    let replies = [handshake(true), snapshot("list-sessions=probe")].concat();
    let steps = vec![
        ("handshake", vec![]),
        ("show-options", replies),
        ("source-file", wire_error(1)),
    ];
    expect_helper(&["list-sessions"], steps);
}

#[test]
fn previous_wire_refusal_during_direct_expansion_keeps_full_helper() {
    if run_in_contexts(&["outside"]) {
        return;
    }
    for args in [
        &["start-server"][..],
        &["source-file", "input.conf"],
        &["send-keys", "-t", "demo", "x"],
    ] {
        let steps = vec![
            ("handshake", handshake(true)),
            ("source-file", wire_error(1)),
        ];
        expect_helper(args, steps);
    }
}

#[test]
fn previous_wire_refusal_in_legacy_alias_response_keeps_full_helper() {
    let steps = vec![
        ("handshake", handshake(false)),
        ("show-options", wire_error(1)),
    ];
    expect_helper(&["start-server"], steps);
}

#[test]
fn previous_wire_frame_in_legacy_alias_probe_keeps_full_helper() {
    // The decoder rejects the envelope before it can yield a Response::Error.
    let mut old_frame = snapshot("");
    old_frame[1] = 1;
    let steps = vec![("handshake", handshake(false)), ("show-options", old_frame)];
    expect_helper(&["start-server"], steps);
}

#[test]
fn kill_server_keeps_direct_legacy_shutdown() {
    for steps in [
        vec![("handshake", wire_error(1))],
        vec![
            ("handshake", handshake(true)),
            ("source-file", wire_error(1)),
        ],
        vec![
            ("handshake", handshake(false)),
            ("show-options", wire_error(1)),
        ],
    ] {
        assert!(matches!(
            probe(&["kill-server"], steps),
            Ok(RuntimeAliasDispatch::Direct)
        ));
    }
}

#[test]
fn non_previous_versions_and_execution_refusals_stay_terminal() {
    for got in [0, RMUX_WIRE_VERSION, RMUX_WIRE_VERSION + 1] {
        for replies in [wire_error(got), [handshake(true), wire_error(got)].concat()] {
            assert!(probe(
                &["list-sessions"],
                vec![("handshake", vec![]), ("show-options", replies)]
            )
            .is_err());
        }
    }
    let replies = [handshake(true), snapshot("")].concat();
    assert!(probe(
        &["list-sessions"],
        vec![
            ("handshake", vec![]),
            ("show-options", replies),
            ("runtime-command-execution-v2", wire_error(1))
        ]
    )
    .is_err());
}

// Isolate nested-session state from the parallel test process.
fn run_in_contexts(contexts: &[&str]) -> bool {
    const CHILD: &str = "RMUX_TEST_ALIAS_CONTEXT";
    if env::var_os(CHILD).is_some() {
        return false;
    }
    let executable =
        rmux_os::build_identity::resolve(env::current_exe().unwrap().as_os_str()).unwrap();
    for &context in contexts {
        let mut child = std::process::Command::new(&executable);
        child
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(CHILD, context)
            .env_remove("RMUX")
            .env_remove("TMUX")
            .env_remove("RMUX_PANE")
            .env_remove("TMUX_PANE");
        if context != "outside" {
            child.env(context, "outer-session,123,0");
        }
        let output = child.output().unwrap();
        assert!(output.status.success(), "{context}: {output:?}");
    }
    true
}

#[test]
fn exiting_daemon_keeps_startup_fallback_without_retrying_ordinary_commands() {
    if run_in_contexts(&["outside"]) {
        return;
    }
    for args in [
        &["start-server"][..],
        // Linux new-session validates readiness before probing aliases.
        #[cfg(not(target_os = "linux"))]
        &["new-session", "-d"],
        &["attach-session"],
    ] {
        for steps in [
            vec![("handshake", vec![])],
            vec![("handshake", handshake(true)), ("source-file", vec![])],
        ] {
            expect_helper(args, steps);
        }
    }
    for reply in [vec![], handshake(true)] {
        assert!(probe(
            &["list-sessions"],
            vec![("handshake", vec![]), ("show-options", reply)]
        )
        .is_err());
    }
}

#[test]
fn nested_attach_delegates_without_connecting_to_the_daemon() {
    if run_in_contexts(&["RMUX", "TMUX"]) {
        return;
    }
    let path = std::env::temp_dir().join(format!("rmux-nested-attach-{}.sock", std::process::id()));
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let argv = [
        OsString::from("rmux"),
        OsString::from("-S"),
        path.as_os_str().to_owned(),
        OsString::from("attach-session"),
    ];
    let TinyInvocation::Direct(command) = TinyInvocation::parse(&argv) else {
        panic!("direct invocation");
    };
    let mut connection = TinyCommandConnection::disconnected(&path);
    assert!(matches!(
        command.runtime_alias_dispatch(&argv, &mut connection),
        Ok(RuntimeAliasDispatch::FullHelper)
    ));
    let result = listener.accept();
    drop(listener);
    std::fs::remove_file(path).unwrap();
    assert!(
        matches!(result, Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
        "nested attach must delegate before connecting"
    );
}
