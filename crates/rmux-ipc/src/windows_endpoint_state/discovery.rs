//! Passive SDK discovery of the Windows default endpoint.

use super::*;

pub(crate) fn discover_default_endpoint(
    sid: &str,
    integrity: &'static str,
) -> io::Result<LocalEndpoint> {
    let key = endpoint_key(OsStr::new("default"), sid, integrity);
    let store = StateStore::paths(&key, integrity)?;
    discover_default_in_store(sid, integrity, &store)
}

fn discover_default_in_store(
    sid: &str,
    integrity: &'static str,
    store: &StateStore,
) -> io::Result<LocalEndpoint> {
    // State records are atomically replaced, so a reader needs no lock.
    // Opening or locking the store could create files even for inspection.
    let record = store.read_record()?;
    if let Some(record) = &record {
        if record.phase != EndpointPhase::Stopped && process_is_live(record.process) {
            return Ok(managed_endpoint_from_parts(sid, integrity, record));
        }
    }
    // An unpublished candidate is only an address to probe. Startup must claim
    // it atomically before launching; discovery must never repair or rotate
    // the persisted generation on behalf of an inspecting SDK caller.
    let nonce = match record {
        Some(record) => random_nonce_excluding(&[&record.nonce])?,
        None => random_nonce()?,
    };
    Ok(LocalEndpoint::from_path(pipe_path(
        sid, integrity, &store.key, &nonce,
    )))
}

pub(super) fn default_legacy_component(components: &ManagedComponents) -> Option<String> {
    // Passive SDK discovery cannot publish the legacy bridge. Recover it at
    // the first mutation, before checking the old default namespace.
    (components.key == endpoint_key(OsStr::new("default"), &components.sid, components.integrity))
        .then(|| "default".to_owned())
}

#[cfg(test)]
mod tests;
