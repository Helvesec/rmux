use super::*;
use rmux_proto::{
    encode_frame, CommandOutput, DaemonStatusResponse, FrameDecoder, HandshakeResponse,
    NewSessionResponse, Request, CAPABILITY_CLI_RUNTIME_COMMAND_EXPANSION,
    CAPABILITY_DAEMON_STATUS,
};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

// Each case owns its environment, endpoint and protocol peer. No daemon or
// helper is launched, and the normal startup validator is exercised unchanged.
fn isolated(case: &str) -> bool {
    const CHILD: &str = "RMUX_TEST_NEW_SESSION_CONNECTION";
    if env::var(CHILD).as_deref() == Ok(case) {
        return false;
    }
    let exe = env::current_exe().unwrap();
    let output = std::process::Command::new(&exe)
        .args([
            "--exact",
            &format!("tiny_main::tests::new_session_connection::{case}"),
            "--nocapture",
        ])
        .env(CHILD, case)
        .env("RMUX_FULL_BINARY_PATH", &exe)
        .env_remove("RMUX")
        .env_remove("RMUX_PANE")
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .output()
        .unwrap();
    print!("{}", String::from_utf8_lossy(&output.stdout));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

#[derive(Clone, Copy, Default)]
struct Behavior {
    loading: bool,
    stale: bool,
    incompatible: bool,
    alias: bool,
    legacy: bool,
    close_after_alias: bool,
    canonical: Option<&'static str>,
}

struct Peer {
    path: PathBuf,
    events: Arc<Mutex<Vec<(usize, &'static str)>>>,
    stop: mpsc::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Peer {
    fn new(behavior: Behavior) -> Self {
        let root = env::temp_dir().join(format!("ns-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = root.join("s");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let log = events.clone();
        let (stop, stopped) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut id = 0;
            loop {
                if stopped.try_recv().is_ok() {
                    break;
                }
                match listener.accept() {
                    Ok((stream, _)) => {
                        id += 1;
                        log.lock().unwrap().push((id, "connect"));
                        serve(stream, id, behavior, &log);
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(e) => panic!("accept: {e}"),
                }
            }
        });
        Self {
            path,
            events,
            stop,
            thread: Some(thread),
        }
    }

    fn invocation(&self) -> (Vec<OsString>, Box<TinyCommand>, TinyCommandConnection) {
        let args = vec![
            OsString::from("rmux"),
            OsString::from("-S"),
            self.path.clone().into(),
            OsString::from("new-session"),
            OsString::from("-d"),
            OsString::from("-s"),
            OsString::from("proof"),
        ];
        let TinyInvocation::Direct(command) = TinyInvocation::parse(&args) else {
            panic!("tiny new-session")
        };
        let connection = TinyCommandConnection::disconnected(&self.path);
        (args, command, connection)
    }

    fn events(&self) -> Vec<(usize, &'static str)> {
        self.events.lock().unwrap().clone()
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.stop.send(()).unwrap();
        self.thread.take().unwrap().join().unwrap();
        std::fs::remove_dir_all(self.path.parent().unwrap()).unwrap();
    }
}

fn serve(
    mut stream: UnixStream,
    id: usize,
    behavior: Behavior,
    log: &Mutex<Vec<(usize, &'static str)>>,
) {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut decoder = FrameDecoder::new();
    let mut bytes = [0; 8192];
    let mut statuses = 0;
    loop {
        let request = loop {
            if let Some(r) = decoder.next_frame::<Request>().unwrap() {
                break r;
            }
            match stream.read(&mut bytes) {
                Ok(0) => return,
                Ok(n) => decoder.push_bytes(&bytes[..n]),
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => return,
                Err(e) => panic!("read: {e}"),
            }
        };
        let (name, response) = match request {
            Request::Handshake(_) => (
                "handshake",
                Response::Handshake(HandshakeResponse {
                    wire_version: RMUX_WIRE_VERSION,
                    capabilities: if behavior.legacy {
                        vec![CAPABILITY_DAEMON_STATUS.to_owned()]
                    } else {
                        vec![
                            CAPABILITY_DAEMON_STATUS.to_owned(),
                            CAPABILITY_CLI_RUNTIME_COMMAND_EXPANSION.to_owned(),
                        ]
                    },
                }),
            ),
            Request::DaemonStatus(_) => {
                statuses += 1;
                let loading = behavior.loading && statuses == 1;
                (
                    if loading { "loading" } else { "ready" },
                    Response::DaemonStatus(DaemonStatusResponse {
                        rmux_version: if behavior.stale {
                            "0.0.0"
                        } else {
                            env!("CARGO_PKG_VERSION")
                        }
                        .to_owned(),
                        wire_version: if behavior.incompatible {
                            RMUX_WIRE_VERSION + 1
                        } else {
                            RMUX_WIRE_VERSION
                        },
                        session_count: 1,
                        client_count: 0,
                        config_loading: loading,
                    }),
                )
            }
            Request::SourceFile(_) => (
                "alias",
                Response::SourceFile(SourceFileResponse::from_output(CommandOutput::from_stdout(
                    if behavior.alias {
                        "display-message -p changed"
                    } else {
                        behavior.canonical.unwrap_or("new-session -d -s proof")
                    },
                ))),
            ),
            Request::ShowOptions(_) => (
                "alias",
                Response::ShowOptions(rmux_proto::ShowOptionsResponse {
                    scope: OptionScopeSelector::ServerGlobal,
                    output: CommandOutput::from_stdout(""),
                }),
            ),
            Request::NewSessionExt(_) => (
                "new-session",
                Response::NewSession(NewSessionResponse {
                    session_name: rmux_core::SessionName::new("proof").unwrap(),
                    detached: true,
                    output: None,
                }),
            ),
            other => panic!("unexpected request: {other:?}"),
        };
        log.lock().unwrap().push((id, name));
        if stream.write_all(&encode_frame(&response).unwrap()).is_err() {
            return;
        }
        if behavior.close_after_alias && name == "alias" {
            return;
        }
    }
}

#[test]
fn warm_new_session_reuses_validated_connection() {
    if isolated("warm_new_session_reuses_validated_connection") {
        return;
    }
    for legacy in [false, true] {
        let peer = Peer::new(Behavior {
            loading: true,
            legacy,
            ..Behavior::default()
        });
        let (args, command, mut connection) = peer.invocation();
        assert!(matches!(
            command
                .runtime_alias_dispatch(&args, &mut connection)
                .unwrap(),
            RuntimeAliasDispatch::Direct
        ));
        assert_eq!(command.run(&args, &mut connection).unwrap(), 0);
        drop(connection);
        let events = peer.events();
        let connects = events.iter().filter(|(_, name)| *name == "connect").count();
        println!("legacy={legacy} connections={connects} events={events:?}");
        assert_eq!(
            connects, 1,
            "one admitted connection must carry alias preflight and new-session"
        );
        let alias = events.iter().position(|(_, n)| *n == "alias").unwrap();
        assert!(events[..alias].iter().any(|(_, n)| *n == "loading"));
        assert!(events[..alias].iter().any(|(_, n)| *n == "ready"));
        assert!(events.iter().all(|(id, _)| *id == 1));
    }
}

#[test]
fn incompatible_new_session_never_sends_mutation() {
    if isolated("incompatible_new_session_never_sends_mutation") {
        return;
    }
    let peer = Peer::new(Behavior {
        incompatible: true,
        ..Behavior::default()
    });
    let (args, command, mut connection) = peer.invocation();
    let dispatch = command.runtime_alias_dispatch(&args, &mut connection);
    let result = match dispatch {
        Ok(RuntimeAliasDispatch::Direct) => command.run(&args, &mut connection),
        Err(e) => Err(e),
        _ => panic!("incompatible endpoint must be refused"),
    };
    assert!(result.is_err());
    drop(connection);
    assert!(!peer.events().iter().any(|(_, n)| *n == "new-session"));
}

#[test]
fn changed_new_session_alias_keeps_helper_fallback() {
    if isolated("changed_new_session_alias_keeps_helper_fallback") {
        return;
    }
    let peer = Peer::new(Behavior {
        alias: true,
        ..Behavior::default()
    });
    let (args, command, mut connection) = peer.invocation();
    assert!(matches!(
        command
            .runtime_alias_dispatch(&args, &mut connection)
            .unwrap(),
        RuntimeAliasDispatch::FullHelper
    ));
    drop(connection);
    assert!(!peer.events().iter().any(|(_, n)| *n == "new-session"));
}

#[test]
fn replaced_socket_never_receives_new_session() {
    if isolated("replaced_socket_never_receives_new_session") {
        return;
    }
    let peer = Peer::new(Behavior::default());
    let (args, command, mut connection) = peer.invocation();
    assert!(matches!(
        command
            .runtime_alias_dispatch(&args, &mut connection)
            .unwrap(),
        RuntimeAliasDispatch::Direct
    ));
    std::fs::remove_file(&peer.path).unwrap();
    let replacement = UnixListener::bind(&peer.path).unwrap();
    replacement.set_nonblocking(true).unwrap();
    assert_eq!(command.run(&args, &mut connection).unwrap(), 0);
    assert!(matches!(replacement.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
    drop(connection);
}

#[test]
fn closed_preflight_connection_is_not_reconnected_for_mutation() {
    if isolated("closed_preflight_connection_is_not_reconnected_for_mutation") {
        return;
    }
    let peer = Peer::new(Behavior {
        close_after_alias: true,
        ..Behavior::default()
    });
    let (args, command, mut connection) = peer.invocation();
    assert!(matches!(
        command
            .runtime_alias_dispatch(&args, &mut connection)
            .unwrap(),
        RuntimeAliasDispatch::Direct
    ));
    assert!(command.run(&args, &mut connection).is_err());
    drop(connection);
    assert_eq!(
        peer.events()
            .iter()
            .filter(|(_, n)| *n == "connect")
            .count(),
        1
    );
    assert!(!peer.events().iter().any(|(_, n)| *n == "new-session"));
}

#[test]
fn symlink_endpoint_is_refused_before_aliases() {
    if isolated("symlink_endpoint_is_refused_before_aliases") {
        return;
    }
    let peer = Peer::new(Behavior::default());
    let (mut args, _, _) = peer.invocation();
    let link = peer.path.with_file_name("link");
    std::os::unix::fs::symlink(&peer.path, &link).unwrap();
    args[2] = link.into();
    let TinyInvocation::Direct(command) = TinyInvocation::parse(&args) else {
        panic!("tiny")
    };
    let mut connection = TinyCommandConnection::disconnected(command.socket_path());
    assert!(command
        .runtime_alias_dispatch(&args, &mut connection)
        .is_err());
    assert!(peer.events().is_empty());
}

#[test]
fn cold_and_sibling_startup_routes_keep_helper_or_revalidation() {
    if isolated("cold_and_sibling_startup_routes_keep_helper_or_revalidation") {
        return;
    }
    for name in ["new-session", "start-server", "attach-session"] {
        let peer = Peer::new(Behavior {
            canonical: Some(name),
            ..Behavior::default()
        });
        let mut args = vec![
            OsString::from("rmux"),
            OsString::from("-S"),
            peer.path.clone().into(),
            OsString::from(name),
        ];
        if name == "new-session" {
            args.push(OsString::from("-d"));
        }
        let TinyInvocation::Direct(command) = TinyInvocation::parse(&args) else {
            panic!("tiny {name}")
        };
        let mut connection = TinyCommandConnection::disconnected(&peer.path);
        if name == "new-session" {
            std::fs::remove_file(&peer.path).unwrap();
            assert!(matches!(
                command
                    .runtime_alias_dispatch(&args, &mut connection)
                    .unwrap(),
                RuntimeAliasDispatch::FullHelper
            ));
            assert!(peer.events().is_empty());
        } else {
            assert!(matches!(
                command
                    .runtime_alias_dispatch(&args, &mut connection)
                    .unwrap(),
                RuntimeAliasDispatch::Direct
            ));
        }
        assert!(connection.take_reusable(&peer.path).is_none());
    }
}

#[test]
fn stale_active_daemon_keeps_existing_startup_policy() {
    if isolated("stale_active_daemon_keeps_existing_startup_policy") {
        return;
    }
    let peer = Peer::new(Behavior {
        stale: true,
        ..Behavior::default()
    });
    let (args, command, mut connection) = peer.invocation();
    assert!(matches!(
        command
            .runtime_alias_dispatch(&args, &mut connection)
            .unwrap(),
        RuntimeAliasDispatch::Direct
    ));
    assert_eq!(command.run(&args, &mut connection).unwrap(), 0);
    drop(connection);
    let events = peer.events();
    assert_eq!(events.iter().filter(|(_, n)| *n == "connect").count(), 1);
    let alias = events.iter().position(|(_, n)| *n == "alias").unwrap();
    assert_eq!(
        events[..alias]
            .iter()
            .filter(|(_, n)| *n == "ready")
            .count(),
        2
    );
}
