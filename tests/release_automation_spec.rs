#[cfg(unix)]
#[path = "support/executable_fixture.rs"]
mod executable_fixture;

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Command, Output};
#[cfg(unix)]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[cfg(unix)]
fn run(script: &str, args: &[&str]) -> Output {
    Command::new(repo_root().join(script))
        .args(args)
        .current_dir(repo_root())
        .output()
        .unwrap_or_else(|error| panic!("failed to run {script}: {error}"))
}

#[cfg(unix)]
fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[cfg(unix)]
fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[cfg(unix)]
fn temp_dir(label: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("rmux-{label}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&path).expect("create temp directory");
    path
}

#[test]
#[cfg(unix)]
fn changelog_checker_rejects_unversioned_tmux_claim_without_test_link() {
    let root = temp_dir("changelog-tmux-claim");
    let changelog = root.join("CHANGELOG.md");
    let current_version = env!("CARGO_PKG_VERSION");
    let mut required_sections =
        format!("## {current_version}\n\n- Matches tmux queued attach sequencing.\n\n");
    for historical in ["0.9.0", "0.8.0", "0.7.1", "0.7.0"] {
        if historical != current_version {
            required_sections.push_str(&format!("## {historical}\n\n"));
        }
    }
    fs::write(&changelog, &required_sections).expect("write changelog fixture");
    let changelog_arg = changelog.to_string_lossy().into_owned();

    let rejected = run("scripts/check-changelog-release.py", &[&changelog_arg]);
    assert!(!rejected.status.success(), "{}", stdout(&rejected));
    assert!(
        stderr(&rejected).contains("tmux compatibility claim lacks a fixture/test link"),
        "{}",
        stderr(&rejected)
    );

    let linked = required_sections.replace(
        "Matches tmux queued attach sequencing.",
        "Matches tmux queued attach sequencing, backed by [tests](tests/cli_attach_flow.rs).",
    );
    fs::write(&changelog, linked).expect("write linked changelog fixture");
    let accepted = run("scripts/check-changelog-release.py", &[&changelog_arg]);
    assert!(accepted.status.success(), "{}", stderr(&accepted));

    fs::remove_dir_all(root).expect("remove changelog fixture");
}

#[test]
#[cfg(unix)]
fn changelog_checker_requires_the_workspace_release_section() {
    let root = temp_dir("changelog-current-release");
    let changelog = root.join("CHANGELOG.md");
    let current_version = env!("CARGO_PKG_VERSION");
    let mut historical_only = String::new();
    for historical in ["0.9.0", "0.8.0", "0.7.1", "0.7.0"] {
        if historical != current_version {
            historical_only.push_str(&format!("## {historical}\n\n"));
        }
    }
    fs::write(&changelog, &historical_only).expect("write changelog fixture");
    let changelog_arg = changelog.to_string_lossy().into_owned();

    let rejected = run("scripts/check-changelog-release.py", &[&changelog_arg]);
    assert!(!rejected.status.success(), "{}", stdout(&rejected));
    assert!(
        stderr(&rejected).contains(&format!(
            "first release section must be ## {current_version}"
        )),
        "{}",
        stderr(&rejected)
    );

    let wrong_prefix = format!("## {current_version}0\n\n{historical_only}");
    fs::write(&changelog, wrong_prefix).expect("write wrong-prefix changelog fixture");
    let rejected = run("scripts/check-changelog-release.py", &[&changelog_arg]);
    assert!(!rejected.status.success(), "{}", stdout(&rejected));
    assert!(
        stderr(&rejected).contains(&format!(
            "first release section must be ## {current_version}"
        )),
        "{}",
        stderr(&rejected)
    );

    let out_of_order = format!("{historical_only}## {current_version}\n\n");
    fs::write(&changelog, out_of_order).expect("write out-of-order changelog fixture");
    let rejected = run("scripts/check-changelog-release.py", &[&changelog_arg]);
    assert!(!rejected.status.success(), "{}", stdout(&rejected));
    assert!(
        stderr(&rejected).contains(&format!(
            "first release section must be ## {current_version}"
        )),
        "{}",
        stderr(&rejected)
    );

    // A portability fixture must not turn an unreleased source tree into a
    // release verdict: the actual gate continues to reject draft headings.
    let draft = format!("## {current_version} (unreleased)\n\n{historical_only}");
    fs::write(&changelog, draft).expect("write unreleased changelog fixture");
    let rejected = run("scripts/check-changelog-release.py", &[&changelog_arg]);
    assert!(!rejected.status.success(), "{}", stdout(&rejected));
    assert!(
        stderr(&rejected).contains(&format!(
            "first release section must be ## {current_version}"
        )),
        "{}",
        stderr(&rejected)
    );

    let duplicate = format!("## {current_version}\n\n## {current_version}\n\n{historical_only}");
    fs::write(&changelog, duplicate).expect("write duplicate changelog fixture");
    let rejected = run("scripts/check-changelog-release.py", &[&changelog_arg]);
    assert!(!rejected.status.success(), "{}", stdout(&rejected));
    assert!(
        stderr(&rejected).contains(&format!("duplicate changelog section ## {current_version}")),
        "{}",
        stderr(&rejected)
    );

    fs::remove_dir_all(root).expect("remove changelog fixture");
}

#[test]
fn tmux_ledger_gate_reads_authoritative_inventories_and_named_divergence_tests() {
    let checker = include_str!("../scripts/check-tmux-release-ledger.py");

    let authoritative_path = "crates/rmux-core/src/command_inventory/signatures.rs";
    assert!(
        checker.contains(authoritative_path),
        "tmux ledger gate lost authoritative inventory {authoritative_path}"
    );
    for stale_facade in [
        "COMMAND_INVENTORY = Path(\"src/cli/command_inventory.rs\")",
        "OPTIONS_REGISTRY = Path(\"crates/rmux-core/src/options/registry.rs\")",
    ] {
        assert!(
            !checker.contains(stale_facade),
            "tmux ledger gate regressed to stale facade {stale_facade}"
        );
    }
    for exhaustive_guard in [
        "PRODUCT_DIVERGENCE_TEST",
        "PRODUCT_DIVERGENCE_SUFFIX",
        "git\", \"ls-files\"",
        "path.stem.endswith(PRODUCT_DIVERGENCE_SUFFIX)",
        "has no allowlist entry",
        "stale product-divergence references",
        "reference points to an untracked path",
        "cites {name} from {cited_path}, expected {path}",
    ] {
        assert!(
            checker.contains(exhaustive_guard),
            "tmux ledger gate lost exhaustive guard {exhaustive_guard}"
        );
    }
}

#[test]
fn winget_portable_archive_preserves_the_private_runtime_layout() {
    let generator = include_str!("../scripts/generate-winget-manifest.sh");
    let validator = include_str!("../scripts/validate-winget-manifest.ps1");

    assert!(
        generator.contains("ArchiveBinariesDependOnPath: true"),
        "WinGet would install only the public shim and discard its private helper layout"
    );
    assert!(
        validator.contains("AssertManifestValue \"ArchiveBinariesDependOnPath\" \"true\""),
        "the WinGet validator must reject manifests that discard private runtime files"
    );
}

#[test]
fn release_line_changelog_records_the_exact_detached_wire_version() {
    let changelog = include_str!("../CHANGELOG.md");
    let initial_wire_cut = changelog_release_section(changelog, "0.9.0")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        initial_wire_cut.contains("detached RPC frame envelope from wire version 3 to 5"),
        "0.9.0 changelog must retain its historical wire 3 to 5 cut"
    );
    assert!(
        initial_wire_cut.contains("already-running pre-0.9 server must be restarted"),
        "0.9.0 changelog must tell operators that this hard wire cut requires a server restart"
    );

    let wire_nine_cut = changelog_release_section(changelog, "0.11.0")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        wire_nine_cut.contains("wire version 8 to wire version 9"),
        "0.11.0 changelog must retain its historical wire 8 to 9 cut"
    );
    assert!(
        wire_nine_cut.contains("pre-0.10 daemon must be restarted"),
        "0.11.0 changelog must retain its required daemon restart"
    );

    let current_version = env!("CARGO_PKG_VERSION");
    let current_release = changelog_release_section(changelog, current_version)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(rmux_proto::RMUX_WIRE_VERSION, 9);
    assert!(
        current_release.contains(&format!(
            "wire envelope still declares version {}",
            rmux_proto::RMUX_WIRE_VERSION
        )),
        "{current_version} changelog must record the current detached wire version"
    );
    assert!(
        current_release.contains(
            "unchanged version numbers alone do not prove interchangeability with published 0.11.0"
        ),
        "{current_version} changelog must retain the mixed-version compatibility limitation"
    );
}

fn changelog_release_section<'a>(changelog: &'a str, version: &str) -> &'a str {
    let heading = format!("## {version}\n");
    let start = changelog
        .find(&heading)
        .unwrap_or_else(|| panic!("missing {version} changelog section"));
    let body = &changelog[start + heading.len()..];
    let end = body.find("\n## ").unwrap_or(body.len());
    &body[..end]
}

#[test]
fn release_scripts_retain_non_bypassable_rc_tag_provenance() {
    let release_identity = include_str!("../scripts/release-identity.sh");
    let protection = include_str!("../scripts/verify-release-tag-protection.sh");

    assert!(release_identity.contains("immutable stable or RC tag"));
    assert!(!release_identity.contains("disposable RC tag"));
    assert!(protection.contains("bypass_actors"));
}

#[cfg(unix)]
fn run_release_ref_fixture(
    fake_bin: &Path,
    ref_type: &str,
    ref_sha: &str,
    peeled_type: &str,
    peeled_sha: &str,
    tag_verified: bool,
    release_target: Option<&str>,
) -> Output {
    let path = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    Command::new(repo_root().join("scripts/verify-release-ref.sh"))
        .args([
            "Helvesec/rmux",
            "v0.9.0",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ])
        .env("PATH", path)
        .env("FAKE_REF_TYPE", ref_type)
        .env("FAKE_REF_SHA", ref_sha)
        .env("FAKE_PEELED_TYPE", peeled_type)
        .env("FAKE_PEELED_SHA", peeled_sha)
        .env("FAKE_TAG_VERIFIED", tag_verified.to_string())
        .env("FAKE_RELEASE_TARGET", release_target.unwrap_or_default())
        .current_dir(repo_root())
        .output()
        .expect("run release ref verifier")
}

#[test]
#[cfg(unix)]
fn release_ref_verifier_peels_tags_and_rejects_identity_drift() {
    let root = temp_dir("release-ref-verifier");
    let fake_bin = root.join("bin");
    fs::create_dir_all(&fake_bin).expect("create fake bin");
    let fake_gh = fake_bin.join("gh");
    executable_fixture::write_executable(
        &fake_gh,
        r#"#!/usr/bin/env bash
set -euo pipefail
endpoint=''
for argument in "$@"; do endpoint=$argument; done
case "$endpoint" in
  */git/ref/tags/*)
    printf '{"object":{"type":"%s","sha":"%s"}}\n' "$FAKE_REF_TYPE" "$FAKE_REF_SHA"
    ;;
  */git/tags/*)
    reason=unsigned
    if [[ "$FAKE_TAG_VERIFIED" == true ]]; then reason=valid; fi
    printf '{"object":{"type":"%s","sha":"%s"},"verification":{"verified":%s,"reason":"%s"}}\n' \
      "$FAKE_PEELED_TYPE" "$FAKE_PEELED_SHA" "$FAKE_TAG_VERIFIED" "$reason"
    ;;
  */releases/tags/*)
    # Mirror `gh api --include`: status line and headers precede the body, and
    # an absent Release is an explicit HTTP 404 with gh exit status 1.
    include=false
    for argument in "$@"; do
      if [[ $argument == --include || $argument == -i ]]; then include=true; fi
    done
    if [[ -z ${FAKE_RELEASE_TARGET:-} ]]; then
      if [[ $include == true ]]; then
        printf 'HTTP/2.0 404 Not Found\r\nContent-Type: application/json\r\n\r\n'
      fi
      printf '{"message":"Not Found","status":"404"}\n'
      exit 1
    fi
    if [[ $include == true ]]; then
      printf 'HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n'
    fi
    printf '{"tag_name":"v0.9.0","target_commitish":"%s"}\n' "$FAKE_RELEASE_TARGET"
    ;;
  *)
    echo "unexpected endpoint: $endpoint" >&2
    exit 2
    ;;
esac
"#,
        0o755,
    )
    .expect("write fake gh");

    let expected = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let tag_object = "1111111111111111111111111111111111111111";
    let lightweight = run_release_ref_fixture(
        &fake_bin, "commit", expected, "commit", expected, true, None,
    );
    assert!(!lightweight.status.success());
    assert!(stderr(&lightweight).contains("verified signed annotated tag"));

    let annotated = run_release_ref_fixture(
        &fake_bin,
        "tag",
        tag_object,
        "commit",
        expected,
        true,
        Some(expected),
    );
    assert!(annotated.status.success(), "{}", stderr(&annotated));

    let absent_release =
        run_release_ref_fixture(&fake_bin, "tag", tag_object, "commit", expected, true, None);
    assert!(
        absent_release.status.success(),
        "explicit HTTP 404 proves the Release is absent: {}",
        stderr(&absent_release)
    );

    let unsigned = run_release_ref_fixture(
        &fake_bin, "tag", tag_object, "commit", expected, false, None,
    );
    assert!(!unsigned.status.success());
    assert!(stderr(&unsigned).contains("no verified signature"));

    let moved = run_release_ref_fixture(
        &fake_bin,
        "tag",
        tag_object,
        "commit",
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        true,
        None,
    );
    assert!(
        !moved.status.success(),
        "moved release tag must fail closed"
    );
    assert!(stderr(&moved).contains("expected"));

    let wrong_release = run_release_ref_fixture(
        &fake_bin,
        "tag",
        tag_object,
        "commit",
        expected,
        true,
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
    );
    assert!(
        !wrong_release.status.success(),
        "pre-existing release target drift must fail closed"
    );
    assert!(stderr(&wrong_release).contains("target_commitish"));

    fs::remove_dir_all(root).expect("remove release ref fixture");
}

#[test]
#[cfg(unix)]
fn release_identity_separates_rc_tag_from_cargo_package_version() {
    let package_version = env!("CARGO_PKG_VERSION");
    let stable_tag = format!("v{package_version}");
    let stable = run("scripts/release-identity.sh", &[&stable_tag]);
    assert!(stable.status.success(), "{}", stderr(&stable));
    let stable_text = stdout(&stable);
    assert!(stable_text.contains(&format!("RELEASE_VERSION={package_version}\n")));
    assert!(stable_text.contains(&format!("PACKAGE_VERSION={package_version}\n")));
    assert!(stable_text.contains("IS_PRERELEASE=false\n"));

    let rc_tag = format!("v{package_version}-rc.1");
    let rc = run("scripts/release-identity.sh", &[&rc_tag]);
    assert!(rc.status.success(), "{}", stderr(&rc));
    let rc_text = stdout(&rc);
    assert!(rc_text.contains(&format!("RELEASE_VERSION={package_version}-rc.1\n")));
    assert!(rc_text.contains(&format!("PACKAGE_VERSION={package_version}\n")));
    assert!(rc_text.contains("IS_PRERELEASE=true\n"));

    let invalid = [
        "v0.0.0-rc.1".to_owned(),
        format!("v{package_version}-rc.0"),
        format!("v{package_version}-rc.01"),
        package_version.to_owned(),
    ];
    for invalid in &invalid {
        let output = run("scripts/release-identity.sh", &[invalid.as_str()]);
        assert!(
            !output.status.success(),
            "invalid release identity passed: {invalid}"
        );
    }
}

#[test]
#[cfg(unix)]
fn rc_package_manager_urls_use_rc_tag_but_stable_asset_version() {
    let root = temp_dir("rc-identity");
    let checksums = root.join("SHA256SUMS");
    let formula = root.join("rmux.rb");
    let hash = "a".repeat(64);
    fs::write(
        &checksums,
        format!(
            "{hash}  rmux-0.9.0-macos-aarch64.tar.gz\n{hash}  rmux-0.9.0-macos-x86_64.tar.gz\n"
        ),
    )
    .expect("write checksums");
    let output = Command::new(repo_root().join("scripts/generate-homebrew-formula.sh"))
        .args([
            "--version",
            "0.9.0",
            "--release-tag",
            "v0.9.0-rc.1",
            "--checksums",
        ])
        .arg(&checksums)
        .arg("--output")
        .arg(&formula)
        .current_dir(repo_root())
        .output()
        .expect("run Homebrew generator");
    assert!(output.status.success(), "{}", stderr(&output));
    let generated = fs::read_to_string(&formula).expect("read formula");
    assert!(generated.contains("releases/download/v0.9.0-rc.1/rmux-0.9.0-"));
    assert!(generated.contains("version \"0.9.0\""));
    fs::remove_dir_all(root).expect("remove temp directory");
}

#[test]
fn windows_installer_uses_stable_package_names_for_rc_tags() {
    let installer = include_str!("../scripts/install-windows.ps1");

    assert!(installer.contains("$packageVersion = $semver -replace '-.*$', ''"));
    assert!(installer.contains("$archive = \"rmux-$packageVersion-$platform.zip\""));
    assert!(installer.contains("Join-Path $tmp \"rmux-$packageVersion-$platform\""));
    assert!(!installer.contains("$archive = \"rmux-$semver-$platform.zip\""));
}

#[test]
fn release_workflows_bind_perf_and_do_not_mask_snap_or_ctrl_failures() {
    let release = include_str!("../.github/workflows/release.yml");
    let ci = include_str!("../.github/workflows/ci.yml");
    for workflow in [release, ci] {
        for required in [
            "RMUX_PERF_EXPECTED_GIT_SHA: ${{ github.sha }}",
            "RMUX_PERF_EXPECTED_PLATFORM: linux",
            "RMUX_PERF_EXPECTED_PROVENANCE:",
            "RMUX_PERF_MAX_CURRENT_AGE_SECONDS: \"21600\"",
            "RMUX_PERF_GATE_MODE: portable-budget",
        ] {
            assert!(
                workflow.contains(required),
                "workflow lost perf binding {required:?}"
            );
        }
    }
    let snap_section = release
        .split("name: Publish Snap to latest/candidate")
        .nth(1)
        .expect("Snap publish step");
    assert!(!snap_section
        .lines()
        .take(12)
        .any(|line| line.contains("continue-on-error")));
    assert!(release.contains("if-no-files-found: error"));
    assert!(release.contains("- os: windows-latest"));
    assert!(!release.contains("self-hosted"));
    assert!(!release.contains("rmux-windows-interactive"));
    assert!(!release.contains("-PortableSmokeOnly"));
    assert!(!release.contains("portable-smoke.evidence.json"));
    assert!(!release.contains("RMUX_WINDOWS_CTRL_MATRIX_EVIDENCE_JSON"));
    assert!(release.contains("& \"./scripts/windows_ctrl_matrix.ps1\" -StaticMatrixSpec"));
    assert!(!release.contains("Run \"./scripts/windows_ctrl_matrix.ps1\" @(\"-StaticMatrixSpec\")"));
    assert!(release.contains("& \"./scripts/assert-windows-static-crt.ps1\" `"));
    assert!(!release.contains("Run \"./scripts/assert-windows-static-crt.ps1\" @("));
    assert!(
        release.contains("$packageHelper = \"target/$env:TARGET/$env:PROFILE_DIR/rmux-full.exe\"")
    );
    assert!(release.contains(
        "$runtimeHelper = \"target/$env:TARGET/$env:PROFILE_DIR/libexec/rmux/rmux.exe\""
    ));
    assert!(release.contains("kind = \"rmux-windows-release-binaries\""));
    assert!(release.contains("-ReuseReleaseBinaries"));
    assert!(release.contains("-ReleaseBinaryManifest"));
    assert!(release.contains("\"--features\", \"tiny-cli\""));
    assert!(release.contains("needs.source-gates.outputs.is_prerelease != 'true'"));
    assert!(release.contains("release_args+=(--prerelease)"));
    assert!(release.contains("--verify-tag"));
    assert!(release.contains("--target \"$SOURCE_GIT_SHA\""));
    assert!(release.contains("group: rmux-release"));
    assert!(release.contains("cancel-in-progress: false"));
    let release_asset_step = release
        .split("- name: Create or update release")
        .nth(1)
        .expect("release asset upload step")
        .split("\n  publish-snap:")
        .next()
        .expect("bounded release asset upload step");
    assert_eq!(release_asset_step.matches("--json isDraft").count(), 2);
    let final_draft_guard = release_asset_step
        .rfind("--json isDraft")
        .expect("final draft guard");
    let asset_upload = release_asset_step
        .find("gh release upload")
        .expect("GitHub release asset upload");
    assert!(final_draft_guard < asset_upload);
    assert!(release_asset_step.contains("Refusing to replace assets on published release $tag"));
    assert!(
        release.matches("scripts/verify-release-ref.sh").count() >= 6,
        "release ref must be revalidated before and after mutable publication boundaries"
    );
    assert_eq!(
        release
            .matches("scripts/verify-release-tag-protection.sh")
            .count(),
        release.matches("scripts/verify-release-ref.sh").count(),
        "every remote tag identity check must also require immutable v* tag rules"
    );
    let tag_protection = include_str!("../scripts/verify-release-tag-protection.sh");
    for required in ["refs/tags/v*", "index(\"update\")", "index(\"deletion\")"] {
        assert!(
            tag_protection.contains(required),
            "release tag protection gate lost {required}"
        );
    }
    assert!(release.contains("RPM-GPG-KEY-rmux-repository"));
    assert_eq!(
        release.matches("uses: actions/checkout@").count(),
        10,
        "every release source checkout must remain covered by this identity assertion"
    );
    assert_eq!(release.matches("ref: ${{ github.sha }}").count(), 1);
    assert_eq!(release.matches("ref: ${{ env.SOURCE_GIT_SHA }}").count(), 9);
    assert_eq!(
        release
            .matches("- name: Verify immutable source checkout")
            .count(),
        9
    );
    assert!(
        !release.contains("ref: ${{ env.RELEASE_REF }}"),
        "mutable release tags must never be used as checkout identities"
    );
}

#[test]
fn github_windows_tests_keep_debug_daemons_inside_the_runner_job() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let release = include_str!("../.github/workflows/release.yml");
    let release_gate = include_str!("../scripts/release-review-gate-windows.ps1");
    let opt_in = "RMUX_ALLOW_INTERNAL_DAEMON_IN_CALLER_JOB: \"1\"";

    assert_eq!(
        ci.matches(opt_in).count(),
        3,
        "candidate, sharded and runtime Windows CI tests must opt into the runner-owned job"
    );
    assert_eq!(
        release.matches(opt_in).count(),
        2,
        "both GitHub-hosted Windows release test surfaces must opt into the runner-owned job"
    );
    assert!(
        release_gate.contains("$env:RMUX_ALLOW_INTERNAL_DAEMON_IN_CALLER_JOB = \"1\""),
        "the native Windows release gate must opt into its caller-owned job"
    );
}

#[test]
fn live_ci_owns_the_portable_macos_and_windows_release_smokes() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let legacy = include_str!("../.github/workflows/release.yml");
    let windows_gate = include_str!("../scripts/release-review-gate-windows.ps1");
    let triggers = ci
        .split_once("\npermissions:\n")
        .map(|(triggers, _)| triggers)
        .expect("bounded CI triggers");

    for trigger in [
        "\n  push:\n",
        "\n  pull_request:\n",
        "\n  workflow_dispatch:\n",
    ] {
        assert!(
            triggers.contains(trigger),
            "portable platform smokes lost live CI trigger {trigger:?}"
        );
    }

    let macos = ci
        .split("\n  platform-runtime:\n")
        .nth(1)
        .expect("live macOS platform runtime job")
        .split("\n  windows-candidate-source:\n")
        .next()
        .expect("bounded macOS platform runtime job");
    let windows = ci
        .split("\n  windows-test-build:\n")
        .nth(1)
        .expect("live Windows test build job")
        .split("\n  windows-tests:\n")
        .next()
        .expect("bounded Windows test build job");

    for (name, job) in [("macOS", macos), ("Windows", windows)] {
        assert!(
            !job.lines()
                .any(|line| matches!(line.trim(), "if: false" | "if: ${{ false }}")),
            "{name} portable smoke job is conditioned by false"
        );
        assert!(
            job.contains(
                "if: ${{ !(github.event_name == 'workflow_dispatch' && inputs.release_qualification) }}"
            ),
            "{name} portable smoke is no longer part of the protected fast run"
        );
        assert!(
            !job.contains("self-hosted"),
            "{name} portable smoke must stay on GitHub-hosted runners"
        );
    }

    for runner in ["macos-15-intel", "macos-15"] {
        assert!(
            macos.contains(runner),
            "macOS PTY smoke lost hosted runner {runner}"
        );
    }
    assert!(macos.contains("run: scripts/smoke-macos.sh"));
    assert!(
        !macos.contains("--require-expect"),
        "the portable macOS gate must not require an interactive attach diagnostic"
    );

    assert!(windows.contains("runs-on: windows-latest"));
    assert!(windows.contains(
        "run: ./scripts/release-review-gate-windows.ps1 -TargetDir target -EndpointSmokeOnly"
    ));
    assert!(
        !windows.contains("-RunCtrlMatrixSmoke"),
        "the protected fast run must not require the interactive Ctrl diagnostic"
    );
    for required in [
        "[switch]$EndpointSmokeOnly",
        "if ($EndpointSmokeOnly)",
        "Invoke-WindowsEndpointSmoke",
    ] {
        assert!(
            windows_gate.contains(required),
            "Windows endpoint-only gate lost {required:?}"
        );
    }

    let legacy_source_gate = legacy
        .split("\n  source-gates:\n")
        .nth(1)
        .expect("legacy source gate")
        .split("\n  build:\n")
        .next()
        .expect("bounded legacy source gate");
    assert!(
        legacy_source_gate.contains("if: ${{ false }}"),
        "the legacy release workflow must remain disabled"
    );
}

#[test]
fn ci_builds_windows_tests_once_and_runs_eighteen_hosted_shards() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let nextest = include_str!("../.config/nextest.toml");
    let macos = ci
        .split("\n  platform-runtime:\n")
        .nth(1)
        .expect("macOS platform runtime job")
        .split("\n  windows-candidate-source:\n")
        .next()
        .expect("bounded macOS platform runtime job");
    let archive = ci
        .split("\n  windows-test-archive:\n")
        .nth(1)
        .expect("Windows test archive job")
        .split("\n  windows-test-build:\n")
        .next()
        .expect("bounded Windows test archive job");
    let build = ci
        .split("\n  windows-test-build:\n")
        .nth(1)
        .expect("Windows test build job")
        .split("\n  windows-tests:\n")
        .next()
        .expect("bounded Windows test build job");
    let shards = ci
        .split("\n  windows-tests:\n")
        .nth(1)
        .expect("Windows test shard job")
        .split("\n  windows-tests-gate:\n")
        .next()
        .expect("bounded Windows test shard job");
    let gate = ci
        .split("\n  windows-tests-gate:\n")
        .nth(1)
        .expect("Windows test aggregate gate")
        .split("\n  windows-test-archive-cache:\n")
        .next()
        .expect("bounded Windows test aggregate gate");
    let archive_cache = ci
        .split("\n  windows-test-archive-cache:\n")
        .nth(1)
        .expect("Windows test archive cache job")
        .split("\n  windows-package-build:\n")
        .next()
        .expect("bounded Windows test archive cache job");

    assert!(!macos.contains("windows-latest"));
    assert!(!macos.contains("RUST_TEST_THREADS"));
    for required in [
        "name: cargo test parallel-safe portable crates",
        "run: cargo test --locked --no-fail-fast -p rmux-types -p rmux-os -p rmux-proto -p rmux-ipc -p rmux-core",
        "name: cargo test bootstrap and client serially",
        "run: cargo test --locked --no-fail-fast -p rmux-bootstrap -p rmux-client -- --test-threads=1",
        "run: cargo test --locked -p rmux --test cli_surface socket_path_flag_can_start_directly_under_tmp -- --exact --test-threads=1",
    ] {
        assert!(
            macos.contains(required),
            "macOS platform runtime lost test scheduling invariant {required:?}"
        );
    }
    assert_eq!(
        macos.matches("-p rmux-client").count(),
        1,
        "rmux-client must only run in its explicitly serialized step"
    );
    for required in [
        "name: Windows workspace test archive",
        "runs-on: windows-latest",
        "id: archive-cache",
        "key: windows-nextest-${{ runner.os }}-${{ github.sha }}",
        "actions/cache/restore@0057852bfaa89a56745cba8c7296529d2fc39830",
        "CARGO_PROFILE_TEST_DEBUG: \"0\"",
        "cargo nextest archive --workspace --locked",
        "target/windows-nextest.tar.zst",
        "compression-level: 0",
    ] {
        assert!(
            archive.contains(required),
            "Windows test archive lost required snippet {required:?}"
        );
    }
    for required in [
        "name: Windows build, lint, docs, and smoke",
        "runs-on: windows-latest",
        "run: python scripts/candidate_identity.py with -- cargo test --locked -p rmux-server --lib control::command_validation::tests::control_hex_delivers_ -- --test-threads=1",
        "cargo test --workspace --doc --locked",
        "name: cargo test downstream public API contracts",
        "cargo test --locked -p rmux-proto -p rmux-sdk --test public_api_extensibility -- --test-threads=1",
        "cargo clippy --workspace --all-targets --locked -- -D warnings",
        "key: cargo-windows-latest-platform-runtime-${{ hashFiles('Cargo.lock') }}-${{ github.sha }}",
    ] {
        assert!(
            build.contains(required),
            "Windows test build lost required snippet {required:?}"
        );
    }
    for required in [
        "needs: windows-test-archive",
        "name: Windows workspace tests (${{ matrix.shard }}/18)",
        "max-parallel: 18",
        "shard: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]",
        "--extract-to \"$env:GITHUB_WORKSPACE\"",
        "--extract-overwrite",
        "--filterset \"$env:RMUX_WINDOWS_SHARD_FILTER\"",
        "not binary(public_api_extensibility)",
        "and not binary(candidate_identity_children)",
        "test(/::bracketed_paste_final_sink(_tests)?::/)",
        "or test(/^control::command_validation::tests::control_hex_delivers_/)",
        "run: cargo fetch --locked",
        "./scripts/conpty/candidate-runtime.ps1 -Stage $stage -Target x86_64-pc-windows-msvc",
        "foreach ($directory in @(\"target/debug\", \"target/debug/deps\")) {",
        "--partition \"slice:${{ matrix.shard }}/18\"",
        "--retries 0",
        "--test-threads num-cpus",
        "RMUX_WINDOWS_SMOKE_RMUX_BIN: ${{ github.workspace }}/target/debug/rmux.exe",
        "actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093",
    ] {
        assert!(
            shards.contains(required),
            "Windows test sharding lost required snippet {required:?}"
        );
    }
    assert!(!archive.contains("needs:"));
    assert!(!build.contains("needs:"));
    assert!(!archive.contains("self-hosted"));
    assert!(!build.contains("self-hosted"));
    assert!(!shards.contains("self-hosted"));
    assert_eq!(
        ci.matches("CARGO_PROFILE_TEST_DEBUG: \"0\"").count(),
        2,
        "test debug metadata is disabled for the Windows archive and private candidate builds"
    );
    assert_eq!(
        nextest
            .matches("threads-required = \"num-test-threads\"")
            .count(),
        3,
        "Windows console and acceptance tests must be exclusive while other shard tests stay parallel"
    );
    for required in [
        "platform = 'cfg(windows)'",
        "filter = 'binary(/^acceptance_/)'",
        "test-group = 'windows-console'",
    ] {
        assert!(
            nextest.contains(required),
            "Windows acceptance test isolation lost {required:?}"
        );
    }
    for required in [
        "name: Platform build and smoke on windows-latest",
        "always() &&",
        "needs: [windows-test-build, windows-candidate-source, windows-tests]",
        "WINDOWS_SOURCE_RESULT: ${{ needs.windows-candidate-source.result }}",
        "test \"$WINDOWS_SOURCE_RESULT\" = success",
        "WINDOWS_BUILD_RESULT: ${{ needs.windows-test-build.result }}",
        "WINDOWS_TESTS_RESULT: ${{ needs.windows-tests.result }}",
        "test \"$WINDOWS_BUILD_RESULT\" = success",
        "test \"$WINDOWS_TESTS_RESULT\" = success",
    ] {
        assert!(
            gate.contains(required),
            "Windows test aggregate gate lost required snippet {required:?}"
        );
    }
    for required in [
        "name: Cache reusable Windows test archive",
        "needs: [windows-test-archive, windows-tests-gate]",
        "needs.windows-tests-gate.result == 'success'",
        "needs.windows-test-archive.outputs.cache_hit != 'true'",
        "actions/cache/save@0057852bfaa89a56745cba8c7296529d2fc39830",
        "key: windows-nextest-${{ runner.os }}-${{ github.sha }}",
    ] {
        assert!(
            archive_cache.contains(required),
            "Windows test archive caching lost required snippet {required:?}"
        );
    }
    assert!(
        !ci.contains("cargo test workspace on Windows"),
        "the serial Windows workspace test must not return"
    );
}

#[test]
fn windows_smokes_can_reuse_the_binary_from_the_nextest_archive() {
    let build_support = include_str!("support/windows_cargo_build.rs");
    assert!(build_support.contains(
        "pub(crate) const PREBUILT_RMUX_BINARY_ENV: &str = \"RMUX_WINDOWS_SMOKE_RMUX_BIN\""
    ));
    assert!(build_support.contains("pub(crate) fn prebuilt_rmux_binary()"));
    assert!(build_support.contains("points to a missing rmux binary"));

    for source in [
        include_str!("../crates/rmux-sdk/tests/common/windows_smoke.rs"),
        include_str!("../crates/ratatui-rmux/tests/ratatui_real_daemon_render_smoke_windows.rs"),
        include_str!("../crates/rmux-server/tests/status_windows.rs"),
        include_str!("../crates/rmux-server/tests/send_keys_windows.rs"),
    ] {
        assert!(
            source.contains("windows_cargo_build::prebuilt_rmux_binary()?"),
            "Windows smoke lost the shared prebuilt rmux fast path"
        );
    }
}

#[test]
fn ci_defers_release_review_until_the_protected_fast_lane_finishes() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let delta = include_str!("../.github/workflows/release-candidate-delta.yml");
    let perf = ci
        .split("\n  release-review-perf:\n")
        .nth(1)
        .expect("release review performance job")
        .split("\n  release-review-sections:\n")
        .next()
        .expect("bounded release review performance job");
    let sections = ci
        .split("\n  release-review-sections:\n")
        .nth(1)
        .expect("release review sections job")
        .split("\n  release-review-gate:\n")
        .next()
        .expect("bounded release review sections job");
    let gate = ci
        .split("\n  release-review-gate:\n")
        .nth(1)
        .expect("release review aggregate gate")
        .split("\n  snap-package:\n")
        .next()
        .expect("bounded release review aggregate gate");

    for required in [
        "name: Release review (perf)",
        "needs: windows-tests-gate",
        "startsWith(github.ref, 'refs/tags/v')",
        "CARGO_BUILD_JOBS: \"4\"",
        "--section perf",
        "target/release-review-ci-perf",
        "${{ github.job }}-${{ hashFiles('Cargo.lock') }}",
    ] {
        assert!(
            perf.contains(required),
            "deferred performance review lost required snippet {required:?}"
        );
    }

    for required in [
        "name: Release review (${{ matrix.section }})",
        "needs: [linux-source-gates, windows-tests-gate]",
        "startsWith(github.ref, 'refs/tags/v')",
        "max-parallel: 7",
        "section: [static, lint, server, xterm, cli, tmux, runtime-sdk]",
        "CARGO_BUILD_JOBS: \"4\"",
        "if: matrix.section == 'tmux'",
        "--section ${{ matrix.section }}",
        "target/release-review-ci-${{ matrix.section }}",
        "${{ matrix.section }}-${{ hashFiles('Cargo.lock') }}",
    ] {
        assert!(
            sections.contains(required),
            "release review sharding lost required snippet {required:?}"
        );
    }

    for required in [
        "name: Release review gate (no package)",
        "always() &&",
        "startsWith(github.ref, 'refs/tags/v')",
        "needs: [release-review-perf, release-review-sections]",
        "RELEASE_REVIEW_PERF_RESULT: ${{ needs.release-review-perf.result }}",
        "RELEASE_REVIEW_RESULT: ${{ needs.release-review-sections.result }}",
        "test \"$RELEASE_REVIEW_PERF_RESULT\" = success",
        "test \"$RELEASE_REVIEW_RESULT\" = success",
    ] {
        assert!(
            gate.contains(required),
            "release review aggregate gate lost required snippet {required:?}"
        );
    }

    for required in [
        "workflow_call:",
        "Candidate release delta gate",
        "--evidence-mode candidate-delta",
        "section: [static, xterm, cli, tmux]",
        "run-id: ${{ inputs.fast_run_id }}",
    ] {
        assert!(
            delta.contains(required),
            "candidate delta lost deduplication invariant {required:?}"
        );
    }
}

#[test]
fn xterm_oracle_inputs_and_filter_are_release_policy() {
    let contract: serde_json::Value =
        serde_json::from_str(include_str!("../.github/release/candidate-contract.json"))
            .expect("candidate contract");
    let policy_paths = contract["policy_paths"]
        .as_array()
        .expect("policy_paths array")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect::<Vec<_>>();
    for path in [
        "tests/xterm-oracle/package-lock.json",
        "tests/xterm-oracle/package.json",
        "tests/xterm-oracle/recovery-oracle.mjs",
    ] {
        assert!(
            policy_paths.contains(&path),
            "candidate policy root omitted xterm oracle input {path}"
        );
    }

    let unix = include_str!("../scripts/release-review-gate.sh");
    assert!(
        unix.contains(
            "scripts/assert-cargo-filter-nonempty.sh 1 -- test -p rmux-server --lib --locked"
        ) && unix.contains("pane_recovery::tests::keyframes_converge_in_independent_xterm_oracle"),
        "Unix xterm oracle may silently select zero tests"
    );

    let windows = include_str!("../scripts/release-review-gate-windows.ps1");
    assert!(
        windows.contains(
            "Assert-CargoFilter 1 @(\n        \"test\", \"-p\", \"rmux-server\", \"--lib\", \"--locked\","
        ) && windows.contains(
            "\"pane_recovery::tests::keyframes_converge_in_independent_xterm_oracle\""
        ),
        "Windows xterm oracle may silently select zero tests"
    );
}

#[test]
fn windows_release_gate_runs_server_lib_tests_under_candidate_identity() {
    let child =
        include_str!("../crates/rmux-server/src/test_shell/final_sink/windows_byte_child.rs");
    assert!(
        child.contains("std::env::var_os(\"RMUX_IDENTITY_PYTHON\")"),
        "the Windows final-sink child no longer reads the identity interpreter; revisit this gate"
    );

    let windows = include_str!("../scripts/release-review-gate-windows.ps1");
    let step = windows
        .split_once("Step \"server lib tests\" {\n")
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map(|(body, _)| body)
        .expect("Windows release gate lost its server lib tests step");
    assert_eq!(
        active_powershell_lines(step),
        [
            r#"    Run-InCandidateIdentity @("cargo", "test", "-p", "rmux-server", "--lib", "--locked", "--", "--test-threads=1")"#,
        ],
        "Windows server lib tests must run under candidate_identity, or final-sink tests fail"
    );

    assert_eq!(
        windows.matches("function Run-InCandidateIdentity(").count(),
        1,
        "the gate must define Run-InCandidateIdentity exactly once"
    );
    let helper = windows
        .split_once("function Run-InCandidateIdentity([string[]]$Arguments) {\n")
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map(|(body, _)| body)
        .expect("Windows release gate lost Run-InCandidateIdentity");
    // candidate_identity refuses the shared target, and every later step needs it back,
    // even when the identity child fails: the restore belongs to the finally of that call.
    assert_eq!(
        active_powershell_lines(helper),
        [
            "    $sharedTargetDir = $env:CARGO_TARGET_DIR",
            "    Remove-Item Env:CARGO_TARGET_DIR",
            "    try {",
            r#"        Run-PythonScript "scripts\candidate_identity.py" (@("with", "--") + $Arguments)"#,
            "    } finally {",
            "        $env:CARGO_TARGET_DIR = $sharedTargetDir",
            "    }",
        ],
        "Run-InCandidateIdentity must clear the shared target, enter candidate_identity and restore the target in finally"
    );
}

/// Lines PowerShell executes in a script block body: blank and `#` comment lines removed.
fn active_powershell_lines(body: &str) -> Vec<&str> {
    body.lines()
        .filter(|line| {
            let line = line.trim_start();
            !line.is_empty() && !line.starts_with('#')
        })
        .collect()
}

#[test]
fn release_review_gates_match_daemon_stack_budget() {
    let unix = include_str!("../scripts/release-review-gate.sh");
    let windows = include_str!("../scripts/release-review-gate-windows.ps1");
    let daemon_runtime = include_str!("../src/server_runtime.rs");

    assert!(unix.contains("export RUST_MIN_STACK=8388608"));
    assert!(unix.contains("printf 'rust-min-stack=%s\\n' \"$RUST_MIN_STACK\""));
    assert!(windows.contains("$env:RUST_MIN_STACK = \"8388608\""));
    assert!(windows.contains("Write-Host \"rust-min-stack=$env:RUST_MIN_STACK\""));
    assert!(
        daemon_runtime.contains("const DAEMON_WORKER_THREAD_STACK_SIZE: usize = 8 * 1024 * 1024;")
    );
}

#[test]
fn ci_keeps_release_only_work_behind_the_protected_fast_lane() {
    let ci = include_str!("../.github/workflows/ci.yml");
    assert!(ci.contains("release_qualification:"));
    assert!(
        ci.contains("description: Run the release-only delta after proving an exact fast main run")
    );
    assert!(ci.contains("name: Verify exhaustive fast evidence"));
    assert!(ci.contains("--kind fast"));
    assert!(ci.contains("uses: ./.github/workflows/release-candidate-delta.yml"));

    for (job, next_job) in [
        ("snap-package", "nix-flake"),
        ("nix-flake", "linux-sdk-smoke"),
        ("windows-package-build", "windows-package-runtime-smoke"),
    ] {
        let block = ci
            .split(&format!("\n  {job}:\n"))
            .nth(1)
            .unwrap_or_else(|| panic!("missing {job} job"))
            .split(&format!("\n  {next_job}:\n"))
            .next()
            .unwrap_or_else(|| panic!("unbounded {job} job"));
        assert!(
            block.contains("needs: windows-tests-gate"),
            "{job} must not contend with protected fast-lane jobs"
        );
        assert!(
            block.contains("startsWith(github.ref, 'refs/tags/v')"),
            "{job} must run for release tags"
        );
        assert!(
            !block.contains("github.event_name == 'push'"),
            "{job} must not extend ordinary main pushes"
        );
    }
}

#[test]
fn release_qualification_replaces_replayed_runtime_with_release_delta() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let delta = include_str!("../.github/workflows/release-candidate-delta.yml");
    let runtime = ci
        .split("\n  windows-runtime-smoke:\n")
        .nth(1)
        .expect("native Windows runtime smoke job");

    for required in [
        "name: Native Windows runtime smoke",
        "startsWith(github.ref, 'refs/tags/v')",
        "github.event_name == 'workflow_dispatch'",
        "inputs.windows_runtime_smoke",
    ] {
        assert!(
            runtime.contains(required),
            "native Windows runtime smoke lost dispatch condition {required:?}"
        );
    }
    assert!(
        !runtime.contains("github.event_name == 'push'"),
        "native Windows runtime smoke must remain tag- or dispatch-only"
    );
    assert!(delta.contains("name: Candidate delta Windows Ctrl policy"));
    assert!(delta.contains("windows_ctrl_matrix.ps1 -StaticMatrixSpec"));
    assert!(!delta.contains("cargo test -p rmux --locked --test windows_ctrl_matrix_spec"));
    assert!(delta.contains("name: Candidate delta Windows channel-result digest"));
    assert!(delta.contains("shell: pwsh"));
    assert!(delta.contains("[IO.File]::WriteAllText("));
    assert!(delta.contains("digest=\"$(sha256sum < \"$RMUX_TARGET_EVIDENCE\" | cut -d' ' -f1)\""));
    assert!(delta.contains(
        "WINDOWS_CHANNEL_DIGEST_RESULT: ${{ needs.windows-channel-result-digest.result }}"
    ));
    assert!(delta.contains("test \"$WINDOWS_CHANNEL_DIGEST_RESULT\" = success"));
    assert!(!delta.contains("actions/attest@"));

    for (job, next_job) in [
        ("release-review-perf", "release-review-sections"),
        ("snap-package", "nix-flake"),
        ("nix-flake", "linux-sdk-smoke"),
        ("windows-package-build", "windows-package-runtime-smoke"),
    ] {
        let block = ci
            .split(&format!("\n  {job}:\n"))
            .nth(1)
            .unwrap_or_else(|| panic!("missing {job} job"))
            .split(&format!("\n  {next_job}:\n"))
            .next()
            .unwrap_or_else(|| panic!("unbounded {job} job"));
        assert!(
            !block.contains("inputs.windows_runtime_smoke"),
            "the targeted native runtime input must not enable {job}"
        );
    }
}

#[test]
fn ordinary_main_pushes_skip_the_windows_release_package_chain() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let package_input = ci
        .split("\n      windows_package_smoke:\n")
        .nth(1)
        .expect("Windows package workflow-dispatch input")
        .split("\n      release_qualification:\n")
        .next()
        .expect("bounded Windows package workflow-dispatch input");
    assert!(package_input.contains("default: false"));

    let build = ci
        .split("\n  windows-package-build:\n")
        .nth(1)
        .expect("Windows package build job")
        .split("\n  windows-package-runtime-smoke:\n")
        .next()
        .expect("bounded Windows package build job");
    let runtime = ci
        .split("\n  windows-package-runtime-smoke:\n")
        .nth(1)
        .expect("Windows package runtime smoke job")
        .split("\n  windows-package-harness-smoke:\n")
        .next()
        .expect("bounded Windows package runtime smoke job");
    let harness = ci
        .split("\n  windows-package-harness-smoke:\n")
        .nth(1)
        .expect("Windows package harness smoke job")
        .split("\n  windows-package-preflight:\n")
        .next()
        .expect("bounded Windows package harness smoke job");
    let gate = ci
        .split("\n  windows-package-preflight:\n")
        .nth(1)
        .expect("Windows package preflight gate")
        .split("\n  windows-cross:\n")
        .next()
        .expect("bounded Windows package preflight gate");

    let build_comments = build
        .lines()
        .filter(|line| line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        build_comments.contains("Ordinary main pushes"),
        "the package entry point must document why ordinary main pushes skip it"
    );

    for block in [build, gate] {
        for required in [
            "startsWith(github.ref, 'refs/tags/v')",
            "github.event_name == 'workflow_dispatch'",
            "inputs.windows_package_smoke",
        ] {
            assert!(
                block.contains(required),
                "Windows package entry point lost condition {required:?}"
            );
        }
        assert!(
            !block.contains("github.event_name == 'push'"),
            "ordinary main pushes must not enable the Windows package chain"
        );
    }

    assert!(runtime.contains("needs: windows-package-build"));
    assert!(harness.contains("needs: [windows-package-build, windows-test-archive]"));
    assert!(gate.contains(
        "needs: [windows-package-build, windows-package-runtime-smoke, windows-package-harness-smoke]"
    ));
}

#[test]
fn ci_documents_the_parallel_test_and_crt_boundaries() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let platform = ci
        .split("\n  platform-runtime:\n")
        .nth(1)
        .expect("portable platform runtime job")
        .split("\n  windows-candidate-source:\n")
        .next()
        .expect("bounded portable platform runtime job");
    let platform_comments = platform
        .lines()
        .filter(|line| line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        platform_comments.contains("parallel-safe"),
        "the macOS job must document the proven parallel-safe test boundary"
    );
    assert!(
        platform_comments.contains("serial"),
        "the macOS job must document which tests retain serial scheduling"
    );

    let harness = ci
        .split("\n  windows-package-harness-smoke:\n")
        .nth(1)
        .expect("Windows package harness smoke job")
        .split("\n  windows-package-preflight:\n")
        .next()
        .expect("bounded Windows package harness smoke job");
    let harness_comments = harness
        .lines()
        .filter(|line| line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        harness_comments.contains("dynamic CRT"),
        "the package harness must disclose the archived test driver's CRT mode"
    );
    assert!(
        harness_comments.contains("CRT-static"),
        "the package harness must distinguish the CRT-static binaries under test"
    );
}

#[test]
fn required_linux_perf_check_is_intentionally_uncached() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let perf = ci
        .split("\n  linux-perf-smoke:\n")
        .nth(1)
        .expect("Linux performance smoke job")
        .split("\n  linux-dependency-audit:\n")
        .next()
        .expect("bounded Linux performance smoke job");

    assert!(perf.contains("Intentionally uncached"));
    assert!(!perf.contains("uses: actions/cache@"));
    assert!(!perf.contains("uses: actions/cache/restore@"));
    assert!(!perf.contains("uses: actions/cache/save@"));
}

#[test]
fn windows_package_smokes_own_release_daemons_inside_the_runner_job() {
    let verifier = include_str!("../scripts/verify-package-windows.ps1");
    let sdk_harness = include_str!("../crates/rmux-sdk/tests/common/windows_smoke.rs");
    let mouse_harness = include_str!("windows_mouse_border_resize.rs");
    let daemon_policy = include_str!("../crates/rmux-os/src/daemon.rs");

    for required in [
        "Start-PackageDaemon",
        "--__internal-daemon",
        "--startup-ready-event",
        "NewPackagePipeName",
        "Stop-PackageDaemon",
        "RMUX_SDK_WINDOWS_SMOKE_PIPE",
        "RMUX_MOUSE_BORDER_RMUX_DAEMON_BIN",
    ] {
        assert!(
            verifier.contains(required),
            "Windows package verification lost {required}"
        );
    }
    assert!(verifier.contains("NewPackagePipeName([string]$Binary, [string]$Label)"));
    assert!(verifier.contains("@(\"-L\", $Label, \"diagnose\", \"--json\")"));
    assert!(verifier.contains("$diagnostics.socket_path"));
    assert!(verifier.contains(
        "$mouseTest = \"mouse_drag_on_vertical_border_resizes_horizontal_split_through_attach_binding\""
    ));
    assert!(verifier.contains("$filterArgs = @("));
    assert!(verifier.contains("& \"$PSScriptRoot/assert-cargo-filter-nonempty.ps1\" @filterArgs"));
    assert!(verifier.contains("\"--exact\""));
    assert!(verifier.contains("\"--test-threads=1\""));
    assert!(
        !verifier.contains(r#"\\.\pipe\rmux-package-$component"#),
        "package verification must use the identity-bound endpoint resolved by RMUX"
    );
    assert!(sdk_harness.contains("RMUX_SDK_WINDOWS_SMOKE_PIPE"));
    assert!(sdk_harness.contains("builder(&pipe_name).connect().await?"));
    assert!(mouse_harness.contains("RMUX_MOUSE_BORDER_RMUX_DAEMON_BIN"));
    assert!(mouse_harness.contains(
        r#".args([
                "-L",
                label,
                "-S",
                &private_endpoint::socket_path(label),
                "diagnose",
                "--json",
            ])"#
    ));
    assert!(mouse_harness.contains(".get(\"socket_path\")"));
    assert!(mouse_harness.contains(
        r#"vec![
        "-L".to_owned(),
        label.to_owned(),
        "-S".to_owned(),
        private_endpoint::socket_path(label),
    ]"#
    ));
    assert!(
        !mouse_harness.contains(r"\\.\pipe\rmux-package-mouse"),
        "mouse package smoke must not handcraft a Windows pipe name"
    );
    assert!(mouse_harness.contains("rmux_os::daemon::StartupReadyEvent::new()?"));
    assert!(daemon_policy.contains(
        "#[cfg(all(windows, not(debug_assertions)))]\nconst fn internal_caller_job_test_opt_in_enabled() -> bool {\n    false"
    ));
}

#[test]
fn ci_runs_the_windows_release_package_preflight_before_tagging() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let build = ci
        .split("\n  windows-package-build:\n")
        .nth(1)
        .expect("Windows package build job")
        .split("\n  windows-package-runtime-smoke:\n")
        .next()
        .expect("bounded Windows package build job");
    let runtime = ci
        .split("\n  windows-package-runtime-smoke:\n")
        .nth(1)
        .expect("Windows package runtime smoke job")
        .split("\n  windows-package-harness-smoke:\n")
        .next()
        .expect("bounded Windows package runtime smoke job");
    let harness = ci
        .split("\n  windows-package-harness-smoke:\n")
        .nth(1)
        .expect("Windows package harness smoke job")
        .split("\n  windows-package-preflight:\n")
        .next()
        .expect("bounded Windows package harness smoke job");
    let gate = ci
        .split("\n  windows-package-preflight:\n")
        .nth(1)
        .expect("Windows package preflight gate")
        .split("\n  windows-cross:\n")
        .next()
        .expect("bounded Windows package preflight gate");

    for required in [
        "name: Windows release package build",
        "runs-on: windows-latest",
        "needs: windows-tests-gate",
        "startsWith(github.ref, 'refs/tags/v')",
        "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS: \"-C target-feature=+crt-static\"",
        "windows-package-${{ runner.os }}-${{ runner.arch }}-rust-1.96.1-${{ hashFiles('Cargo.lock', 'scripts/package-windows.ps1', 'scripts/verify-package-windows.ps1') }}",
        "./scripts/package-windows.ps1",
        "./scripts/verify-package-windows.ps1",
        "Remove-Item -LiteralPath $outputDir -Recurse -Force",
        "$archives.Count -ne 1",
        "-RequireReleaseArtifact",
        "-ExpectedGitSha \"${{ github.sha }}\"",
        "name: rmux-windows-package-${{ github.sha }}",
    ] {
        assert!(
            build.contains(required),
            "Windows package build lost {required}"
        );
    }
    assert!(!build.contains("self-hosted"));
    assert!(!build.contains("-RunBinary"));
    assert!(!build.contains("-RunDaemonSmoke"));
    assert!(!build.contains("-RunSdkSmoke"));
    assert!(!build.contains("-RunMouseBorderSmoke"));

    for required in [
        "name: Windows package runtime smoke",
        "needs: windows-package-build",
        "runs-on: windows-latest",
        "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS: \"-C target-feature=+crt-static\"",
        "name: rmux-windows-package-${{ github.sha }}",
        "$archives.Count -ne 1",
        "-RunBinary",
        "-RunDaemonSmoke",
        "-RequireReleaseArtifact",
        "-ExpectedGitSha \"${{ github.sha }}\"",
    ] {
        assert!(
            runtime.contains(required),
            "Windows package runtime smoke lost {required}"
        );
    }

    for required in [
        "name: Windows package harness smoke (${{ matrix.smoke }})",
        "needs: [windows-package-build, windows-test-archive]",
        "runs-on: windows-latest",
        "max-parallel: 2",
        "smoke: [sdk, mouse]",
        "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS: \"-C target-feature=+crt-static\"",
        "name: rmux-windows-nextest-${{ github.sha }}",
        "$archives.Count -ne 1",
        "NextestArchive = \"target/windows-nextest.tar.zst\"",
        "$arguments.RunSdkSmoke = $true",
        "$arguments.RunMouseBorderSmoke = $true",
        "RequireReleaseArtifact = $true",
        "ExpectedGitSha = \"${{ github.sha }}\"",
    ] {
        assert!(
            harness.contains(required),
            "Windows package harness smoke lost {required}"
        );
    }

    for required in [
        "name: Windows release package preflight",
        "always() &&",
        "startsWith(github.ref, 'refs/tags/v')",
        "needs: [windows-package-build, windows-package-runtime-smoke, windows-package-harness-smoke]",
        "WINDOWS_PACKAGE_BUILD_RESULT: ${{ needs.windows-package-build.result }}",
        "WINDOWS_PACKAGE_RUNTIME_RESULT: ${{ needs.windows-package-runtime-smoke.result }}",
        "WINDOWS_PACKAGE_HARNESS_RESULT: ${{ needs.windows-package-harness-smoke.result }}",
    ] {
        assert!(
            gate.contains(required),
            "Windows package preflight gate lost {required}"
        );
    }
    assert!(!runtime.contains("self-hosted"));
    assert!(!harness.contains("self-hosted"));
    assert!(!gate.contains("self-hosted"));
}

#[test]
fn release_publication_waits_for_native_and_package_validations() {
    let release = include_str!("../.github/workflows/release.yml");
    assert!(release.contains("concurrency:\n  group: rmux-release\n  cancel-in-progress: false"));

    let build = release
        .split("\n  build:\n")
        .nth(1)
        .expect("release build job")
        .split("\n  platform-gates:\n")
        .next()
        .expect("bounded release build job");
    assert!(build.contains("- os: windows-latest"));
    assert!(!build.contains("self-hosted"));
    assert!(!build.contains("rmux-windows-interactive"));

    let platform_gates = release
        .split("\n  platform-gates:\n")
        .nth(1)
        .expect("native platform gates job")
        .split("\n  snap:\n")
        .next()
        .expect("bounded native platform gates job");
    assert!(platform_gates.contains("macos-15-intel"));
    assert!(platform_gates.contains("macos-15"));
    assert!(platform_gates.contains("windows-latest"));
    assert!(platform_gates.contains("name: Windows native release review gate"));
    assert!(platform_gates.contains("release-review-gate-windows.ps1 -SkipPackage -SkipClippy"));
    assert!(platform_gates.contains("name: macOS native runtime smoke"));
    assert!(platform_gates.contains("run: scripts/smoke-macos.sh"));

    let external_validation = release
        .split("\n  validate-external-configuration:\n")
        .nth(1)
        .expect("external rollout validation job")
        .split("\n  package-repository-snapshot:\n")
        .next()
        .expect("bounded external rollout validation job");
    assert!(external_validation.contains("gh api \"repos/$RMUX_PACKAGE_REPO\""));
    assert!(external_validation.contains(".permissions.push // false"));
    assert!(external_validation.contains("case \"${RELEASE_REF#v}\" in"));
    assert!(!external_validation.contains("needs:\n      - source-gates"));

    let package_snapshot = release
        .split("\n  package-repository-snapshot:\n")
        .nth(1)
        .expect("package repository snapshot job")
        .split("\n  prepare-release:\n")
        .next()
        .expect("bounded package repository snapshot job");
    assert!(package_snapshot.contains("name: Snapshot retained Linux package history"));
    assert!(package_snapshot.contains("name: Resolve package history requirement"));
    assert!(package_snapshot.contains("SKIP_EXTERNAL_PACKAGE_PUBLISH:"));
    assert!(!package_snapshot.contains("- source-gates"));
    assert!(package_snapshot.contains("GH_TOKEN: ${{ secrets.RMUX_PACKAGE_REPO_TOKEN }}"));
    assert!(package_snapshot.contains("gh repo clone \"$RMUX_PACKAGE_REPO\""));
    assert!(package_snapshot.contains("package-repository-history.tar.gz"));
    assert!(!package_snapshot.contains("git push"));

    let prepare = release
        .split("\n  prepare-release:\n")
        .nth(1)
        .expect("release preparation job")
        .split("\n  publish-snap:\n")
        .next()
        .expect("bounded release preparation job");
    assert!(prepare.contains("name: Prepare signed release draft"));
    assert!(prepare.contains(
        "- source-gates\n      - build\n      - platform-gates\n      - snap\n      - package-repository-snapshot"
    ));
    assert!(prepare.contains("--draft"));
    assert!(prepare.contains("gh release upload"));
    assert!(prepare.contains("pattern: rmux-${{ env.RELEASE_REF }}-*"));
    assert!(prepare.contains("name: package-repository-history-${{ env.RELEASE_REF }}"));
    assert!(
        prepare.contains("target/package-repository-snapshot/package-repository-history.tar.gz")
    );
    assert!(!prepare.contains("git clone"));
    let current_assets = prepare
        .find("sha256sum --check --strict SHA256SUMS")
        .expect("current release asset validation");
    let retained_history = prepare
        .find("scripts/retain-linux-package-history.py")
        .expect("authenticated Linux package history import");
    let repository_base_capture = prepare
        .find("git -C target/package-repository-history rev-parse --verify 'HEAD^{commit}'")
        .expect("package repository base capture");
    let repository_generation = prepare
        .find("- name: Generate Linux package repositories")
        .expect("Linux repository generation");
    assert!(current_assets < retained_history);
    assert!(repository_base_capture < retained_history);
    assert!(retained_history < repository_generation);
    let retention_step = &prepare[retained_history..repository_generation];
    assert!(retention_step.contains("target/package-repository-inputs"));
    assert!(retention_step.contains("--staging-dir target/package-repository-inputs"));
    assert!(!retention_step.contains("--assets-dir release-assets"));
    for required_architecture in [
        "--apt-architecture amd64",
        "--apt-architecture arm64",
        "--rpm-architecture x86_64",
        "--rpm-architecture aarch64",
    ] {
        assert!(retention_step.contains(required_architecture));
    }
    let repository_step = &prepare[repository_generation..];
    assert!(repository_step
        .contains("--previous-repository-dir target/package-repository-history/debian"));
    assert_eq!(
        repository_step
            .matches("--input-dir target/package-repository-inputs")
            .count(),
        2,
        "both repository generators must consume isolated N/N-1 staging"
    );
    assert!(repository_step.contains("PACKAGE_REPOSITORY_BASE"));
    assert!(!repository_step.contains("--input-dir release-assets"));
    for generated_architecture in ["--architecture amd64", "--architecture arm64"] {
        assert!(repository_step.contains(generated_architecture));
    }
    assert!(repository_step.contains("--rpm-signing-version \"$PACKAGE_VERSION\""));
    assert!(
        repository_step.contains("--previous-repository-dir target/package-repository-history/rpm")
    );
    for public_mutation in ["--draft=false", "git push", "choco push", "action-publish"] {
        assert!(
            !prepare.contains(public_mutation),
            "release preparation performed public mutation {public_mutation:?}"
        );
    }
    for store_secret in [
        "SNAPCRAFT_STORE_CREDENTIALS",
        "RMUX_PACKAGE_REPO_TOKEN",
        "CHOCOLATEY_API_KEY",
    ] {
        assert!(
            !prepare.contains(store_secret),
            "draft preparation must not receive store secret {store_secret}"
        );
    }

    let winget = release
        .split("\n  validate-winget:\n")
        .nth(1)
        .expect("WinGet validation job")
        .split("\n  validate-chocolatey:\n")
        .next()
        .expect("bounded WinGet validation job");
    assert!(winget.contains("- prepare-release"));
    assert!(winget.contains("release-validation-assets-${{ env.RELEASE_REF }}"));
    assert!(winget.contains("winget validate --manifest"));
    assert!(!winget.contains("gh release download"));

    let chocolatey_validation = release
        .split("\n  validate-chocolatey:\n")
        .nth(1)
        .expect("Chocolatey validation job")
        .split("\n  publish:\n")
        .next()
        .expect("bounded Chocolatey validation job");
    assert!(chocolatey_validation.contains("- prepare-release"));
    assert!(chocolatey_validation.contains("choco pack"));
    assert!(!chocolatey_validation.contains("choco push"));
    assert!(!chocolatey_validation.contains("CHOCOLATEY_API_KEY"));

    let publish = release
        .split("\n  publish:\n")
        .nth(1)
        .expect("canonical publication job")
        .split("\n  publish-linux-repositories:\n")
        .next()
        .expect("bounded canonical publication job");
    for prerequisite in [
        "- prepare-release",
        "- validate-external-configuration",
        "- validate-winget",
        "- validate-chocolatey",
    ] {
        assert!(publish.contains(prerequisite));
    }
    assert!(publish.contains("name: Publish canonical GitHub release"));
    assert!(publish.contains("--draft=false"));
    assert!(publish.contains("cannot be made transactionally atomic"));
    assert!(publish.contains("is already public"));
    for store_secret in [
        "SNAPCRAFT_STORE_CREDENTIALS",
        "RMUX_PACKAGE_REPO_TOKEN",
        "CHOCOLATEY_API_KEY",
    ] {
        assert!(
            !publish.contains(store_secret),
            "canonical publication must not receive store secret {store_secret}"
        );
    }

    let linux_publish = release
        .split("\n  publish-linux-repositories:\n")
        .nth(1)
        .expect("Linux repository publication job")
        .split("\n  publish-chocolatey:\n")
        .next()
        .expect("bounded Linux repository publication job");
    assert!(linux_publish.contains("- publish"));
    assert!(linux_publish.contains("git push"));
    let repository_validation = linux_publish
        .find("sha256sum --check --strict SHA256SUMS")
        .expect("downloaded repository validation");
    let repository_base_guard = linux_publish
        .find("scripts/verify-package-repository-base.sh")
        .expect("package repository compare-and-swap guard");
    let repository_replace = linux_publish
        .find("rm -rf \"$work/debian\" \"$work/rpm\"")
        .expect("package repository replacement");
    let repository_stage = linux_publish
        .find("git add _headers index.html debian rpm")
        .expect("atomic repository staging");
    let repository_commit = linux_publish
        .find("git commit -m")
        .expect("atomic repository commit");
    let repository_push = linux_publish
        .find("git push")
        .expect("atomic repository push");
    assert!(repository_validation < repository_stage);
    assert!(repository_validation < repository_base_guard);
    assert!(repository_base_guard < repository_replace);
    assert!(repository_stage < repository_commit);
    assert!(repository_commit < repository_push);
    assert!(!linux_publish.contains("git push --force"));

    let snap_publish = release
        .split("\n  publish-snap:\n")
        .nth(1)
        .expect("Snap publication job")
        .split("\n  validate-winget:\n")
        .next()
        .expect("bounded Snap publication job");
    assert!(snap_publish.contains("- publish"));
    assert!(snap_publish.contains("snapcore/action-publish@"));

    let chocolatey_publish = release
        .split("\n  publish-chocolatey:\n")
        .nth(1)
        .expect("Chocolatey publication job");
    assert!(chocolatey_publish.contains("- publish"));
    assert!(chocolatey_publish.contains("- validate-chocolatey"));
    assert!(chocolatey_publish.contains("choco push"));
    assert!(chocolatey_publish.contains("-SkipDaemon"));
}

#[test]
fn chocolatey_retry_is_bounded_to_a_verified_public_release() {
    let workflow = include_str!("../.github/workflows/publish-chocolatey.yml");

    assert!(workflow.contains("environment: release"));
    assert!(workflow.contains("ref: ${{ env.RELEASE_REF }}"));
    assert!(workflow.contains("release tag signature is not verified by GitHub"));
    assert!(workflow.contains("public release target does not match the signed tag"));
    assert!(workflow.contains("gh release download"));
    assert!(workflow.contains("Get-FileHash -Algorithm SHA256"));
    assert!(workflow.contains("scripts/generate-chocolatey-package.sh"));
    assert!(workflow.contains("choco install rmux"));
    assert!(workflow.contains("-SkipDaemon"));
    assert!(workflow.contains("choco push"));
    assert!(!workflow.contains("snapcraft"));
    assert!(!workflow.contains("cargo build"));
}

#[test]
fn workflows_install_the_workspace_toolchain_instead_of_floating_stable() {
    let ci = include_str!("../.github/workflows/ci.yml");
    let release = include_str!("../.github/workflows/release.yml");

    for (name, workflow, deliberate_other_toolchains) in
        [("CI", ci, 1_usize), ("release", release, 0_usize)]
    {
        assert!(
            !workflow.contains("toolchain: stable"),
            "{name} installs components on floating stable even though rust-toolchain.toml pins 1.96.1"
        );
        let action_count = workflow.matches("uses: dtolnay/rust-toolchain@").count();
        let workspace_pin_count = workflow.matches("toolchain: \"1.96.1\"").count();
        assert_eq!(
            workspace_pin_count + deliberate_other_toolchains,
            action_count,
            "every {name} rust-toolchain action must install the workspace pin; only the byte-reproducible WASM job may use its separate recorded compiler"
        );
    }
}

#[test]
fn rustup_downloads_retry_transient_network_failures() {
    for (name, workflow) in [
        ("CI", include_str!("../.github/workflows/ci.yml")),
        (
            "release candidate delta",
            include_str!("../.github/workflows/release-candidate-delta.yml"),
        ),
        ("release", include_str!("../.github/workflows/release.yml")),
    ] {
        assert!(
            workflow.contains("RUSTUP_MAX_RETRIES: \"10\""),
            "{name} does not retry transient rustup downloads"
        );
    }
}

#[test]
fn every_ci_and_release_job_has_a_bounded_runtime() {
    for (workflow_name, workflow) in [
        ("ci", include_str!("../.github/workflows/ci.yml")),
        (
            "release-candidate-delta",
            include_str!("../.github/workflows/release-candidate-delta.yml"),
        ),
        ("release", include_str!("../.github/workflows/release.yml")),
        (
            "scorecard",
            include_str!("../.github/workflows/scorecard.yml"),
        ),
    ] {
        let jobs = workflow
            .split_once("\njobs:\n")
            .map(|(_, jobs)| jobs)
            .expect("workflow jobs section");
        let mut current_job: Option<&str> = None;
        let mut current_has_timeout = false;
        let mut current_is_reusable_call = false;

        for line in jobs.lines().chain(std::iter::once("  end:")) {
            let is_job_header =
                line.starts_with("  ") && !line.starts_with("    ") && line.ends_with(':');
            if is_job_header {
                if let Some(job) = current_job {
                    assert!(
                        current_has_timeout || current_is_reusable_call,
                        "{workflow_name} job {job} must set timeout-minutes"
                    );
                }
                current_job = Some(line.trim_end_matches(':').trim());
                current_has_timeout = false;
                current_is_reusable_call = false;
            } else if line.trim_start().starts_with("timeout-minutes:") {
                current_has_timeout = true;
            } else if line.trim_start().starts_with("uses: ./.github/workflows/") {
                current_is_reusable_call = true;
            }
        }
    }
}

#[test]
fn windows_package_reuses_the_exact_release_tested_binaries() {
    let release = include_str!("../.github/workflows/release.yml");
    let package = include_str!("../scripts/package-windows.ps1");

    for required in [
        "rmux-windows-release-binaries",
        "binary_sha256",
        "helper_binary_sha256",
        "daemon_binary_sha256",
        "-ReuseReleaseBinaries",
        "-ReleaseBinaryManifest",
    ] {
        assert!(
            release.contains(required) && package.contains(required),
            "Windows release binary reuse lost {required}"
        );
    }
    assert!(package.contains("-SkipBuild and -ReuseReleaseBinaries are mutually exclusive"));
    assert!(package.contains("-ReuseReleaseBinaries requires a clean tracked worktree"));
    assert!(package.contains("release binary manifest Git commit does not match HEAD"));
    assert!(package.contains("-not $SkipBuild -and -not $ReuseReleaseBinaries"));

    let package_step = release
        .split("- name: Create Windows archive")
        .nth(1)
        .expect("Windows archive step");
    let package_step = package_step
        .split("- uses: actions/upload-artifact")
        .next()
        .expect("bounded Windows archive step");
    assert!(package_step.contains("-ReuseReleaseBinaries"));
    assert!(package_step.contains("target/windows-release-evidence/release-binaries.json"));
}

#[test]
fn windows_installer_transactions_complete_package_and_preserves_failed_rollback() {
    let installer = include_str!("../scripts/install-windows.ps1");
    let lock = installer
        .split_once("function Enter-InstallTransactionLock")
        .map(|(_, lock)| lock)
        .and_then(|lock| lock.split_once("function Exit-InstallTransactionLock"))
        .map(|(lock, _)| lock)
        .expect("bounded installer transaction-lock acquisition");
    assert!(lock.contains("[System.IO.FileMode]::OpenOrCreate"));
    assert!(lock.contains("[System.IO.FileShare]::None"));
    assert!(lock.contains("[System.IO.IOException]"));
    assert!(lock.contains("$_.Exception.HResult -band 0xFFFF"));
    assert!(lock.contains("AddSeconds(30)"));
    assert!(lock.contains("Start-Sleep -Milliseconds 50"));

    let transaction = installer
        .split_once("function Install-PackageFileSet")
        .map(|(_, transaction)| transaction)
        .and_then(|transaction| transaction.split_once("function Test-PackageRoot"))
        .map(|(transaction, _)| transaction)
        .expect("bounded Install-PackageFileSet function");

    let initial_state = transaction
        .find("$preserveTransactionBackup = $false")
        .expect("backup cleanup is enabled by default");
    let transaction_body = transaction.find("try {").expect("transaction body");
    assert!(initial_state < transaction_body);

    let rollback_failure = transaction
        .split_once("if ($rollbackErrors.Count -gt 0)")
        .map(|(_, failure)| failure)
        .and_then(|failure| failure.split_once("previous package restored"))
        .map(|(failure, _)| failure)
        .expect("bounded rollback-failure branch");
    assert!(rollback_failure.contains("$preserveTransactionBackup = $true"));
    assert!(rollback_failure.contains("recovery backup preserved at"));
    assert!(rollback_failure.contains("Stop running rmux processes"));
    assert!(rollback_failure.contains("restore"));

    let cleanup = transaction
        .rsplit_once("} finally {")
        .map(|(_, cleanup)| cleanup)
        .expect("transaction cleanup");
    let cleanup_guard = cleanup
        .find("if (-not $preserveTransactionBackup)")
        .expect("cleanup guard");
    let remove_backup = cleanup
        .find("Remove-Item -Recurse -Force")
        .expect("backup cleanup");
    assert!(cleanup_guard < remove_backup);

    assert_eq!(
        transaction
            .matches("$preserveTransactionBackup = $false")
            .count(),
        1,
        "normal success and a successful rollback must retain the default cleanup state"
    );
    assert_eq!(
        transaction.matches("$preserveTransactionBackup = $true").count(),
        1,
        "only a failed rollback may retain the backup; normal success and a successful rollback must still clean it up"
    );

    let package_install = installer
        .split_once("function Install-PackageRoot")
        .map(|(_, install)| install)
        .and_then(|install| install.split_once("if ([string]::IsNullOrWhiteSpace($InstallDir))"))
        .map(|(install, _)| install)
        .expect("bounded Install-PackageRoot function");
    let share_plan = package_install
        .find("Get-ChildItem -LiteralPath $shareSource -Recurse -File -Force")
        .expect("share files are enumerated into the package transaction");
    let root_plan = package_install
        .find("foreach ($optional in")
        .expect("optional root files are enumerated into the package transaction");
    let commit = package_install
        .find("Install-PackageFileSet $installPlan $destination $Verify")
        .expect("one package transaction installs the complete plan");
    let lock_enter = package_install
        .find("$installLock = Enter-InstallTransactionLock $installRoot")
        .expect("package transaction acquires the destination-scoped lock");
    let lock_exit = package_install
        .find("Exit-InstallTransactionLock $installLock")
        .expect("package transaction releases the destination-scoped lock");
    assert!(lock_enter < commit && commit < lock_exit);
    assert!(package_install[lock_enter..lock_exit].contains("} finally {"));
    assert!(share_plan < commit && root_plan < commit);
    assert!(!package_install.contains("Copy-Tree"));
    assert!(transaction.contains("Invoke-InstallCheckpoint \"after-copy-package\""));
}

#[test]
fn perf_current_and_darwin_baseline_validation_fail_closed_on_identity_drift() {
    let bench = include_str!("../scripts/perf-bench.sh");
    let baseline_generator = include_str!("../scripts/perf-baseline.sh");
    let comparator = include_str!("../scripts/perf-diff.py");
    let baseline_check = include_str!("../scripts/check-perf-baseline.py");
    let gate = include_str!("../scripts/release-review-gate.sh");
    for required in [
        "rmux-perf-current",
        "expected_git_commit",
        "host_fingerprint",
        "binary_sha256",
        "build_mode",
    ] {
        assert!(
            bench.contains(required),
            "perf current artifact lost {required}"
        );
    }
    for required in [
        "--expected-current-commit",
        "--expected-current-host-fingerprint",
        "--expected-current-provenance",
        "--max-current-age-seconds",
    ] {
        assert!(
            comparator.contains(required),
            "perf comparator lost {required}"
        );
    }
    assert!(baseline_check.contains("baseline was recorded from a dirty worktree"));
    assert!(baseline_check.contains("Darwin baseline is missing an explicit clean-worktree stamp"));
    assert!(baseline_check.contains("missing or invalid environment.host_fingerprint"));
    assert!(baseline_check.contains("does not match expected"));
    assert!(baseline_check.contains("personal home path leaked"));
    assert!(baseline_check.contains("must be repository-relative"));
    assert!(baseline_check.contains("baseline must be recorded from exact release tag"));
    assert!(baseline_check.contains("baseline/source git identities do not match"));
    assert!(baseline_generator.contains("write_portable_source"));
    assert!(baseline_generator.contains("python3 scripts/check-perf-baseline.py"));
    assert!(baseline_generator.contains("\"$json_path\""));
    assert!(baseline_generator.contains("--expected-platform \"$platform\""));
    for (name, baseline) in [
        (
            "Darwin",
            include_str!("../benches/perf/baselines/release-0.9.0.json"),
        ),
        (
            "Linux",
            include_str!("../benches/perf/baselines/release-0.9.0-linux.json"),
        ),
    ] {
        let baseline_json: serde_json::Value =
            serde_json::from_str(baseline).expect("perf baseline JSON");
        assert_eq!(
            baseline_json["git"]["commit"], "b2f80522bae2927e22d81e5c902b727623f934d0",
            "{name} perf baseline is not anchored to the v0.9.0 commit"
        );
        assert_eq!(
            baseline_json["git"]["describe"], "v0.9.0",
            "{name} perf baseline is not anchored to the v0.9.0 tag"
        );
        assert_eq!(
            baseline_json["source"]["git"], baseline_json["git"],
            "{name} baseline/source git identities differ"
        );
        assert!(
            !baseline.contains("/Users/") && !baseline.contains("/home/"),
            "{name} perf baseline leaked a personal home path"
        );
    }
    assert!(gate.contains("missing required Darwin perf baseline"));
    assert!(gate.contains("run this mandatory comparison on the baseline owner host"));
    assert!(gate.contains("perf-gate=portable-budget enforcement=absolute-budgets"));
    assert!(gate.contains("scripts/check-perf-current.py"));
}

#[test]
#[cfg(unix)]
fn perf_baseline_validator_rejects_relabelled_or_reused_artifacts() {
    let root = temp_dir("perf-baseline-provenance");
    let fixture = root.join("baseline.json");
    let original: serde_json::Value =
        serde_json::from_str(include_str!("../benches/perf/baselines/release-0.9.0.json"))
            .expect("perf baseline JSON");
    fs::write(
        &fixture,
        serde_json::to_vec(&original).expect("serialize perf baseline"),
    )
    .expect("write perf baseline fixture");
    let fixture_arg = fixture.to_string_lossy().into_owned();
    let accepted = run(
        "scripts/check-perf-baseline.py",
        &[&fixture_arg, "--expected-platform", "darwin"],
    );
    assert!(accepted.status.success(), "{}", stderr(&accepted));

    for (label, pointer, replacement) in [
        (
            "stale invocation",
            "/source/provenance/invocation",
            serde_json::json!("baseline:release-0.9.0:8df9d92300000000000000000000000000000000"),
        ),
        (
            "wrong generator",
            "/source/provenance/generator",
            serde_json::json!("other-generator"),
        ),
        (
            "reused build",
            "/source/provenance/build_mode",
            serde_json::json!("reused"),
        ),
        (
            "wrong source platform",
            "/source/provenance/expected_platform",
            serde_json::json!("linux"),
        ),
        (
            "stale source binary",
            "/source/binary/version",
            serde_json::json!("rmux 0.8.0"),
        ),
        (
            "stale wrapper version",
            "/versions/rmux",
            serde_json::json!("rmux 0.8.0"),
        ),
    ] {
        let mut mutated = original.clone();
        *mutated
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("missing JSON pointer {pointer}")) = replacement;
        fs::write(
            &fixture,
            serde_json::to_vec(&mutated).expect("serialize mutated perf baseline"),
        )
        .expect("write mutated perf baseline fixture");
        let rejected = run(
            "scripts/check-perf-baseline.py",
            &[&fixture_arg, "--expected-platform", "darwin"],
        );
        assert!(
            !rejected.status.success(),
            "{label} unexpectedly passed validation"
        );
    }

    fs::remove_dir_all(root).expect("remove perf baseline fixture");
}

#[test]
fn debug_configuration_cannot_produce_or_satisfy_release_artifact_metadata() {
    for producer in [
        include_str!("../scripts/package-unix.sh"),
        include_str!("../scripts/package-debian.sh"),
        include_str!("../scripts/package-rpm.sh"),
    ] {
        assert!(
            producer.contains("[ \"$configuration\" != \"release\" ]"),
            "shell package producer must make debug release_artifact impossible"
        );
    }
    assert!(include_str!("../scripts/package-windows.ps1")
        .contains("($Configuration -eq \"release\") -and"));

    for verifier in [
        include_str!("../scripts/verify-package.sh"),
        include_str!("../scripts/verify-debian-package.sh"),
        include_str!("../scripts/verify-rpm-package.sh"),
    ] {
        assert!(verifier.contains("release artifact metadata configuration is not release"));
    }
    assert!(include_str!("../scripts/verify-package-windows.ps1")
        .contains("release artifact metadata configuration is not release"));
}

#[test]
fn packaged_artifact_metadata_never_embeds_builder_paths() {
    let unix = include_str!("../scripts/package-unix.sh");
    for expected in [
        "\"binary_path\": \"bin/rmux\"",
        "\"helper_binary_path\": \"libexec/rmux/rmux\"",
        "\"daemon_binary_path\": \"bin/rmux-daemon\"",
    ] {
        assert!(unix.contains(expected), "Unix metadata lost {expected}");
    }

    for (name, producer) in [
        ("Debian", include_str!("../scripts/package-debian.sh")),
        ("RPM", include_str!("../scripts/package-rpm.sh")),
    ] {
        for expected in [
            "\"binary_path\": \"/usr/bin/rmux\"",
            "\"helper_binary_path\": \"/usr/libexec/rmux/rmux\"",
            "\"daemon_binary_path\": \"/usr/bin/rmux-daemon\"",
        ] {
            assert!(
                producer.contains(expected),
                "{name} metadata lost {expected}"
            );
        }
    }

    let windows = include_str!("../scripts/package-windows.ps1");
    for expected in [
        "binary_path = \"rmux.exe\"",
        "helper_binary_path = \"libexec/rmux/rmux.exe\"",
        "daemon_binary_path = \"rmux-daemon.exe\"",
    ] {
        assert!(
            windows.contains(expected),
            "Windows metadata lost {expected}"
        );
    }
    assert!(!unix.contains("\"binary_path\": \"$(printf"));
    assert!(!windows.contains("binary_path = $binaryAbs"));
}

#[test]
fn linux_release_builds_pin_and_enforce_the_glibc_231_contract() {
    let requirements = include_str!("../scripts/release/linux-glibc-build-requirements.txt");
    for required in ["cargo-zigbuild==0.23.0", "ziglang==0.15.2"] {
        assert!(
            requirements.contains(required),
            "requirements lost {required}"
        );
    }
    assert_eq!(requirements.matches("--hash=sha256:").count(), 4);

    let installer = include_str!("../scripts/release/install-linux-glibc-build-tools.sh");
    for required in [
        "--no-deps",
        "--only-binary=:all:",
        "--require-hashes",
        "cargo-zigbuild 0.23.0",
        "zig_version\" = \"0.15.2",
    ] {
        assert!(installer.contains(required), "installer lost {required}");
    }

    let compatible = include_str!("../scripts/release/cargo-build-compatible.sh");
    for required in [
        "[ \"$1\" = \"build\" ]",
        "cargo zigbuild --target \"$target.$glibc_floor\"",
        "cargo build --target \"$target\"",
        "CARGO_ENCODED_RUSTFLAGS",
        "+crt-static",
    ] {
        assert!(
            compatible.contains(required),
            "build helper lost {required}"
        );
    }

    let smoke = include_str!("../scripts/smoke-linux-glibc-baseline.sh");
    for required in [
        "ubuntu:20.04@sha256:8feb4d8ca5354def3d8fce243717141ce31e2c428701f6682bd2fafe15388214",
        "--network none",
        "--read-only",
        "--cap-drop ALL",
        "--security-opt no-new-privileges",
        "chmod 0755 \"$work_dir\"",
        "glibc 2.31",
    ] {
        assert!(smoke.contains(required), "baseline smoke lost {required}");
    }

    for producer in [
        include_str!("../scripts/package-unix.sh"),
        include_str!("../scripts/package-debian.sh"),
        include_str!("../scripts/package-rpm.sh"),
    ] {
        assert!(producer.contains("release/cargo-build-compatible.sh"));
        assert!(producer.contains("RMUX_MAX_SUPPORTED_GLIBC:-2.31"));
    }

    for workflow in [
        include_str!("../.github/actions/canonical-build/action.yml"),
        include_str!("../.github/workflows/release.yml"),
    ] {
        for required in [
            "install-linux-glibc-build-tools.sh",
            "CARGO_ZIGBUILD_PYTHON_PATH=",
            "RMUX_LINUX_GLIBC_FLOOR=2.31",
            "RMUX_MAX_SUPPORTED_GLIBC=2.31",
            "smoke-linux-glibc-baseline.sh",
        ] {
            assert!(
                workflow.contains(required),
                "release workflow lost {required}"
            );
        }
    }
    assert!(
        include_str!("../.github/actions/canonical-build/action.yml")
            .contains("linux-glibc-build-tools.txt\" \"$provenance/")
    );
}

#[test]
#[cfg(unix)]
fn compatible_builder_routes_only_linux_gnu_through_the_pinned_floor() {
    let root = temp_dir("compatible-builder");
    let fake_bin = root.join("bin");
    let cargo_log = root.join("cargo.log");
    fs::create_dir(&fake_bin).expect("create fake bin");
    let fake_cargo = fake_bin.join("cargo");
    executable_fixture::write_executable(
        &fake_cargo,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$FAKE_CARGO_LOG\"\n",
        0o755,
    )
    .expect("write fake cargo");
    let fake_zigbuild = fake_bin.join("cargo-zigbuild");
    executable_fixture::write_executable(&fake_zigbuild, "#!/bin/sh\nexit 0\n", 0o755)
        .expect("write fake cargo-zigbuild");
    let path = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let helper = repo_root().join("scripts/release/cargo-build-compatible.sh");

    let linux = Command::new(&helper)
        .args([
            "--target",
            "x86_64-unknown-linux-gnu",
            "--",
            "build",
            "--locked",
            "--release",
        ])
        .env("PATH", &path)
        .env("FAKE_CARGO_LOG", &cargo_log)
        .env("RMUX_LINUX_GLIBC_FLOOR", "2.31")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .output()
        .expect("run Linux compatible build");
    assert!(linux.status.success(), "{}", stderr(&linux));
    assert_eq!(
        fs::read_to_string(&cargo_log).expect("read Linux cargo arguments"),
        "zigbuild\n--target\nx86_64-unknown-linux-gnu.2.31\n--locked\n--release\n"
    );

    let macos = Command::new(&helper)
        .args(["--target", "x86_64-apple-darwin", "--", "build", "--locked"])
        .env("PATH", &path)
        .env("FAKE_CARGO_LOG", &cargo_log)
        .env("RMUX_LINUX_GLIBC_FLOOR", "2.31")
        .output()
        .expect("run macOS compatible build");
    assert!(macos.status.success(), "{}", stderr(&macos));
    assert_eq!(
        fs::read_to_string(&cargo_log).expect("read macOS cargo arguments"),
        "build\n--target\nx86_64-apple-darwin\n--locked\n"
    );

    let bypass = Command::new(&helper)
        .args([
            "--target",
            "x86_64-unknown-linux-gnu",
            "--",
            "build",
            "--release",
        ])
        .env("PATH", &path)
        .env("RMUX_LINUX_GLIBC_FLOOR", "2.31")
        .env("RUSTFLAGS", "-C linker=/usr/bin/cc")
        .output()
        .expect("run rejected linker bypass");
    assert!(!bypass.status.success());
    assert!(stderr(&bypass).contains("override cargo-zigbuild's dynamic glibc linker contract"));

    fs::remove_dir_all(root).expect("remove compatible build fixture");
}

#[test]
fn distro_package_glibc_floor_is_derived_and_verified_for_all_binaries() {
    let unix = include_str!("../scripts/package-unix.sh");
    let deb = include_str!("../scripts/package-debian.sh");
    let rpm = include_str!("../scripts/package-rpm.sh");
    for producer in [unix, deb, rpm] {
        for required in [
            "binary_glibc_min",
            "helper_binary_glibc_min",
            "daemon_binary_glibc_min",
            "package_glibc_min",
            "max_supported_glibc",
            "glibc-symbol-floor.sh",
        ] {
            assert!(producer.contains(required), "producer lost {required}");
        }
    }
    assert!(deb.contains("Depends: libc6 (>= $package_glibc_min)"));
    assert!(rpm.contains("Requires: glibc >= $package_glibc_min"));
    assert!(unix.contains("newer than supported GLIBC_"));
    assert!(deb.contains("newer than supported GLIBC_"));
    assert!(rpm.contains("newer than supported GLIBC_"));
    assert!(include_str!("../scripts/verify-package.sh").contains("newer than supported GLIBC_"));
    assert!(
        include_str!("../scripts/verify-debian-package.sh").contains("older than imported GLIBC_")
    );
    assert!(include_str!("../scripts/verify-rpm-package.sh").contains("older than imported GLIBC_"));
}

#[test]
#[cfg(unix)]
fn glibc_floor_helper_selects_newest_imported_symbol() {
    let root = temp_dir("glibc-floor");
    let fake_readelf = root.join("readelf");
    let first = root.join("first");
    let second = root.join("second");
    fs::write(&first, b"elf").expect("write first fixture");
    fs::write(&second, b"elf").expect("write second fixture");
    executable_fixture::write_executable(
        &fake_readelf,
        "#!/bin/sh\ncase \"$2\" in *first) echo 'Name: GLIBC_2.31';; *) echo 'Name: GLIBC_2.34'; echo 'Name: GLIBC_2.17';; esac\n",
        0o755,
    )
    .expect("write fake readelf");
    let output = Command::new(repo_root().join("scripts/glibc-symbol-floor.sh"))
        .arg(&first)
        .arg(&second)
        .env("READELF", &fake_readelf)
        .current_dir(repo_root())
        .output()
        .expect("run glibc floor helper");
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), "2.34");
    fs::remove_dir_all(root).expect("remove temp directory");
}

#[test]
#[cfg(unix)]
fn glibc_floor_helper_parses_untranslated_readelf_under_a_translated_locale() {
    // binutils translates readelf labels through gettext ("Name:" becomes
    // "Nom:" under fr_FR), so the helper must read readelf in the C locale.
    let root = temp_dir("glibc-floor-locale");
    let fake_readelf = root.join("readelf");
    let binary = root.join("binary");
    fs::write(&binary, b"elf").expect("write binary fixture");
    executable_fixture::write_executable(
        &fake_readelf,
        "#!/bin/sh\nif [ \"${LC_ALL:-}\" = C ]; then label=Name; else label=Nom; fi\necho \"  0x0010:   $label: GLIBC_2.28  Flags: none  Version: 2\"\n",
        0o755,
    )
    .expect("write fake readelf");
    let output = Command::new(repo_root().join("scripts/glibc-symbol-floor.sh"))
        .arg(&binary)
        .env("READELF", &fake_readelf)
        .env("LC_ALL", "fr_FR.UTF-8")
        .env("LANG", "fr_FR.UTF-8")
        .current_dir(repo_root())
        .output()
        .expect("run glibc floor helper");
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), "2.28");
    fs::remove_dir_all(root).expect("remove temp directory");
}

#[test]
fn rss_fd_detector_uses_proc_identity_not_ps_awk_text_matching() {
    let script = include_str!("../scripts/smoke-rss-fd-drift-unix.sh");
    assert!(script.contains("/proc/$pid/exe"));
    assert!(script.contains("--__internal-daemon"));
    assert!(script.contains("process_has_exact_argument"));
    assert!(!script.contains("ps -eo pid=,args= | awk"));
}

#[test]
fn public_readmes_do_not_advertise_unmanaged_windows_installer() {
    for (path, readme) in [
        ("README.md", include_str!("../README.md")),
        (
            "docs/i18n/README.fr.md",
            include_str!("../docs/i18n/README.fr.md"),
        ),
        (
            "docs/i18n/README.ja.md",
            include_str!("../docs/i18n/README.ja.md"),
        ),
        (
            "docs/i18n/README.zh-CN.md",
            include_str!("../docs/i18n/README.zh-CN.md"),
        ),
    ] {
        assert!(
            !readme.contains("https://rmux.io/install.ps1"),
            "{path} advertises an installer whose source and deployment are external"
        );
        assert!(
            readme.contains("windows.md"),
            "{path} must link Windows setup"
        );
        for detail in [
            "job breakaway",
            "ConPTY",
            "SIXEL",
            "Ctrl+A",
            "Windows 10",
            "qualification",
        ] {
            assert!(
                !readme.contains(detail),
                "{path} must keep {detail} in the guides"
            );
        }
    }
    let windows = include_str!("../docs/windows.md");
    for required in ["rmux.exe", "rmux-daemon.exe", "libexec/rmux/rmux.exe"] {
        assert!(
            windows.contains(required),
            "Windows setup must preserve the package component {required}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn rss_fd_detector_does_not_match_foreign_process_arguments() {
    let output = Command::new(repo_root().join("scripts/smoke-rss-fd-drift-unix.sh"))
        .env("RMUX_RSS_FD_PROCESS_SCAN_SELF_TEST", "1")
        .current_dir(repo_root())
        .output()
        .expect("run RSS/FD scanner self-test");
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("process scanner self-test passed"));
}

#[test]
#[cfg(unix)]
fn rpm_repository_refuses_to_clean_unmanaged_output_directories() {
    use std::os::unix::fs::symlink;

    let root = temp_dir("rpm-repository-output-guard");
    let tools = root.join("tools");
    let input = root.join("input");
    fs::create_dir_all(&tools).expect("create fake tool directory");
    fs::create_dir_all(&input).expect("create RPM input directory");
    fs::write(input.join("rmux-0.9.0-1.x86_64.rpm"), b"rpm").expect("write fake RPM");

    let createrepo = tools.join("createrepo_c");
    executable_fixture::write_executable(
        &createrepo,
        "#!/bin/sh\nset -eu\nmkdir -p \"$1/repodata\"\nprintf metadata > \"$1/repodata/repomd.xml\"\n",
        0o755,
    )
    .expect("write fake createrepo");
    let path = format!(
        "{}:{}",
        tools.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let run = |current_dir: &Path, output: &Path| {
        Command::new(repo_root().join("scripts/generate-rpm-repository.sh"))
            .args(["--input-dir"])
            .arg(&input)
            .args(["--output-dir"])
            .arg(output)
            .env("PATH", &path)
            .current_dir(current_dir)
            .output()
            .expect("run RPM repository generator")
    };
    let assert_rejected_without_removal = |result: &Output, sentinel: &Path| {
        assert!(
            !result.status.success(),
            "unsafe output directory was accepted"
        );
        assert!(
            stderr(result).contains("--output-dir"),
            "{}",
            stderr(result)
        );
        assert_eq!(
            fs::read(sentinel).expect("read protected sentinel"),
            b"keep",
            "unsafe output validation ran after destructive cleanup"
        );
    };

    let traversal = root.join("traversal");
    fs::create_dir_all(traversal.join("child")).expect("create traversal fixture");
    let traversal_sentinel = traversal.join("keep.txt");
    fs::write(&traversal_sentinel, b"keep").expect("write traversal sentinel");
    let result = run(&root, &traversal.join("child/.."));
    assert_rejected_without_removal(&result, &traversal_sentinel);

    let relative_parent = root.join("relative-parent");
    let relative_work = relative_parent.join("work");
    fs::create_dir_all(&relative_work).expect("create relative traversal fixture");
    let relative_sentinel = relative_parent.join("keep.txt");
    fs::write(&relative_sentinel, b"keep").expect("write relative traversal sentinel");
    let result = run(&relative_work, Path::new("./.."));
    assert_rejected_without_removal(&result, &relative_sentinel);

    let symlink_target = root.join("symlink-target");
    fs::create_dir_all(&symlink_target).expect("create symlink target");
    let symlink_sentinel = symlink_target.join("keep.txt");
    fs::write(&symlink_sentinel, b"keep").expect("write symlink sentinel");
    let output_link = root.join("output-link");
    symlink(&symlink_target, &output_link).expect("create output symlink");
    let result = run(&root, &output_link);
    assert_rejected_without_removal(&result, &symlink_sentinel);

    let unmanaged = root.join("unmanaged");
    fs::create_dir_all(&unmanaged).expect("create unmanaged output directory");
    let unmanaged_sentinel = unmanaged.join("keep.txt");
    fs::write(&unmanaged_sentinel, b"keep").expect("write unmanaged sentinel");
    let result = run(&root, &unmanaged);
    assert_rejected_without_removal(&result, &unmanaged_sentinel);

    // A system RPM keyring is the shape a mistyped --output-dir most plausibly
    // lands on: /etc/pki/rpm-gpg holds nothing but RPM-GPG-KEY-* files. This
    // generator never writes those, so the directory must be refused, not wiped.
    let keyring = root.join("rpm-gpg");
    fs::create_dir_all(&keyring).expect("create keyring fixture");
    let keyring_sentinel = keyring.join("RPM-GPG-KEY-redhat-release");
    fs::write(&keyring_sentinel, b"keep").expect("write keyring sentinel");
    let result = run(&root, &keyring);
    assert_rejected_without_removal(&result, &keyring_sentinel);

    // Contents that merely look plausible are not proof of a previous run: only
    // repodata/repomd.xml, which nothing but this generator writes, unlocks the
    // cleanup.
    let bare_repodata = root.join("bare-repodata");
    fs::create_dir_all(bare_repodata.join("repodata")).expect("create bare repodata fixture");
    let bare_repodata_sentinel = bare_repodata.join("repodata/keep.txt");
    fs::write(&bare_repodata_sentinel, b"keep").expect("write bare repodata sentinel");
    let result = run(&root, &bare_repodata);
    assert_rejected_without_removal(&result, &bare_repodata_sentinel);

    // The published repository root is the parent of --output-dir: the build
    // workflow generates into "$root/output/rpm" and uploads "$root/output"
    // whole. Every entry the generator leaves behind is published verbatim, so
    // it must create nothing beside --output-dir and no private state inside it.
    let published_root = root.join("published");
    let managed = published_root.join("rpm");
    fs::create_dir_all(&published_root).expect("create published repository root");
    let first = run(&root, &managed);
    assert!(first.status.success(), "{}", stderr(&first));
    assert_eq!(
        entry_names(&published_root),
        vec![String::from("rpm")],
        "the generator must not write beside --output-dir: the published repository \
         root only admits index.html, _headers, debian/ and rpm/"
    );
    assert_eq!(
        entry_names(&managed),
        vec![
            String::from("repodata"),
            String::from("rmux-0.9.0-1.x86_64.rpm"),
            String::from("rmux.repo"),
        ],
        "the generator must leave no private state inside the published repository"
    );

    // A directory holding a previous generation stays reusable, and the stale
    // generation is removed rather than merged into the new one.
    fs::write(managed.join("rmux-0.8.0-1.x86_64.rpm"), b"stale").expect("write stale generation");
    let second = run(&root, &managed);
    assert!(second.status.success(), "{}", stderr(&second));
    assert!(
        !managed.join("rmux-0.8.0-1.x86_64.rpm").exists(),
        "a managed output directory must remain safely reusable"
    );
    assert_eq!(
        entry_names(&published_root),
        vec![String::from("rpm")],
        "regenerating must not write beside --output-dir either"
    );
    assert_eq!(
        entry_names(&managed),
        vec![
            String::from("repodata"),
            String::from("rmux-0.9.0-1.x86_64.rpm"),
            String::from("rmux.repo"),
        ],
        "regenerating must publish the new generation alone"
    );

    // Destroying and recreating the directory destroys the ownership evidence
    // with it: the cleanup guard must never be attached to the path alone.
    fs::remove_dir_all(&managed).expect("remove managed output directory");
    fs::create_dir_all(managed.join("subdir"))
        .expect("recreate output directory with foreign data");
    let foreign_sentinel = managed.join("keep.txt");
    fs::write(&foreign_sentinel, b"keep").expect("write foreign sentinel");
    let recycled = run(&root, &managed);
    assert_rejected_without_removal(&recycled, &foreign_sentinel);
    assert!(
        managed.join("subdir").is_dir(),
        "the refused cleanup must leave the whole directory intact"
    );

    fs::remove_dir_all(root).expect("remove temp directory");
}

#[cfg(unix)]
fn entry_names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("list directory")
        .map(|entry| {
            entry
                .expect("read directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
#[cfg(unix)]
fn rpm_repository_publishes_both_package_and_repodata_key_urls() {
    let root = temp_dir("rpm-repository-keys");
    let tools = root.join("tools");
    let input = root.join("input");
    let output = root.join("output");
    fs::create_dir_all(&tools).expect("create fake tool directory");
    fs::create_dir_all(&input).expect("create RPM input directory");
    fs::write(input.join("rmux-0.9.0-1.x86_64.rpm"), b"rpm").expect("write fake RPM");
    fs::write(input.join("rmux-0.8.0-1.x86_64.rpm"), b"historical-rpm")
        .expect("write retained RPM");
    fs::write(
        input.join("rmux-0.9.0-legacy.x86_64.rpm"),
        b"legacy-historical-rpm",
    )
    .expect("write legacy-named retained RPM");

    let createrepo = tools.join("createrepo_c");
    executable_fixture::write_executable(
        &createrepo,
        "#!/bin/sh\nset -eu\nmkdir -p \"$1/repodata\"\nprintf metadata > \"$1/repodata/repomd.xml\"\n",
        0o755,
    )
    .expect("write fake createrepo");
    let rpmsign = tools.join("rpmsign");
    executable_fixture::write_executable(
        &rpmsign,
        "#!/bin/sh\nset -eu\nlast=\nfor arg in \"$@\"; do last=$arg; done\nprintf '%s\\n' \"${last##*/}\" >> \"$RPM_SIGN_LOG\"\nprintf '%s' signed >> \"$last\"\n",
        0o755,
    )
    .expect("write fake rpmsign");
    let rpm = tools.join("rpm");
    executable_fixture::write_executable(
        &rpm,
        "#!/bin/sh\nset -eu\nlast=\nfor arg in \"$@\"; do last=$arg; done\ncase \"${last##*/}\" in\n  rmux-0.9.0-legacy.*) printf 'rmux\\t0.8.0' ;;\n  rmux-0.9.0-*) printf 'rmux\\t0.9.0' ;;\n  rmux-0.8.0-*) printf 'rmux\\t0.8.0' ;;\n  *) exit 92 ;;\nesac\n",
        0o755,
    )
    .expect("write fake rpm query");
    let gpg = tools.join("gpg");
    executable_fixture::write_executable(
        &gpg,
        "#!/bin/sh\nset -eu\ncase \" $* \" in\n  *\" --with-colons --fingerprint \"*)\n    last=\n    for arg in \"$@\"; do last=$arg; done\n    case $last in package-key) fpr=PACKAGEFINGERPRINT ;; repository-key) fpr=REPOSITORYFINGERPRINT ;; *) exit 1 ;; esac\n    printf 'fpr:::::::::%s:\\n' \"$fpr\"\n    exit 0\n    ;;\nesac\nout=\nwhile [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = --output ]; then out=$2; shift 2; else shift; fi\ndone\n[ -n \"$out\" ]\nprintf signature > \"$out\"\n",
        0o755,
    )
    .expect("write fake gpg");

    let path = format!(
        "{}:{}",
        tools.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let result = Command::new(repo_root().join("scripts/generate-rpm-repository.sh"))
        .args(["--input-dir"])
        .arg(&input)
        .args(["--output-dir"])
        .arg(&output)
        .args([
            "--baseurl",
            "https://packages.example/rpm",
            "--gpg-key-url",
            "https://packages.example/rpm/package.asc",
            "--repo-gpg-key-url",
            "https://packages.example/rpm/repodata.asc",
            "--rpm-signing-key",
            "package-key",
            "--rpm-signing-version",
            "0.9.0",
            "--repo-signing-key",
            "repository-key",
        ])
        .env("RPM_SIGN_LOG", root.join("rpm-sign.log"))
        .env("PATH", &path)
        .current_dir(repo_root())
        .output()
        .expect("run RPM repository generator");
    assert!(result.status.success(), "{}", stderr(&result));
    let config = fs::read_to_string(output.join("rmux.repo")).expect("read generated repo file");
    assert!(config.contains(
        "gpgkey=https://packages.example/rpm/package.asc https://packages.example/rpm/repodata.asc"
    ));
    assert!(config.contains("gpgcheck=1"));
    assert!(config.contains("repo_gpgcheck=1"));
    assert_eq!(
        fs::read(output.join("rmux-0.8.0-1.x86_64.rpm")).expect("read retained RPM"),
        b"historical-rpm",
        "a retained package served from an immutable URL must stay byte-identical"
    );
    assert_eq!(
        fs::read(output.join("rmux-0.9.0-legacy.x86_64.rpm"))
            .expect("read legacy-named retained RPM"),
        b"legacy-historical-rpm",
        "signing selection must use authenticated RPM metadata, not a legacy filename"
    );
    assert_eq!(
        fs::read(output.join("rmux-0.9.0-1.x86_64.rpm")).expect("read current RPM"),
        b"rpmsigned"
    );
    assert_eq!(
        fs::read_to_string(root.join("rpm-sign.log")).expect("read RPM signing log"),
        "rmux-0.9.0-1.x86_64.rpm\n"
    );

    let rejected_output = root.join("rejected-output");
    let rejected = Command::new(repo_root().join("scripts/generate-rpm-repository.sh"))
        .args(["--input-dir"])
        .arg(&input)
        .args(["--output-dir"])
        .arg(&rejected_output)
        .args([
            "--rpm-signing-key",
            "package-key",
            "--rpm-signing-version",
            "0.9.1",
        ])
        .env("RPM_SIGN_LOG", root.join("rejected-rpm-sign.log"))
        .env("PATH", &path)
        .current_dir(repo_root())
        .output()
        .expect("run RPM repository generator without a current package");
    assert!(!rejected.status.success());
    assert!(stderr(&rejected).contains("no RPM metadata matched current version 0.9.1"));
    assert!(!root.join("rejected-rpm-sign.log").exists());
    fs::remove_dir_all(root).expect("remove temp directory");
}

#[test]
#[cfg(unix)]
fn rpm_repository_rejects_reusing_the_package_signing_key() {
    let root = temp_dir("rpm-repo-same-key");
    let input = root.join("input");
    let output = root.join("output");
    fs::create_dir_all(&input).expect("create RPM input directory");
    fs::write(input.join("rmux-0.9.0-1.x86_64.rpm"), b"rpm").expect("write fake RPM");

    let result = Command::new(repo_root().join("scripts/generate-rpm-repository.sh"))
        .args(["--input-dir"])
        .arg(&input)
        .args(["--output-dir"])
        .arg(&output)
        .args([
            "--rpm-signing-key",
            "same-key",
            "--repo-signing-key",
            "same-key",
        ])
        .current_dir(repo_root())
        .output()
        .expect("run RPM repository generator");
    assert!(!result.status.success());
    assert!(stderr(&result).contains("signing keys must be distinct"));
    fs::remove_dir_all(root).expect("remove temp directory");
}

#[test]
#[cfg(unix)]
fn linux_repository_history_is_authenticated_before_retention() {
    let root = temp_dir("linux-package-history");
    let tools = root.join("tools");
    let repository = root.join("repository");
    let release_assets = root.join("release-assets");
    let staging = root.join("staging");
    let apt_suite = repository.join("debian/dists/stable");
    let apt_index = apt_suite.join("main/binary-amd64/Packages");
    let apt_pool = repository.join("debian/pool/main/r/rmux");
    let rpm_repository = repository.join("rpm");
    for directory in [
        &tools,
        &release_assets,
        &staging,
        &apt_pool,
        &rpm_repository,
    ] {
        fs::create_dir_all(directory).expect("create package-history fixture directory");
    }
    fs::create_dir_all(apt_index.parent().expect("APT index parent"))
        .expect("create APT index directory");

    let older_apt_package = apt_pool.join("rmux_0.7.0_amd64.deb");
    fs::write(&older_apt_package, b"deb-070").expect("write older Debian package");
    let apt_package = apt_pool.join("rmux_0.8.0_amd64.deb");
    fs::write(&apt_package, b"deb-080").expect("write predecessor Debian package");
    let packages = concat!(
        "Package: rmux\n",
        "Version: 0.7.0\n",
        "Architecture: amd64\n",
        "Filename: pool/main/r/rmux/rmux_0.7.0_amd64.deb\n",
        "Size: 7\n",
        "SHA256: 755414877800f72c0580c901cfcc5d38ea19b1ba2c8997f3164e46cec0a169f7\n",
        "\n",
        "Package: rmux\n",
        "Version: 0.8.0\n",
        "Architecture: amd64\n",
        "Filename: pool/main/r/rmux/rmux_0.8.0_amd64.deb\n",
        "Size: 7\n",
        "SHA256: 76366e852f2efac474a52363e451aadaed5d6cbece8ab61a67f184e670f3e93d\n",
        "\n"
    );
    fs::write(&apt_index, packages).expect("write signed APT index fixture");
    fs::write(
        apt_suite.join("Release"),
        concat!(
            "Origin: RMUX\n",
            "SHA256:\n",
            " 6764250dd5a01cfff3e7c7a022831339f4b3b736141ef9d56ef166ba5f123d9b 358 main/binary-amd64/Packages\n"
        ),
    )
    .expect("write APT Release fixture");
    fs::write(apt_suite.join("Release.gpg"), b"signature").expect("write APT signature fixture");
    fs::write(
        rpm_repository.join("rmux-0.7.0-1.x86_64.rpm"),
        b"older-signed-rpm",
    )
    .expect("write older RPM fixture");
    let predecessor_rpm = rpm_repository.join("rmux-0.8.0-1.x86_64.rpm");
    fs::write(&predecessor_rpm, b"signature:current-rpm").expect("write retained RPM fixture");
    let outside_matrix_rpm = rpm_repository.join("rmux-0.8.0-1.i686.rpm");
    fs::write(&outside_matrix_rpm, b"signed-rpm-other-architecture")
        .expect("write RPM fixture for an architecture outside the release matrix");
    fs::write(release_assets.join("rmux_0.9.0_amd64.deb"), b"current-deb")
        .expect("write current Debian package");
    fs::write(
        release_assets.join("rmux-0.9.0-1.x86_64.rpm"),
        b"current-rpm",
    )
    .expect("write current RPM package");
    for current in ["rmux_0.9.0_amd64.deb", "rmux-0.9.0-1.x86_64.rpm"] {
        fs::copy(release_assets.join(current), staging.join(current))
            .expect("stage current release package");
    }

    let apt_fingerprint = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let rpm_fingerprint = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
    let alternate_rpm_fingerprint = "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC";
    let rpm_subkey_fingerprint = "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD";
    let gpg = tools.join("gpg");
    executable_fixture::write_executable(
        &gpg,
        format!(
            "#!/bin/sh\nset -eu\ncase \" $* \" in\n  *\" --with-colons --fingerprint apt-key \"*)\n    printf 'pub:::::::::\\nfpr:::::::::{apt_fingerprint}:\\n'\n    ;;\n  *\" --with-colons --fingerprint rpm-key \"*)\n    printf 'pub:::::::::\\nfpr:::::::::{rpm_fingerprint}:\\nsub:::::::::\\nfpr:::::::::{rpm_subkey_fingerprint}:\\n'\n    if [ \"${{FAKE_AMBIGUOUS_RPM_SELECTOR:-0}}\" = 1 ]; then\n      printf 'pub:::::::::\\nfpr:::::::::{alternate_rpm_fingerprint}:\\n'\n    fi\n    ;;\n  *\" --status-fd 1 --verify \"*)\n    printf '[GNUPG:] VALIDSIG {apt_fingerprint} 2026 0 0 0 0 0 0 0 {apt_fingerprint}\\n'\n    ;;\n  *\" --armor --export {rpm_fingerprint} \"*) printf '%s\\n' 'PUBLIC KEY' ;;\n  *) exit 91 ;;\nesac\n"
        ),
        0o755,
    )
    .expect("write fake gpg");
    let rpmkeys = tools.join("rpmkeys");
    executable_fixture::write_executable(
        &rpmkeys,
        "#!/bin/sh\nset -eu\ncase \" $* \" in\n  *\" --import \"*) exit 0 ;;\n  *\" --checksig \"*)\n    if [ \"${FAKE_RPM_DIGEST_ONLY:-0}\" = 1 ]; then\n      printf '%s\\n' 'package.rpm: digests OK'\n    else\n      printf '%s\\n' 'package.rpm: digests signatures OK'\n    fi\n    exit 0\n    ;;\n  *) exit 92 ;;\nesac\n",
        0o755,
    )
    .expect("write fake rpmkeys");
    let rpm = tools.join("rpm");
    executable_fixture::write_executable(
        &rpm,
        "#!/bin/sh\nset -eu\n[ \"$1\" = -qp ]\nfor package do :; done\ncase \" $* \" in *0.7.0*) version=0.7.0 ;; *0.8.0*) version=0.8.0 ;; *) exit 93 ;; esac\ncase \" $* \" in *i686*) architecture=i686 ;; *) architecture=x86_64 ;; esac\ncase \" $* \" in\n  *SHA256HEADER*)\n    normalized=$(sed 's/^signature://' \"$package\")\n    digest=$(printf '%s' \"$normalized\" | python3 -c 'import hashlib, sys; print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest())')\n    printf 'rmux\\n%s\\n1\\n%s\\n%s\\n%s\\n' \"$version\" \"$architecture\" \"$digest\" \"$digest\"\n    ;;\n  *) printf 'rmux\\n%s\\n%s\\n' \"$version\" \"$architecture\" ;;\nesac\n",
        0o755,
    )
    .expect("write fake rpm");

    // The supported macOS release PATH can omit sha256sum. Reproduce that
    // dependency boundary even on hosts that provide a checksum executable.
    let unavailable_checksum = tools.join("sha256sum");
    executable_fixture::write_executable(&unavailable_checksum, "#!/bin/sh\nexit 127\n", 0o755)
        .expect("write unavailable checksum fixture");

    let path = format!(
        "{}:{}",
        tools.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let run_retention = |current_version: &str,
                         apt_architecture: &str,
                         rpm_architecture: &str,
                         digest_only: bool,
                         ambiguous_rpm_selector: bool| {
        Command::new(repo_root().join("scripts/retain-linux-package-history.py"))
            .args(["--repository-dir"])
            .arg(&repository)
            .args(["--staging-dir"])
            .arg(&staging)
            .args([
                "--apt-signing-key",
                "apt-key",
                "--rpm-signing-key",
                "rpm-key",
                "--current-version",
                current_version,
                "--apt-architecture",
                apt_architecture,
                "--rpm-architecture",
                rpm_architecture,
            ])
            .env("FAKE_RPM_DIGEST_ONLY", if digest_only { "1" } else { "0" })
            .env(
                "FAKE_AMBIGUOUS_RPM_SELECTOR",
                if ambiguous_rpm_selector { "1" } else { "0" },
            )
            .env("PATH", &path)
            .current_dir(repo_root())
            .output()
            .expect("run package-history retention")
    };

    let accepted = run_retention("0.9.0", "amd64", "x86_64", false, false);
    assert!(accepted.status.success(), "{}", stderr(&accepted));
    for retained in [
        "rmux_0.8.0_amd64.deb",
        "rmux-0.8.0-1.x86_64.rpm",
        "rmux_0.9.0_amd64.deb",
        "rmux-0.9.0-1.x86_64.rpm",
    ] {
        assert!(staging.join(retained).is_file(), "missing {retained}");
    }
    for pruned in [
        "rmux_0.7.0_amd64.deb",
        "rmux-0.7.0-1.x86_64.rpm",
        "rmux-0.8.0-1.i686.rpm",
    ] {
        assert!(
            !staging.join(pruned).exists(),
            "N-2 package was retained: {pruned}"
        );
    }
    assert_eq!(
        fs::read(release_assets.join("rmux_0.9.0_amd64.deb"))
            .expect("read current Debian release asset"),
        b"current-deb"
    );
    assert_eq!(
        fs::read(release_assets.join("rmux-0.9.0-1.x86_64.rpm"))
            .expect("read current RPM release asset"),
        b"current-rpm"
    );
    assert_eq!(
        fs::read_dir(&release_assets)
            .expect("read release assets")
            .count(),
        2,
        "retention must not add N-1 to canonical release assets"
    );

    let rejected_rc = run_retention("0.9.0-rc.1", "amd64", "x86_64", false, false);
    assert!(!rejected_rc.status.success());
    assert!(stderr(&rejected_rc).contains("stable MAJOR.MINOR.PATCH"));

    let rejected_missing_arch = run_retention("0.9.0", "arm64", "x86_64", false, false);
    assert!(!rejected_missing_arch.status.success());
    assert!(stderr(&rejected_missing_arch).contains("lacks architecture(s): arm64"));

    let rejected_digest_only = run_retention("0.9.0", "amd64", "x86_64", true, false);
    assert!(!rejected_digest_only.status.success());
    assert!(stderr(&rejected_digest_only).contains("not authenticated by the configured key"));

    let rejected_ambiguous_selector = run_retention("0.9.0", "amd64", "x86_64", false, true);
    assert!(!rejected_ambiguous_selector.status.success());
    assert!(stderr(&rejected_ambiguous_selector)
        .contains("RPM signing key selector must resolve to exactly one primary key"));

    fs::write(staging.join("rmux_0.8.0_amd64.deb"), b"different")
        .expect("replace retained package with divergent bytes");
    let rejected_collision = run_retention("0.9.0", "amd64", "x86_64", false, false);
    assert!(!rejected_collision.status.success());
    assert!(stderr(&rejected_collision).contains("collides with different release asset"));
    fs::copy(&apt_package, staging.join("rmux_0.8.0_amd64.deb"))
        .expect("restore retained package in staging");

    fs::remove_file(&predecessor_rpm).expect("remove RPM predecessor");
    fs::remove_file(&outside_matrix_rpm).expect("remove outside-matrix RPM predecessor");
    let rejected_divergence = run_retention("0.9.0", "amd64", "x86_64", false, false);
    assert!(!rejected_divergence.status.success());
    assert!(stderr(&rejected_divergence).contains("disagree on the latest stable predecessor"));
    fs::write(&predecessor_rpm, b"signature:current-rpm").expect("restore RPM predecessor");
    fs::write(&outside_matrix_rpm, b"signed-rpm-other-architecture")
        .expect("restore outside-matrix RPM predecessor");

    let rejected_downgrade = run_retention("0.7.0", "amd64", "x86_64", false, false);
    assert!(!rejected_downgrade.status.success());
    assert!(stderr(&rejected_downgrade).contains("refusing to replace newer APT release"));

    let rejected_republication = run_retention("0.8.0", "amd64", "x86_64", false, false);
    assert!(!rejected_republication.status.success());
    assert!(stderr(&rejected_republication)
        .contains("published APT repository already contains current release 0.8.0"));

    let recovery_staging = root.join("recovery-staging");
    fs::create_dir(&recovery_staging).expect("create exact republication staging");
    fs::copy(&apt_package, recovery_staging.join("rmux_0.8.0_amd64.deb"))
        .expect("stage exact published Debian package");
    fs::write(
        recovery_staging.join("rmux-0.8.0-1.x86_64.rpm"),
        b"current-rpm",
    )
    .expect("stage unsigned RPM package with exact signed payload");
    let run_exact_republication = || {
        Command::new(repo_root().join("scripts/retain-linux-package-history.py"))
            .args(["--repository-dir"])
            .arg(&repository)
            .args(["--staging-dir"])
            .arg(&recovery_staging)
            .args([
                "--apt-signing-key",
                "apt-key",
                "--rpm-signing-key",
                "rpm-key",
                "--current-version",
                "0.8.0",
                "--apt-architecture",
                "amd64",
                "--rpm-architecture",
                "x86_64",
                "--allow-current-version-exact",
            ])
            .env("FAKE_RPM_DIGEST_ONLY", "0")
            .env("FAKE_AMBIGUOUS_RPM_SELECTOR", "0")
            .env("PATH", &path)
            .current_dir(repo_root())
            .output()
            .expect("run exact package-history republication check")
    };
    let accepted_exact_republication = run_exact_republication();
    assert!(
        accepted_exact_republication.status.success(),
        "{}",
        stderr(&accepted_exact_republication)
    );
    assert!(
        String::from_utf8_lossy(&accepted_exact_republication.stdout)
            .contains("current_version_already_published=true")
    );

    fs::write(
        recovery_staging.join("rmux-0.8.0-1.x86_64.rpm"),
        b"divergent-current-rpm",
    )
    .expect("tamper staged current RPM package");
    let rejected_divergent_republication = run_exact_republication();
    assert!(!rejected_divergent_republication.status.success());
    assert!(stderr(&rejected_divergent_republication)
        .contains("incoming RPM package differs from published current release"));

    fs::remove_file(staging.join("rmux_0.8.0_amd64.deb"))
        .expect("remove accepted retained package");
    fs::write(&apt_package, b"tampered").expect("tamper retained Debian package");
    let rejected = run_retention("0.9.0", "amd64", "x86_64", false, false);
    assert!(!rejected.status.success());
    assert!(stderr(&rejected).contains("signed index checksum"));
    assert!(!staging.join("rmux_0.8.0_amd64.deb").exists());

    fs::remove_dir_all(root).expect("remove package-history fixture");
}

#[test]
#[cfg(unix)]
fn package_repository_base_guard_rejects_a_stale_snapshot() {
    let root = temp_dir("package-repository-base");
    let repository = root.join("repository");
    fs::create_dir_all(&repository).expect("create package repository fixture");

    let git = |arguments: &[&str]| {
        Command::new("git")
            .args(arguments)
            .current_dir(&repository)
            .output()
            .expect("run git for package repository fixture")
    };
    for arguments in [
        &["init", "-q"][..],
        &["config", "user.name", "RMUX Release Test"][..],
        &["config", "user.email", "release-test@example.invalid"][..],
    ] {
        let result = git(arguments);
        assert!(result.status.success(), "{}", stderr(&result));
    }

    fs::write(repository.join("state"), b"first").expect("write first repository state");
    for arguments in [&["add", "state"][..], &["commit", "-q", "-m", "first"][..]] {
        let result = git(arguments);
        assert!(result.status.success(), "{}", stderr(&result));
    }
    let first_head = stdout(&git(&["rev-parse", "HEAD"])).trim().to_owned();

    fs::write(repository.join("state"), b"second").expect("write advanced repository state");
    let result = git(&["commit", "-q", "-am", "second"]);
    assert!(result.status.success(), "{}", stderr(&result));
    let second_head = stdout(&git(&["rev-parse", "HEAD"])).trim().to_owned();
    assert_ne!(first_head, second_head);

    let repository_arg = repository.to_string_lossy().into_owned();
    let rejected = run(
        "scripts/verify-package-repository-base.sh",
        &[&repository_arg, &first_head],
    );
    assert!(!rejected.status.success());
    assert!(stderr(&rejected).contains("advanced after release preparation"));
    assert_eq!(
        stdout(&git(&["rev-parse", "HEAD"])).trim(),
        second_head,
        "a failed compare-and-swap guard must not mutate the repository"
    );
    assert_eq!(
        fs::read(repository.join("state")).expect("read advanced repository state"),
        b"second"
    );

    let accepted = run(
        "scripts/verify-package-repository-base.sh",
        &[&repository_arg, &second_head],
    );
    assert!(accepted.status.success(), "{}", stderr(&accepted));

    fs::remove_dir_all(root).expect("remove package repository fixture");
}
