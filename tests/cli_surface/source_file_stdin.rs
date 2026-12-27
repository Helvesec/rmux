use super::*;

#[test]
fn file_backed_source_preserves_unrequested_stdin() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("source-file-unread")?;
    let _daemon = harness.start_hidden_daemon()?;
    assert_success(&harness.run(&["new-session", "-d", "-s", "alpha"])?);
    assert_success(&harness.run(&[
        "set-option",
        "-s",
        "command-alias[20]",
        "reload=source-file",
    ])?);
    fs::write(
        harness.tmpdir().join("normal.conf"),
        "display-message -p SOURCED\n",
    )?;
    fs::write(
        harness.tmpdir().join("skipped.conf"),
        "%if 0\nnew-pane -dI\n%endif\nsource-file normal.conf\n",
    )?;
    let input = harness.tmpdir().join("input");
    fs::write(&input, b"second record\n")?;
    for name in ["source-file", "source", "reload"] {
        let mut reader = fs::File::open(&input)?;
        let output = harness
            .base_command()
            .current_dir(harness.tmpdir())
            .args([name, "skipped.conf"])
            .stdin(reader.try_clone()?)
            .output()?;
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        assert_eq!(stdout(&output), "SOURCED\n");
        let mut remaining = Vec::new();
        reader.read_to_end(&mut remaining)?;
        assert_eq!(
            remaining, b"second record\n",
            "{name} consumed caller stdin"
        );
    }

    fs::write(
        harness.tmpdir().join("failed.conf"),
        "new-pane -dI -t missing:0.0\n",
    )?;
    let mut reader = fs::File::open(&input)?;
    let failed = harness
        .base_command()
        .current_dir(harness.tmpdir())
        .args(["source-file", "failed.conf"])
        .stdin(reader.try_clone()?)
        .output()?;
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    assert!(stderr(&failed).contains("missing"), "{failed:?}");
    let mut remaining = Vec::new();
    reader.read_to_end(&mut remaining)?;
    assert_eq!(remaining, b"second record\n");

    let mut child = harness
        .base_command()
        .current_dir(harness.tmpdir())
        .args(["source-file", "normal.conf"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let _writer = child
        .stdin
        .take()
        .expect("keep the pipe open until the client exits");
    wait_for_child_status(&mut child, ATTACH_TIMEOUT)?;
    let output = child.wait_with_output()?;
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(stdout(&output), "SOURCED\n");
    Ok(())
}

#[test]
fn nested_source_pulls_stdin_once_after_successful_pane_creation() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("source-file-pull")?;
    let _daemon = harness.start_hidden_daemon()?;
    assert_success(&harness.run(&["new-session", "-d", "-s", "alpha", "-x80", "-y24"])?);
    assert_success(&harness.run(&[
        "set-option",
        "-s",
        "command-alias[20]",
        "reload=source-file",
    ])?);
    assert_success(&harness.run(&["set-option", "-gw", "pane-base-index", "5"])?);
    fs::write(
        harness.tmpdir().join("outer.conf"),
        "source-file child.conf\nnew-pane -dI\n",
    )?;
    fs::write(
        harness.tmpdir().join("child.conf"),
        "new-pane -dI -t missing:0.0\nnew-pane -dI -P -F '#{pane_id}'\n",
    )?;
    for (command, payload, first_line) in [
        (
            "source-file",
            &b"binary\0\x1b[31m bytes\x1b[0m\r\n"[..],
            "binary bytes",
        ),
        ("reload", &b""[..], ""),
    ] {
        let output = run_source_queue(&harness, &[command, "outer.conf"], Some(payload))?;
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(stderr(&output).contains("missing"), "{output:?}");
        assert!(
            stderr(&output).contains("-I requires the finished input"),
            "{output:?}"
        );
        let pane = stdout(&output);
        let screen = harness.run(&["capture-pane", "-p", "-t", pane.trim()])?;
        assert!(screen.status.success(), "{screen:?}");
        assert_eq!(stdout(&screen).lines().next(), Some(first_line));
    }
    let panes = harness.run(&["list-panes", "-F", "#{pane_id}"])?;
    assert_eq!(stdout(&panes).lines().count(), 3, "{panes:?}");
    Ok(())
}

#[test]
fn source_file_stdin_reply_cannot_write_to_a_respawned_pane() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("source-file-stdin-generation")?;
    let _daemon = harness.start_hidden_daemon()?;
    assert_success(&harness.run(&["new-session", "-d", "-s", "alpha"])?);
    fs::write(harness.tmpdir().join("input.conf"), "new-pane -dI\n")?;

    let mut connection = connect(harness.socket_path())?;
    let request = rmux_proto::SourceFileInputV1Request::on_demand(
        vec!["source-file".into(), "input.conf".into()],
        Some(harness.tmpdir().to_owned()),
    );
    assert!(matches!(
        connection.source_file_input_v1(request)?,
        Response::SourceFileReadStdinV1(_)
    ));
    let panes = harness.run(&["list-panes", "-F", "#{pane_id}"])?;
    let panes = stdout(&panes);
    let pane = panes.lines().nth(1).expect("created input pane");
    assert_success(&harness.run(&["respawn-pane", "-k", "-t", pane, "sleep 60"])?);
    let data = Request::SourceFileInputDataV1(rmux_proto::SourceFileInputDataV1Request {
        data: Ok(b"STALE".to_vec()),
    });
    let response = connection.roundtrip(&data)?;
    assert!(
        matches!(&response, Response::SourceFile(result)
        if result.exit_status() == Some(1) && String::from_utf8_lossy(result.stderr()).contains("replaced")),
        "{response:?}"
    );
    assert!(matches!(connection.roundtrip(&data)?, Response::Error(_)));
    let screen = harness.run(&["capture-pane", "-p", "-t", pane])?;
    assert!(screen.status.success(), "{screen:?}");
    assert!(!stdout(&screen).contains("STALE"));
    Ok(())
}
