use super::super::support::*;
use std::collections::BTreeMap;

const WAIT: Duration = Duration::from_secs(15);

// A real agent-shaped -C client observes every pane's state but selects output
// locally. A continuously drained peer proves that hidden producers still run.
#[test]
fn tmux_compat_control_agent_selects_output_without_hiding_state() -> Result<(), Box<dyn Error>> {
    let harness = TmuxCompatHarness::new("control-agent-output")?;
    let Some(tmux) = frozen_tmux_or_skip(&harness)? else {
        return Ok(());
    };
    for oracle in [true, false] {
        let backend = Backend {
            harness: &harness,
            tmux: &tmux,
            oracle,
        };
        let label = if oracle { "tmux" } else { "rmux" };
        let root = harness.tmpdir().join(label);
        fs::create_dir_all(&root)?;
        let p0 = backend.run(&[
            "new-session",
            "-d",
            "-s",
            "alpha",
            "-P",
            "-F",
            "#{pane_id}",
            &producer(&root, 0),
        ])?;
        let p1 = backend.run(&[
            "split-window",
            "-d",
            "-t",
            "alpha",
            "-P",
            "-F",
            "#{pane_id}",
            &producer(&root, 1),
        ])?;
        let mut agent = backend.client(false)?;
        let mut witness = backend.client(false)?;
        let mut muted = backend.client(true)?;
        reply(&mut agent, "refresh-client -B 'titles:%*:#{pane_title}'")?;
        emit(&root, 1, &p0, &p1, &mut witness)?;
        settle(&mut agent)?;
        settle(&mut muted)?;
        assert_marker(&agent, &p0, "P1_0", true)?;
        assert_marker(&agent, &p1, "P1_1", true)?;
        assert!(output(&muted)?.is_empty(), "{label}: no-output attach");

        reply(&mut agent, &format!("refresh-client -A '{p0}:off'"))?;
        reply(&mut muted, &format!("refresh-client -A '{p0}:on'"))?;
        emit(&root, 2, &p0, &p1, &mut witness)?;
        agent.wait_for_notification(0, WAIT, label, |line| {
            line.starts_with("%subscription-changed titles ") && line.ends_with(" : P2_0")
        })?;
        agent.wait_for_notification(0, WAIT, label, |line| {
            line.starts_with("%subscription-changed titles ") && line.ends_with(" : P2_1")
        })?;
        settle(&mut agent)?;
        settle(&mut muted)?;
        assert_marker(&agent, &p0, "P2_0", false)?;
        assert_marker(&agent, &p1, "P2_1", true)?;
        assert!(
            output(&muted)?.is_empty(),
            "{label}: on overrides no-output"
        );
        let state = backend.run(&[
            "list-panes",
            "-t",
            "alpha",
            "-F",
            "#{pane_id}|#{pane_dead}|#{pane_title}",
        ])?;
        assert!(state.lines().any(|s| s == format!("{p0}|0|P2_0")));
        assert!(state.lines().any(|s| s == format!("{p1}|0|P2_1")));
        let capture = backend.run(&["capture-pane", "-p", "-t", &p0, "-S", "-100"])?;
        assert!(
            capture.contains("P2_0"),
            "{label}: hidden output lost from history"
        );

        // Lifecycle notifications remain live while one pane's output is off.
        let cursor = agent.notification_cursor();
        let window = backend.run(&[
            "new-window",
            "-d",
            "-t",
            "alpha",
            "-P",
            "-F",
            "#{window_id}",
            "sleep 60",
        ])?;
        agent.wait_for_notification(cursor, WAIT, label, |l| {
            l == format!("%window-add {window}")
        })?;
        backend.run(&["kill-window", "-t", &window])?;
        agent.wait_for_notification(cursor, WAIT, label, |l| {
            l == format!("%unlinked-window-close {window}")
        })?;

        reply(
            &mut agent,
            &format!("refresh-client -A '{p0}:on' -A '{p1}:off'"),
        )?;
        emit(&root, 3, &p0, &p1, &mut witness)?;
        settle(&mut agent)?;
        assert_marker(&agent, &p0, "P3_0", true)?;
        assert_marker(&agent, &p1, "P3_1", false)?;
        assert_marker(&agent, &p0, "P2_0", false)?; // no hidden-byte replay
        reply(
            &mut muted,
            &format!("refresh-client -f '!no-output' -A '{p1}:off'"),
        )?;
        emit(&root, 4, &p0, &p1, &mut witness)?;
        settle(&mut agent)?;
        settle(&mut muted)?;
        assert_marker(&muted, &p0, "P4_0", true)?;
        assert_marker(&muted, &p1, "P4_1", false)?;
        assert_marker(&muted, &p0, "P3_0", false)?;
        assert_marker(&agent, &p0, "P4_0", true)?;
        assert_marker(&agent, &p1, "P4_1", false)?;

        // on/off is not a persistent allowlist: later panes start enabled.
        let cursor = agent.notification_cursor();
        let p2 = backend.run(&[
            "split-window",
            "-d",
            "-t",
            &p0,
            "-P",
            "-F",
            "#{pane_id}",
            &producer(&root, 2),
        ])?;
        agent.wait_for_notification(cursor, WAIT, label, |l| l.starts_with("%layout-change "))?;
        fs::write(root.join("p2-go1"), "NEW_PANE_DEFAULT")?;
        wait_file(&root.join("p2-done1"))?;
        wait_marker(&witness, &p2, "NEW_PANE_DEFAULT")?;
        wait_marker(&agent, &p2, "NEW_PANE_DEFAULT")?;
        backend.run(&["kill-pane", "-t", &p2])?;
        let deadline = Instant::now() + WAIT;
        while agent
            .notifications_since(cursor)
            .iter()
            .filter(|l| l.starts_with("%layout-change "))
            .count()
            < 2
        {
            assert!(
                Instant::now() < deadline,
                "{label}: missing kill-pane layout change"
            );
            thread::sleep(Duration::from_millis(10));
        }
        for client in [&mut agent, &mut witness, &mut muted] {
            settle(client)?;
            client.assert_running(label)?;
        }
        for (role, client) in [
            ("agent", &agent),
            ("witness", &witness),
            ("no-output", &muted),
        ] {
            eprintln!(
                "{label}/{role} wire:\n{}",
                client.notifications_since(0).join("\n")
            );
        }
        eprintln!("{label}: agent off/on, witness, state, history, lifecycle, no replay, no-output priority, new pane PASS");
    }
    Ok(())
}

struct Backend<'a> {
    harness: &'a TmuxCompatHarness,
    tmux: &'a Path,
    oracle: bool,
}

impl Backend<'_> {
    fn run(&self, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let socket = if self.oracle {
            self.harness.tmux_socket_path()
        } else {
            self.harness.rmux_socket_path()
        };
        let mut argv = vec![
            "-S",
            socket.to_str().ok_or("non-UTF8 socket")?,
            "-f",
            "/dev/null",
        ];
        argv.extend_from_slice(args);
        let mut config = TmuxCompatRunConfig::default().with_timeout(WAIT);
        for key in ["RMUX", "RMUX_PANE", "TMUX", "TMUX_PANE"] {
            config = config.without_env(key);
        }
        let result = if self.oracle {
            // run_pair is unnecessary here: the same assertions run separately
            // against each backend, with independently allocated IDs.
            let mut command = Command::new(self.tmux);
            for key in ["RMUX", "RMUX_PANE", "TMUX", "TMUX_PANE"] {
                command.env_remove(key);
            }
            let output = command.args(&argv).output()?;
            assert!(output.status.success(), "tmux {args:?}: {output:?}");
            String::from_utf8(output.stdout)?
        } else {
            let output = self.harness.run_rmux_with(&argv, &config)?;
            assert_eq!(
                output.status_code,
                Some(0),
                "rmux {args:?}: {}",
                output.stderr_string()
            );
            output.stdout_string()
        };
        Ok(result.trim_end().to_owned())
    }

    fn client(&self, muted: bool) -> Result<LiveControlClient, Box<dyn Error>> {
        let mut command = if self.oracle {
            tmux_control_mode_command(self.harness, self.tmux, &[], &[])?
        } else {
            rmux_control_mode_command(self.harness, &[], &[])?
        };
        for key in ["RMUX", "RMUX_PANE", "TMUX", "TMUX_PANE"] {
            command.env_remove(key);
        }
        let socket = if self.oracle {
            self.harness.tmux_socket_path()
        } else {
            self.harness.rmux_socket_path()
        };
        command
            .arg("-S")
            .arg(socket)
            .args(["attach-session", "-t", "alpha"]);
        if muted {
            command.args(["-f", "no-output"]);
        }
        let mut client = LiveControlClient::spawn_capturing(command)?;
        client.wait_for_notification(0, WAIT, "attach", |l| l.starts_with("%session-changed "))?;
        reply(&mut client, "display-message -p ATTACHED")?;
        Ok(client)
    }
}

fn producer(root: &Path, pane: usize) -> String {
    format!("stty -onlcr; for n in 1 2 3 4; do while [ ! -f {0}/p{pane}-go$n ]; do sleep 0.02; done; marker=$(cat {0}/p{pane}-go$n); printf '\\033]2;%s\\007%s\\n' \"$marker\" \"$marker\"; touch {0}/p{pane}-done$n; done; sleep 60", shell_quote(&root.to_string_lossy()))
}

fn wait_file(path: &Path) -> Result<(), Box<dyn Error>> {
    let deadline = Instant::now() + WAIT;
    while !path.exists() {
        if Instant::now() >= deadline {
            return Err(format!("producer did not acknowledge {}", path.display()).into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn emit(
    root: &Path,
    phase: usize,
    p0: &str,
    p1: &str,
    witness: &mut LiveControlClient,
) -> Result<(), Box<dyn Error>> {
    for (index, pane) in [p0, p1].into_iter().enumerate() {
        let marker = format!("P{phase}_{index}");
        fs::write(root.join(format!("p{index}-go{phase}")), &marker)?;
        wait_file(&root.join(format!("p{index}-done{phase}")))?;
        wait_marker(witness, pane, &marker)?;
    }
    Ok(())
}

fn reply(client: &mut LiveControlClient, command: &str) -> Result<(), Box<dyn Error>> {
    let cursor = client.notification_cursor();
    client.send(&format!("{command}\ndisplay-message -p AGENT-BARRIER\n"))?;
    client.wait_for_notification(cursor, WAIT, command, |l| l == "AGENT-BARRIER")?;
    let marker = client
        .notifications_since(cursor)
        .iter()
        .position(|l| l == "AGENT-BARRIER")
        .ok_or("missing barrier")?;
    client.wait_for_notification(cursor + marker + 1, WAIT, command, |l| {
        l.starts_with("%end ")
    })?;
    assert!(
        !client
            .notifications_since(cursor)
            .iter()
            .any(|l| l.starts_with("%error ")),
        "control command failed: {command}"
    );
    Ok(())
}

fn settle(client: &mut LiveControlClient) -> Result<(), Box<dyn Error>> {
    // The acknowledged producer and positive peer observation precede this
    // bounded delivery interval and the client's own ordered reply barrier.
    thread::sleep(Duration::from_millis(200));
    reply(client, "display-message -p DRAINED")
}

fn wait_marker(client: &LiveControlClient, pane: &str, marker: &str) -> Result<(), Box<dyn Error>> {
    let deadline = Instant::now() + WAIT;
    loop {
        if output(client)?
            .get(pane)
            .is_some_and(|b| b.windows(marker.len()).any(|w| w == marker.as_bytes()))
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!("missing output {pane} {marker}").into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn assert_marker(
    client: &LiveControlClient,
    pane: &str,
    marker: &str,
    expected: bool,
) -> Result<(), Box<dyn Error>> {
    let present = output(client)?
        .get(pane)
        .is_some_and(|b| b.windows(marker.len()).any(|w| w == marker.as_bytes()));
    assert_eq!(present, expected, "{pane} marker {marker}");
    Ok(())
}

// Compare decoded per-pane bytes, never PTY chunk boundaries or timestamps.
fn output(client: &LiveControlClient) -> Result<BTreeMap<String, Vec<u8>>, Box<dyn Error>> {
    let mut panes = BTreeMap::<String, Vec<u8>>::new();
    for line in client.notifications_since(0) {
        let (pane, data) = if let Some(rest) = line.strip_prefix("%output ") {
            rest.split_once(' ').ok_or("invalid output")?
        } else if let Some(rest) = line.strip_prefix("%extended-output ") {
            let (header, data) = rest.split_once(" : ").ok_or("invalid extended output")?;
            (
                header.split_whitespace().next().ok_or("missing pane")?,
                data,
            )
        } else {
            continue;
        };
        let sink = panes.entry(pane.to_owned()).or_default();
        let mut bytes = data.bytes();
        while let Some(byte) = bytes.next() {
            if byte != b'\\' {
                sink.push(byte);
                continue;
            }
            let mut value = 0;
            for _ in 0..3 {
                let digit = bytes.next().ok_or("truncated output escape")?;
                if !(b'0'..=b'7').contains(&digit) {
                    return Err("invalid output escape".into());
                }
                value = (value << 3) | (digit - b'0');
            }
            sink.push(value);
        }
    }
    Ok(panes)
}
