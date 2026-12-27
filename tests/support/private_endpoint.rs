//! Explicit private endpoints for CLI tests, including their cleanup commands.

pub(crate) fn socket_path(label: &str) -> String {
    #[cfg(windows)]
    let path = rmux_ipc::endpoint_for_label(label)
        .expect("private Windows test endpoint")
        .into_path();
    #[cfg(unix)]
    let path = std::env::temp_dir().join(format!("{label}.sock"));
    path.to_str().expect("UTF-8 test endpoint").to_owned()
}
