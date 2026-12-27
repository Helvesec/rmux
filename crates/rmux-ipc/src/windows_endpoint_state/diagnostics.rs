//! Read-only endpoint classification for user-facing diagnostics.

use std::ffi::OsStr;
use std::io;
use std::path::Path;

use super::{managed_components, managed_endpoint_from_parts, StateStore};
use crate::windows_endpoint_naming::endpoint_key;
use crate::windows_endpoint_record::EndpointPhase;
use crate::windows_process_stamp::is_live as process_is_live;

pub(crate) fn is_endpoint_for_label(pipe_name: &Path, label: &OsStr) -> io::Result<bool> {
    let Some(components) = managed_components(pipe_name.as_os_str())? else {
        return Ok(false);
    };
    let key = endpoint_key(label, &components.sid, components.integrity);
    if components.key != key {
        return Ok(false);
    }

    // Records are atomically replaced. Do not open/lock the store: those
    // operations can create directories or lock files. Label resolution can
    // also rotate a dead generation, which a diagnostic must never do.
    let store = StateStore::paths(&key, components.integrity)?;
    let Some(record) = store.read_record()? else {
        return Ok(false);
    };
    Ok(record.phase != EndpointPhase::Stopped
        && process_is_live(record.process)
        && managed_endpoint_from_parts(&components.sid, components.integrity, &record).as_path()
            == pipe_name)
}
