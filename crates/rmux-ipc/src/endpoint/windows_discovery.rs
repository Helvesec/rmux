//! Windows identity and passive default discovery.

use super::{current_integrity_label, pipe_component, LocalEndpoint};
use rmux_os::identity::{IdentityResolver, UserIdentity};
use std::{ffi::OsStr, io};

/// Discovers the Windows default endpoint without writing discovery state.
///
/// Live generations are reused. Otherwise this returns an unpublished candidate;
/// callers must reserve startup with [`crate::reserve_managed_endpoint_start`]
/// before launching a daemon and use the generation returned by that reservation.
pub fn discover_default_endpoint() -> io::Result<LocalEndpoint> {
    let (sid, integrity) = windows_endpoint_identity()?;
    crate::windows_endpoint_state::discover_default_endpoint(&sid, integrity)
}

pub(super) fn windows_endpoint_identity() -> io::Result<(String, &'static str)> {
    let identity = IdentityResolver::current()?;
    let UserIdentity::Sid(sid) = identity else {
        return Err(io::Error::other(
            "Windows identity resolver returned a non-SID identity",
        ));
    };
    Ok((
        pipe_component(OsStr::new(sid.as_ref())),
        current_integrity_label()?,
    ))
}
