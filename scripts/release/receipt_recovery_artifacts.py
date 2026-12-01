"""Exact artifact identities for fail-closed downstream receipt recovery."""

from __future__ import annotations

import argparse
import re
from typing import Any

from receipt_recovery_topology import (
    APT_SUCCESS_FAILURE_MODES,
    CHOCOLATEY_RESULT_SEAL_FAILURE_MODE,
    CRATES_RESULT_FAILURE_MODES,
    FailedDownstreamTopology,
    LINUX_REBUILD_FAILURE_MODE,
    PACKAGE_FAILURE_MODES,
    PAYLOAD_CHANNELS,
    POST_MUTATION_RESULT_CHANNELS,
    REPOSITORY_ID,
    result_envelope_names,
    result_reference_names,
)


def verify_failed_downstream_artifacts(
    value: dict[str, Any],
    args: argparse.Namespace,
    failed_control_sha: str,
    topology: FailedDownstreamTopology,
) -> int:
    failure_mode = topology.mode
    artifacts = value.get("artifacts")
    if not isinstance(artifacts, list) or value.get("total_count") != len(artifacts):
        raise ValueError("failed downstream artifact set is malformed")
    expected_names = {
        f"rmux-publication-receipt-{args.source_sha}-{args.release_id}",
        f"rmux-publication-receipt-envelope-{args.source_sha}-{args.release_id}",
        f"rmux-downstream-authority-{args.source_sha}-{args.failed_run_id}",
        f"rmux-downstream-plan-{args.source_sha}-{args.release_id}",
        *(
            f"rmux-downstream-{channel}-payload-{args.source_sha}-{args.release_id}"
            for channel in PAYLOAD_CHANNELS
        ),
    }
    allowed_names = (expected_names,)
    if failure_mode == CHOCOLATEY_RESULT_SEAL_FAILURE_MODE:
        expected_names.add(
            f"rmux-downstream-apt_rpm-signed-{args.source_sha}-{args.release_id}"
        )
        for channel in set(PAYLOAD_CHANNELS) - {"chocolatey", "snap_candidate"}:
            for suffix in ("result", "result-envelope", "result-reference"):
                expected_names.add(
                    f"rmux-downstream-{channel}-{suffix}-{args.source_sha}-{args.release_id}"
                )
        for suffix in ("result", "result-envelope"):
            expected_names.add(
                f"rmux-downstream-chocolatey-{suffix}-{args.source_sha}-{args.release_id}"
            )
    elif failure_mode == "partial-owned-writer-failure":
        expected_names.add(
            f"rmux-downstream-apt_rpm-signed-{args.source_sha}-{args.release_id}"
        )
        for channel in topology.completed_owned_channels:
            for suffix in ("result", "result-envelope", "result-reference"):
                expected_names.add(
                    f"rmux-downstream-{channel}-{suffix}-{args.source_sha}-{args.release_id}"
                )
    elif failure_mode == LINUX_REBUILD_FAILURE_MODE:
        expected_names.update(
            f"rmux-downstream-{channel}-result-{args.source_sha}-{args.release_id}"
            for channel in POST_MUTATION_RESULT_CHANNELS
        )
        expected_names.update(result_envelope_names(args.source_sha, args.release_id))
        expected_names.update(result_reference_names(args.source_sha, args.release_id))
        allowed_names = (expected_names,)
    elif failure_mode != "pre-mutation-failure":
        expected_names.add(
            f"rmux-downstream-apt_rpm-signed-{args.source_sha}-{args.release_id}"
        )
        expected_names.update(
            f"rmux-downstream-{channel}-result-{args.source_sha}-{args.release_id}"
            for channel in POST_MUTATION_RESULT_CHANNELS
        )
        if failure_mode == "owned-writer-failure":
            allowed_names = (
                expected_names,
                expected_names
                | result_envelope_names(args.source_sha, args.release_id),
            )
        elif failure_mode in PACKAGE_FAILURE_MODES:
            expected_names.update(
                result_envelope_names(args.source_sha, args.release_id)
            )
            expected_names.update(
                result_reference_names(args.source_sha, args.release_id)
            )
            if failure_mode == "apt-writer-failure":
                for suffix in ("result", "result-envelope", "result-reference"):
                    expected_names.add(
                        f"rmux-downstream-crates_io-{suffix}-{args.source_sha}-{args.release_id}"
                    )
            if failure_mode in APT_SUCCESS_FAILURE_MODES:
                for suffix in ("result", "result-envelope", "result-reference"):
                    expected_names.add(
                        f"rmux-downstream-apt_rpm-{suffix}-{args.source_sha}-{args.release_id}"
                    )
            if failure_mode in CRATES_RESULT_FAILURE_MODES:
                expected_names.add(
                    f"rmux-downstream-crates_io-result-{args.source_sha}-{args.release_id}"
                )
            allowed_names = (expected_names,)
        else:
            raise ValueError("failed downstream recovery mode differs")
    by_name: dict[str, dict[str, Any]] = {}
    for artifact in artifacts:
        if not isinstance(artifact, dict) or not isinstance(artifact.get("name"), str):
            raise ValueError("failed downstream artifact identity is malformed")
        name = artifact["name"]
        if name in by_name:
            raise ValueError("failed downstream artifact names are not unique")
        by_name[name] = artifact
    if set(by_name) not in allowed_names:
        raise ValueError("failed downstream artifact topology differs")
    for name, artifact in by_name.items():
        workflow_run = artifact.get("workflow_run", {})
        if (
            type(artifact.get("id")) is not int
            or artifact["id"] <= 0
            or artifact.get("expired") is not False
            or not isinstance(artifact.get("digest"), str)
            or re.fullmatch(r"sha256:[0-9a-f]{64}", artifact["digest"]) is None
            or workflow_run.get("id") != args.failed_run_id
            or workflow_run.get("head_sha") != failed_control_sha
            or workflow_run.get("head_branch")
            != (args.release_ref if failed_control_sha == args.source_sha else "main")
            or workflow_run.get("repository_id") != REPOSITORY_ID
            or workflow_run.get("head_repository_id") != REPOSITORY_ID
        ):
            raise ValueError(f"failed downstream artifact {name} identity differs")
    return by_name[f"rmux-publication-receipt-{args.source_sha}-{args.release_id}"][
        "id"
    ]
