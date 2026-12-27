use rmux_os::is_internal_environment_name;
use std::ffi::OsStr;

#[test]
fn private_prefix_follows_platform_case_rules() {
    assert!(is_internal_environment_name(OsStr::new("RMUX_INTERNAL_")));
    assert!(is_internal_environment_name(OsStr::new(
        "RMUX_INTERNAL_PATH"
    )));
    for name in ["RMUX_INTERNAL", "RMUX_PANE", "XRMUX_INTERNAL_PATH", ""] {
        assert!(!is_internal_environment_name(OsStr::new(name)));
    }
    assert_eq!(
        is_internal_environment_name(OsStr::new("Rmux_Internal_Path")),
        cfg!(windows)
    );
}

#[cfg(unix)]
#[test]
fn private_prefix_accepts_non_utf8_suffixes() {
    use std::os::unix::ffi::OsStrExt;

    assert!(is_internal_environment_name(OsStr::from_bytes(
        b"RMUX_INTERNAL_\xff"
    )));
}

#[test]
fn daemon_launcher_propagates_spawn_errors() {
    let missing = std::env::current_exe()
        .unwrap()
        .with_file_name("missing-rmux-launcher");
    let mut command = std::process::Command::new(missing);
    let error = rmux_os::daemon::spawn_daemon_launcher_command(&mut command).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}
