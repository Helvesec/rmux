const VERIFIER: &str = include_str!("../scripts/verify-package-windows.ps1");
const NEXTEST_SMOKE: &str = include_str!("../scripts/run-nextest-package-smoke.ps1");
const CI: &str = include_str!("../.github/workflows/ci.yml");
const CANONICAL_SMOKE: &str = include_str!("../.github/actions/canonical-smoke/action.yml");

fn function_body<'a>(source: &'a str, name: &str, next_name: &str) -> &'a str {
    source
        .split(&format!("function {name}"))
        .nth(1)
        .unwrap_or_else(|| panic!("missing PowerShell function {name}"))
        .split(&format!("function {next_name}"))
        .next()
        .unwrap_or_else(|| panic!("unbounded PowerShell function {name}"))
}

#[test]
fn package_verifier_tolerates_process_exit_during_cleanup() {
    #[cfg(windows)]
    {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let powershell =
            std::path::PathBuf::from(std::env::var_os("SystemRoot").expect("Windows system root"))
                .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let output = std::process::Command::new(powershell)
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(root.join("tests/windows_package_cleanup_spec.ps1"))
            .arg(root.join("scripts/verify-package-windows.ps1"))
            .output()
            .expect("run native package cleanup regression");
        assert!(
            output.status.success(),
            "native package cleanup failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let stop = function_body(VERIFIER, "Stop-ProcessIfRunning", "Remove-PackageDaemon");
    assert!(stop.contains("$Process.HasExited"));
    assert!(stop.contains("$Process.Kill()"));
    assert!(stop.contains("catch [System.InvalidOperationException]"));
    assert!(stop.contains("catch [System.InvalidOperationException] {\n        return\n    }"));
    assert_eq!(
        VERIFIER.matches(".Kill()").count(),
        1,
        "all verifier cleanup paths must use the race-safe helper"
    );
    for caller in [
        "Stop-ProcessIfRunning $Daemon.Process",
        "Stop-ProcessIfRunning $process",
        "Stop-ProcessIfRunning $concurrentInstaller",
        "Stop-ProcessIfRunning $killer",
    ] {
        assert!(
            VERIFIER.contains(caller),
            "Windows package cleanup lost {caller}"
        );
    }

    let start = function_body(VERIFIER, "Start-PackageDaemon", "Stop-PackageDaemon");
    let process_start = start
        .find("$process = Start-Process")
        .expect("package daemon process start");
    let handle = start
        .find("[void]$process.Handle")
        .expect("live package daemon handle capture");
    let wait = start
        .find("$readyEvent.WaitOne")
        .expect("package daemon ready wait");
    assert!(
        process_start < handle && handle < wait,
        "Windows PowerShell 5.1 needs a live process handle before waiting"
    );
}

#[test]
fn archived_package_smokes_list_exactly_one_test_before_running() {
    for required in [
        "\"nextest\", \"list\"",
        "\"--archive-file\", $archiveFull",
        "kind(test) & package(=$Package) & binary(=$TestTarget) & test(=$TestName)",
        "\"--filterset\", $filterExpression",
        "\"--message-format\", \"oneline\"",
        "\"--\", $TestName, \"--exact\"",
        "$selected.Count -ne 1",
        "$expected = \"$Package::$TestTarget $TestName\"",
        "[System.StringComparison]::Ordinal",
        "\"nextest\", \"run\"",
        "\"--extract-to\", $extractRoot",
        "\"--workspace-remap\", $workspaceFull",
        "\"--retries\", \"0\"",
        "\"--flaky-result\", \"fail\"",
    ] {
        assert!(
            NEXTEST_SMOKE.contains(required),
            "archived package smoke lost {required:?}"
        );
    }

    assert_eq!(
        NEXTEST_SMOKE
            .matches("\"--archive-file\", $archiveFull")
            .count(),
        2,
        "list and run must consume the same archive"
    );
    assert!(!NEXTEST_SMOKE.contains("\"nextest\", \"archive\""));
    assert!(!NEXTEST_SMOKE.contains("\"test\", \"--locked\""));
}

#[test]
fn archived_package_smoke_owns_only_its_unique_extraction_root() {
    let create = NEXTEST_SMOKE
        .find("rmux-nextest-package-smoke-$PID-")
        .expect("unique package smoke temporary root");
    let cleanup = NEXTEST_SMOKE
        .rfind("Remove-Item -LiteralPath $temporaryRoot -Recurse -Force")
        .expect("package smoke cleanup");

    assert!(create < cleanup);
    assert!(NEXTEST_SMOKE.contains("Test-Path -LiteralPath $archiveFull -PathType Leaf"));
    assert!(NEXTEST_SMOKE.contains("Test-Path -LiteralPath $workspaceFull -PathType Container"));
    assert!(
        !NEXTEST_SMOKE.contains("Remove-Item -LiteralPath $Archive"),
        "a caller-owned archive must never be removed"
    );
}

#[test]
fn package_verifier_preserves_cargo_fallback_and_zip_binary_environment() {
    assert!(VERIFIER.contains("[string]$NextestArchive = \"\""));

    let sdk = function_body(VERIFIER, "InvokeSdkWindowsSmoke", "InvokeMouseBorderSmoke");
    for required in [
        "$env:RMUX_SDK_WINDOWS_SMOKE_RMUX_BIN = [System.IO.Path]::GetFullPath($Binary)",
        "$env:RMUX_SDK_WINDOWS_SMOKE_PIPE = $pipePath",
        "if ([string]::IsNullOrWhiteSpace($NextestArchive))",
        "Assert-CargoFilter 1",
        "& cargo @(",
        "run-nextest-package-smoke.ps1",
        "-Package \"rmux-sdk\"",
        "-TestTarget \"smoke_v1_windows\"",
        "$nextestSdkTest = \"windows::$sdkTest\"",
        "-TestName $nextestSdkTest",
    ] {
        assert!(
            sdk.contains(required),
            "SDK package smoke lost {required:?}"
        );
    }

    let mouse = function_body(VERIFIER, "InvokeMouseBorderSmoke", "InvokeCtrlMatrixSmoke");
    for required in [
        "$env:RMUX_MOUSE_BORDER_RMUX_BIN = [System.IO.Path]::GetFullPath($Binary)",
        "$env:RMUX_MOUSE_BORDER_RMUX_DAEMON_BIN = [System.IO.Path]::GetFullPath($DaemonBinary)",
        "if ([string]::IsNullOrWhiteSpace($NextestArchive))",
        "assert-cargo-filter-nonempty.ps1",
        "& cargo @(",
        "run-nextest-package-smoke.ps1",
        "-Package \"rmux\"",
        "-TestTarget \"windows_mouse_border_resize\"",
        "\"--exact\"",
        "\"--test-threads=1\"",
    ] {
        assert!(
            mouse.contains(required),
            "mouse package smoke lost {required:?}"
        );
    }
}

#[test]
fn choose_tree_uses_the_installed_release_cli_and_the_archived_driver() {
    let (_, smoke) = VERIFIER
        .split_once("if ($RunMouseBorderSmoke) {")
        .expect("mouse smoke gate");
    let (mut smoke, _) = smoke.split_once("\n    }").expect("end of mouse smoke");
    for step in [
        "InvokeMouseBorderSmoke $binary $daemonBinary $NextestArchive",
        "if ($RequireReleaseArtifact -and -not [string]::IsNullOrWhiteSpace($NextestArchive))",
        "$installDir = Join-Path $tmpRoot \"choose-tree/bin\"",
        "Join-Path $packageRoot \"install.ps1\") -InstallDir $installDir",
        "if ($LASTEXITCODE -ne 0) { Fail",
        "$previous = $env:RMUX_PROMPT_OVERLAY_RMUX_BIN",
        "try {",
        "$env:RMUX_PROMPT_OVERLAY_RMUX_BIN = Join-Path $installDir \"rmux.exe\"",
        "run-nextest-package-smoke.ps1",
        "-Archive $NextestArchive -Package rmux -TestTarget windows_prompt_overlay_chain",
        "-TestName command_prompt_can_chain_choose_tree_through_windows_attach",
        "} finally {",
        "$env:RMUX_PROMPT_OVERLAY_RMUX_BIN = $previous",
    ] {
        (_, smoke) = smoke
            .split_once(step)
            .unwrap_or_else(|| panic!("missing or misplaced installed choose-tree step: {step}"));
    }
}

#[test]
fn release_package_metadata_is_bound_to_the_expected_commit() {
    let release_gate = VERIFIER
        .split("if ($RequireReleaseArtifact)")
        .nth(1)
        .expect("release artifact metadata gate")
        .split("$packagedBinaryHash = Sha256File $binary")
        .next()
        .expect("bounded release artifact metadata gate");

    for required in [
        "if (-not [string]::IsNullOrWhiteSpace($ExpectedGitSha))",
        "'^[0-9a-f]{40}$'",
        "$metadata.PSObject.Properties.Name -contains \"git_commit\"",
        "[string]$metadata.git_commit",
        "[System.StringComparison]::Ordinal",
        "release artifact metadata git_commit does not match expected Git SHA",
    ] {
        assert!(
            release_gate.contains(required),
            "release metadata binding lost {required:?}"
        );
    }
}

#[test]
fn windows_nextest_downloads_tolerate_only_offline_revocation_services() {
    assert_eq!(
        CI.matches("Tolerate unavailable Windows revocation servers")
            .count(),
        3
    );
    assert_eq!(
        CANONICAL_SMOKE
            .matches("Tolerate unavailable Windows revocation servers")
            .count(),
        1
    );

    for source in [CI, CANONICAL_SMOKE] {
        assert!(source.contains("\"ssl-revoke-best-effort\""));
        assert!(source.contains("\"CURL_HOME=$curlHome\""));
        assert!(
            !source.contains("ssl-no-revoke"),
            "known certificate revocations must remain enforced"
        );
    }
}
