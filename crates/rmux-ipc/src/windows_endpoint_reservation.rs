//! State-machine decisions for Windows managed-endpoint startup reservations.

#![cfg(windows)]

use std::io;

use crate::endpoint::LocalEndpoint;
use crate::windows_endpoint_record::{EndpointPhase, EndpointRecord, ProcessStamp};

/// Atomic result of reserving a managed Windows endpoint for daemon startup.
///
/// The reservation keeps the selected generation in `Starting` state until a
/// daemon listener adopts it. Dropping an unadopted owner reservation retires
/// that generation so a later launcher can rotate safely.
#[derive(Debug)]
pub struct ManagedEndpointStartReservation {
    pub(crate) endpoint: LocalEndpoint,
    pub(crate) legacy_endpoint: Option<LocalEndpoint>,
    pub(crate) owner: bool,
    pub(crate) _claim: Option<ManagedStartClaim>,
}

impl ManagedEndpointStartReservation {
    pub(crate) fn explicit(endpoint: LocalEndpoint) -> Self {
        Self {
            endpoint,
            legacy_endpoint: None,
            owner: true,
            _claim: None,
        }
    }

    pub(crate) fn join(endpoint: LocalEndpoint, legacy_endpoint: Option<LocalEndpoint>) -> Self {
        Self {
            endpoint,
            legacy_endpoint,
            owner: false,
            _claim: None,
        }
    }

    pub(crate) fn owner(
        endpoint: LocalEndpoint,
        key: String,
        nonce: String,
        process: ProcessStamp,
        integrity: &'static str,
        legacy_endpoint: Option<LocalEndpoint>,
    ) -> Self {
        Self {
            endpoint,
            legacy_endpoint,
            owner: true,
            _claim: Some(ManagedStartClaim {
                key,
                nonce,
                process,
                integrity,
            }),
        }
    }

    /// Returns the exact endpoint generation that must be probed or launched.
    #[must_use]
    pub fn endpoint(&self) -> &LocalEndpoint {
        &self.endpoint
    }

    pub(crate) fn legacy_endpoint(&self) -> Option<&LocalEndpoint> {
        self.legacy_endpoint.as_ref()
    }

    /// Returns whether this caller owns startup for the selected generation.
    #[must_use]
    pub const fn is_owner(&self) -> bool {
        self.owner
    }
}

#[derive(Debug)]
pub(crate) struct ManagedStartClaim {
    pub(crate) key: String,
    pub(crate) nonce: String,
    pub(crate) process: ProcessStamp,
    pub(crate) integrity: &'static str,
}

impl Drop for ManagedStartClaim {
    fn drop(&mut self) {
        if let Err(error) = crate::windows_endpoint_state::retire_starting_claim(self) {
            tracing::warn!("failed to retire Windows endpoint startup claim: {error}");
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReservationDecision {
    OwnResolved,
    JoinCurrent,
    Rotate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReservationIntent {
    Launch,
    BindExact,
}

impl ReservationIntent {
    pub(crate) fn decide(
        self,
        record: &EndpointRecord,
        requested_nonce: &str,
        recorded_process_is_live: bool,
    ) -> io::Result<ReservationDecision> {
        if self == Self::BindExact && record.nonce != requested_nonce {
            return Err(stale_generation());
        }

        match record.phase {
            // A resolver (e.g. diagnose) can exit before handing off its path.
            // Resolved has never owned a listener. Only an exact bind can
            // claim it after exit; launchers still rotate abandoned candidates.
            EndpointPhase::Resolved if recorded_process_is_live || self == Self::BindExact => {
                Ok(ReservationDecision::OwnResolved)
            }
            EndpointPhase::Starting | EndpointPhase::Running if recorded_process_is_live => {
                Ok(ReservationDecision::JoinCurrent)
            }
            _ if self == Self::BindExact => Err(stale_generation()),
            _ => Ok(ReservationDecision::Rotate),
        }
    }
}

pub(crate) fn stale_generation() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "managed endpoint generation is no longer current",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decide(record: &EndpointRecord, nonce: &str, live: bool) -> ReservationDecision {
        ReservationIntent::Launch
            .decide(record, nonce, live)
            .expect("launch can select a replacement generation")
    }

    #[test]
    fn exact_bind_cannot_revive_a_former_owner_or_change_generations() {
        for phase in [
            EndpointPhase::Resolved,
            EndpointPhase::Starting,
            EndpointPhase::Running,
            EndpointPhase::Stopped,
        ] {
            let current = record(phase, "current", stamp(10));
            for live in [false, true] {
                let error = ReservationIntent::BindExact
                    .decide(&current, "stale", live)
                    .unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            }
            if phase != EndpointPhase::Resolved {
                let error = ReservationIntent::BindExact
                    .decide(&current, "current", false)
                    .unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            }
        }
    }

    fn stamp(pid: u32) -> ProcessStamp {
        ProcessStamp {
            pid,
            created: u64::from(pid) * 10,
        }
    }

    fn record(phase: EndpointPhase, nonce: &str, process: ProcessStamp) -> EndpointRecord {
        EndpointRecord {
            phase,
            key: "a".repeat(crate::windows_endpoint_components::KEY_HEX_LEN),
            nonce: nonce.to_owned(),
            legacy_component: None,
            process,
        }
    }

    #[test]
    fn repeated_same_process_reservation_joins_the_current_generation() {
        let requester = stamp(10);
        assert_eq!(
            decide(
                &record(EndpointPhase::Starting, "old", requester),
                "old",
                true,
            ),
            ReservationDecision::JoinCurrent
        );
    }

    #[test]
    fn resolved_generation_is_claimed_without_rotation() {
        let requester = stamp(10);
        assert_eq!(
            decide(
                &record(EndpointPhase::Resolved, "candidate", requester),
                "candidate",
                true,
            ),
            ReservationDecision::OwnResolved
        );
    }

    #[test]
    fn dead_resolved_generation_rotates_for_passive_and_stale_candidates() {
        for candidate in ["exposed", "unpublished"] {
            assert_eq!(
                decide(
                    &record(EndpointPhase::Resolved, "exposed", stamp(10)),
                    candidate,
                    false
                ),
                ReservationDecision::Rotate
            );
        }
    }

    #[test]
    fn dead_running_generation_rotates_between_resolve_and_claim() {
        assert_eq!(
            decide(
                &record(EndpointPhase::Running, "exposed", stamp(10)),
                "exposed",
                false,
            ),
            ReservationDecision::Rotate
        );
    }

    #[test]
    fn concurrent_restart_joins_the_generation_reserved_by_the_winner() {
        let winner = stamp(10);
        let reserved = record(EndpointPhase::Starting, "replacement", winner);

        assert_eq!(
            decide(&reserved, "stopped-old", true),
            ReservationDecision::JoinCurrent
        );
        assert_eq!(
            decide(&reserved, "replacement", true),
            ReservationDecision::JoinCurrent
        );
    }

    #[test]
    fn dead_mismatched_reservation_can_be_recovered_by_rotation() {
        assert_eq!(
            decide(
                &record(EndpointPhase::Starting, "abandoned", stamp(10)),
                "older",
                false,
            ),
            ReservationDecision::Rotate
        );
    }
}
