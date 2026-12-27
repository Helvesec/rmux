use super::*;
use rmux_proto::{
    encode_frame, CommandOutput, FrameDecoder, HandshakeResponse, Request,
    SourceFileReadStdinV1Response, CAPABILITY_CLI_RUNTIME_COMMAND_EXPANSION,
    CAPABILITY_SOURCE_FILE_INPUT_PULL_V1, INTERNAL_RUNTIME_COMMAND_EXPANSION_PATH,
    SOURCE_FILE_INPUT_V1_REQUIRED_CAPABILITIES,
};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CASE: &str = "RMUX_TEST_TINY_SOURCE_INPUT_CASE";
const ROOT: &str = "RMUX_TEST_TINY_SOURCE_INPUT_ROOT";
const PAYLOAD: &[u8] = b"binary\0\xff\x1b[31m bytes\r\n";

// The subprocess gives the actual io::stdin() an isolated open file description.
// Open pipes remain open until exit, so an unsolicited read hits the deadline.
#[test]
fn direct_source_file_stdin_transport() {
    if let Ok(case) = env::var(CASE) {
        exercise(&case);
        return;
    }
    let base = env::var_os(ROOT)
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let root = base.join(format!("si-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    for case in [
        "binary",
        "empty",
        "unused-file",
        "no-pull-file",
        "unused-open",
        "no-pull-open",
    ] {
        let input = root.join("payload");
        fs::write(&input, if case == "empty" { &[][..] } else { PAYLOAD }).unwrap();
        let mut reader = fs::File::open(&input).unwrap();
        let open = case.ends_with("-open");
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "tiny_main::tests::source_file_input::direct_source_file_stdin_transport",
                "--nocapture",
            ])
            .env(CASE, case)
            .env(ROOT, &root)
            .env_remove("RMUX")
            .env_remove("RMUX_PANE")
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .stdin(if open {
                Stdio::piped()
            } else {
                reader.try_clone().unwrap().into()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _writer = child.stdin.take();
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                let output = child.wait_with_output().unwrap();
                panic!("{case}: stdin read or connection stalled: {output:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{case}: {output:?}");
        if !open {
            let mut remaining = Vec::new();
            reader.read_to_end(&mut remaining).unwrap();
            let expected = if matches!(case, "binary" | "empty") {
                &[][..]
            } else {
                PAYLOAD
            };
            assert_eq!(remaining, expected, "{case}: stdin consumed without demand");
        }
    }
    fs::remove_dir_all(root).unwrap();
}

fn exercise(case: &str) {
    let root = PathBuf::from(env::var_os(ROOT).unwrap());
    let socket = root.join("s");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let case_owned = case.to_owned();
    let peer = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(1));
                }
                result => panic!("accept: {result:?}"),
            }
        };
        // Darwin accept inherits the listener's nonblocking mode.
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let result = serve(&mut stream, &case_owned);
        assert!(
            matches!(listener.accept(), Err(error) if error.kind() == io::ErrorKind::WouldBlock),
            "direct dispatch opened a second connection"
        );
        result
    });
    // A real source file is kept in the fixture, though this transport peer
    // deliberately tests the offer/demand boundary rather than executing panes.
    fs::write(root.join("input.conf"), "new-pane -dI\n").unwrap();
    let args = vec![
        OsString::from("rmux"),
        OsString::from("-S"),
        socket.clone().into(),
        OsString::from("source-file"),
        OsString::from("input.conf"),
    ];
    let TinyInvocation::Direct(command) = TinyInvocation::parse(&args) else {
        panic!("file-backed source did not enter tiny");
    };
    let mut connection = TinyCommandConnection::disconnected(&socket);
    assert!(matches!(
        command
            .runtime_alias_dispatch(&args, &mut connection)
            .unwrap(),
        RuntimeAliasDispatch::Direct
    ));
    assert!(
        connection.connection.is_some(),
        "alias-validated connection must be reusable"
    );
    assert_eq!(command.run(&args, &mut connection).unwrap(), 0);
    let (offers, payloads) = peer.join().unwrap();
    assert_eq!(offers, usize::from(!case.starts_with("no-pull")));
    assert_eq!(payloads, usize::from(matches!(case, "binary" | "empty")));
    fs::remove_file(socket).unwrap();
}

fn read_request(stream: &mut UnixStream, decoder: &mut FrameDecoder) -> Option<Request> {
    let mut bytes = [0; 8192];
    loop {
        if let Some(request) = decoder.next_frame::<Request>().unwrap() {
            return Some(request);
        }
        match stream.read(&mut bytes) {
            Ok(0) => return None,
            Ok(n) => decoder.push_bytes(&bytes[..n]),
            Err(error) => panic!("read request: {error}"),
        }
    }
}

fn serve(stream: &mut UnixStream, case: &str) -> (usize, usize) {
    let pull = !case.starts_with("no-pull");
    let demand = matches!(case, "binary" | "empty");
    let mut decoder = FrameDecoder::new();
    let mut offers = 0;
    let mut payloads = 0;
    let mut expansions = 0;
    let mut handshakes = 0;
    let mut completed = false;
    while let Some(request) = read_request(stream, &mut decoder) {
        assert!(
            !completed,
            "unexpected request after source completion: {request:?}"
        );
        let response = match request {
            Request::Handshake(_) => {
                handshakes += 1;
                let mut capabilities: Vec<String> = SOURCE_FILE_INPUT_V1_REQUIRED_CAPABILITIES
                    .into_iter()
                    .map(str::to_owned)
                    .collect();
                capabilities.push(CAPABILITY_CLI_RUNTIME_COMMAND_EXPANSION.into());
                if pull {
                    capabilities.push(CAPABILITY_SOURCE_FILE_INPUT_PULL_V1.into());
                }
                Response::Handshake(HandshakeResponse {
                    wire_version: RMUX_WIRE_VERSION,
                    capabilities,
                })
            }
            Request::SourceFile(request)
                if request.paths == [INTERNAL_RUNTIME_COMMAND_EXPANSION_PATH] =>
            {
                expansions += 1;
                Response::SourceFile(SourceFileResponse::from_output(CommandOutput::from_stdout(
                    "source-file input.conf",
                )))
            }
            Request::SourceFileInputV1(offer) => {
                assert!(pull);
                offers += 1;
                assert_eq!(offers, 1);
                assert_eq!(offer.arguments, ["source-file", "--", "input.conf"]);
                assert!(offer.requests_input_pull());
                assert!(!offer.requests_input_relay(), "peer never advertised relay");
                assert_eq!(offer.stdin_payload, None, "offer read stdin preemptively");
                assert_eq!(offer.caller_cwd, env::current_dir().ok());
                if demand {
                    Response::SourceFileReadStdinV1(SourceFileReadStdinV1Response)
                } else {
                    completed = true;
                    success()
                }
            }
            Request::SourceFileInputDataV1(data) => {
                assert!(demand);
                payloads += 1;
                assert_eq!(offers, 1);
                assert_eq!(
                    data.data.unwrap(),
                    if case == "empty" { &[][..] } else { PAYLOAD }
                );
                completed = true;
                success()
            }
            Request::SourceFile(request) => {
                assert!(
                    !pull,
                    "lost on-demand stdin offer: legacy SourceFile received"
                );
                assert_eq!(request.paths, ["input.conf"]);
                assert_eq!(request.stdin, None);
                completed = true;
                success()
            }
            other => panic!("unexpected request: {other:?}"),
        };
        stream.write_all(&encode_frame(&response).unwrap()).unwrap();
    }
    assert_eq!(handshakes, 1, "reuse the cached negotiation");
    assert_eq!(expansions, 1);
    assert!(completed);
    (offers, payloads)
}

fn success() -> Response {
    Response::SourceFile(SourceFileResponse::from_output(CommandOutput::from_stdout(
        "",
    )))
}
