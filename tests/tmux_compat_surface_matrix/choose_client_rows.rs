use super::super::support::{collapse_repeated_horizontal_borders, normalize_pts_paths};
use chrono::{TimeZone, Timelike};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

// Default choose-client order is by name, independently of list-clients order.
pub(super) type Activity = BTreeMap<String, String>;

pub(super) fn activity(
    list: &str,
    window: &RangeInclusive<i64>,
    zone: &impl TimeZone,
) -> Result<Activity, String> {
    let mut clients = Activity::new();
    for line in list.lines() {
        let (name, seconds) = line
            .split_once('|')
            .ok_or_else(|| format!("invalid list-clients row: {line:?}"))?;
        let time = seconds
            .parse::<i64>()
            .ok()
            .filter(|epoch| window.contains(epoch))
            .and_then(|epoch| zone.timestamp_opt(epoch, 0).single())
            .ok_or_else(|| {
                format!("invalid activity for {name}: {seconds:?}, expected {window:?}")
            })?;
        let minute = format!("{:02}:{:02}", time.hour(), time.minute());
        clients.insert(name.to_owned(), minute);
    }
    if clients.len() != 2 {
        return Err(format!("expected two distinct clients: {list:?}"));
    }
    Ok(clients)
}

fn comparable_row(row: usize, line: &str, clients: &Activity) -> Result<String, String> {
    let line = line.trim_end();
    if row == 11 {
        let border = normalize_pts_paths(line);
        return Ok(collapse_repeated_horizontal_borders(&border));
    }
    if row == 22 {
        return Ok(normalize_pts_paths(line));
    }

    // Only a verified activity field may vary. Keep the rest of the row,
    // including any other clock-like text, in the oracle comparison.
    let (name, minute) = clients.iter().nth(row).expect("two listed clients");
    let prefix = format!("({row}) {name}: {minute}: ");
    let suffix = line
        .strip_prefix(&prefix)
        .ok_or_else(|| format!("row {row}: expected prefix {prefix:?}, got {line:?}"))?;
    Ok(format!(
        "({row}) {}: HH:MM: {suffix}",
        normalize_pts_paths(name)
    ))
}

pub(super) fn compare_overlay_rows(
    rmux: &[String],
    rmux_activity: &Activity,
    tmux: &[String],
    tmux_activity: &Activity,
) -> Result<(), String> {
    for row in [0, 1, 11, 22] {
        let left =
            comparable_row(row, &rmux[row], rmux_activity).map_err(|err| format!("rmux {err}"))?;
        let right =
            comparable_row(row, &tmux[row], tmux_activity).map_err(|err| format!("tmux {err}"))?;
        if left != right {
            return Err(format!("row {row} mismatch: rmux {left:?}, tmux {right:?}"));
        }
    }
    Ok(())
}

#[test]
fn choose_client_checks_each_tty_across_a_minute_boundary() {
    // 10:08:59 and 10:09:00 UTC. Registration order need not be PTY name order.
    let window = 36_539..=36_540;
    let rmux = activity(
        "/dev/ttys002|36540\n/dev/ttys001|36539",
        &window,
        &chrono::Utc,
    )
    .unwrap();
    let tmux = activity(
        "/dev/ttys003|36539\n/dev/ttys004|36539",
        &window,
        &chrono::Utc,
    )
    .unwrap();
    let mut left = vec![String::new(); 24];
    left[0] = "(0) /dev/ttys001: 10:08: session alpha".into();
    left[1] = "(1) /dev/ttys002: 10:09: session alpha".into();
    left[11] = "┌──┐".into();
    left[22] = "preview 10:08".into();
    let mut right = left.clone();
    right[0] = "(0) /dev/ttys003: 10:08: session alpha".into();
    right[1] = "(1) /dev/ttys004: 10:08: session alpha".into();
    right[11] = "┌───┐".into();

    assert_ne!(
        normalize_pts_paths(&left[1]),
        normalize_pts_paths(&right[1])
    );
    compare_overlay_rows(&left, &rmux, &right, &tmux).unwrap();
    for (row, bad) in [
        (0, "(0) /dev/ttys001: 10:09: session alpha"),
        (1, "(1) /dev/ttys002: 10:08: session alpha"),
        (1, "(1) /dev/ttys002: 10:60: session alpha"),
        (1, "(1) /dev/ttys001: 10:09: session alpha"),
        (1, "(0) /dev/ttys002: 10:09: session alpha"),
        (1, "(1) /dev/ttys002: 10:09: session beta"),
        (11, "┌──┘"),
        (22, "preview 10:09"),
    ] {
        let mut changed = left.clone();
        changed[row] = bad.into();
        assert!(
            compare_overlay_rows(&changed, &rmux, &right, &tmux).is_err(),
            "{bad}"
        );
    }
    right[1] = "(1) /dev/ttys004: 10:09: session alpha".into();
    assert!(compare_overlay_rows(&left, &rmux, &right, &tmux).is_err());
}

#[test]
fn choose_client_requires_two_distinct_clients_with_fresh_activity() {
    let window = 36_539..=36_540;
    for list in [
        "/dev/pts/1|36539\n/dev/pts/2|36538",
        "/dev/pts/1|36539\n/dev/pts/2|36541",
        "/dev/pts/1|36539\n/dev/pts/2|",
        "/dev/pts/1|36539\n/dev/pts/1|36540",
    ] {
        assert!(activity(list, &window, &chrono::Utc).is_err(), "{list}");
    }
}
