"""The shipped release policy must cover every tracked script, and only those it lists."""
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
CONTRACT = ROOT / ".github/release/candidate-contract.json"
PARSER_ENVIRONMENT_TEST = "scripts/source-inventory/test_parser_environment.py"
THIS_TEST = "scripts/test_release_policy_coverage.py"
REQUIRED_DEPENDENCIES = (
    "scripts/bench/session_v2.py",
    "scripts/installed_wire_endpoint.py",
    "scripts/source_inventory_replay.py",
    "scripts/test_candidate_windows_final_sink.py",
    "scripts/test_package_signing.py",
    PARSER_ENVIRONMENT_TEST,
    THIS_TEST,
    "scripts/test-windows-candidate-context.ps1",
    "scripts/qualification_tests.py",
    "scripts/test_qualification_tests.py",
    "scripts/source-inventory/population-additions.jsonl",
    "scripts/source-inventory/proof-epochs-d570.json",
    "scripts/source-inventory/public-epoch-declarations.json",
    "scripts/source-inventory/public-source-view.json",
    "scripts/source-inventory/public_epoch.py",
    "scripts/source-inventory/test_public_source_view.py",
    "scripts/source-inventory/relocation-proofs/pass263.json",
    "scripts/source-inventory/relocation-proofs/pass264.json",
    "scripts/source-inventory/relocation-proofs/review263.txt",
    "scripts/source-inventory/relocation-proofs/review264.txt",
    "scripts/source-inventory/relocation-revisions.json",
    "scripts/source-inventory/relocation_chain.py",
    "scripts/source-inventory/test_d570_epochs.py",
    "scripts/source-inventory/test_descendant_transport.py",
    "scripts/source-inventory/test_relocation_transport.py",
    "scripts/test_bench_collect.py",
    "scripts/bench/publication.py",
    "scripts/bench/test_publication.py",
    "scripts/test_cleanup_identity.py",
    "scripts/test_public_clone.py",
    "scripts/test_public_clone_population.py",
)
LS_FILES = ["git", "ls-files", "-z"]


def load_validator():
    sys.path.insert(0, str(ROOT / "scripts/release"))
    spec = importlib.util.spec_from_file_location(
        "validate_contracts", ROOT / "scripts/release/validate-contracts.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ReleasePolicyCoverage(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.validator = load_validator()

    def policy_paths(self):
        return json.loads(CONTRACT.read_text(encoding="utf-8"))["policy_paths"]

    def test_shipped_policy_covers_every_workflow_reachable_file(self):
        self.validator.validate_candidate()

    def ci_job(self, name):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        match = re.search(r"^  " + name + r":\n(.*?)(?=^  [\w-]+:|\Z)",
                          workflow, re.M | re.S)
        self.assertIsNotNone(match, f"missing CI job {name}")
        return match.group(1)

    def test_source_gate_runner_matches_the_release_verifier_contract(self):
        contract = json.loads(CONTRACT.read_text(encoding="utf-8"))
        job = self.ci_job("linux-source-gates")
        label = re.search(r"^    runs-on: (.+)$", job, re.M).group(1)
        name = re.search(r"^    name: (.+)$", job, re.M).group(1)
        self.assertIn(name, contract["runner_policy"]["jobs_by_label"][label])
        spec = importlib.util.spec_from_file_location(
            "verify_fast_run", ROOT / "scripts/release/verify-fast-run.py")
        verifier = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(verifier)
        _, labels, _ = verifier.contracted_runner_labels(contract, {name})
        self.assertEqual(labels[name], label)

    def test_windows_candidate_source_is_required_outside_candidate_delta(self):
        contract = self.validator.load(CONTRACT)
        job = "Windows candidate source tests"
        self.assertIn(job, contract["runner_policy"]["jobs_by_label"]["windows-latest"])
        self.assertIn(job, contract["fast_run"]["success_jobs"])
        self.assertIn(job, contract["qualification_run"]["success_jobs"])
        self.assertIn(job, contract["candidate_run"]["skipped_jobs"])

    def test_windows_server_lib_has_fast_source_coverage(self):
        self.validator.validate_windows_coverage()
        coverage = self.validator.load(CONTRACT.with_name("windows-coverage-contract.json"))
        server = next(row for row in coverage["steps"] if row["name"] == "server lib tests")
        self.assertEqual(server["proof"], "fast_exact")
        self.assertIn("Windows workspace test archive and 18 slices", server["evidence"])
        self.assertIn("Windows candidate identity and final-sink tests", server["evidence"])
        self.assertIn("Windows candidate source tests", server["evidence"])

    def test_windows_archive_exclusions_have_active_candidate_build_commands(self):
        build = self.ci_job("windows-candidate-source")
        self.assertIn("name: Windows candidate source tests", build)
        self.assertNotIn("needs:", build)
        self.assertNotIn("continue-on-error:", build)
        self.assertIn("runs-on: windows-latest", build)
        step = build.split("      - name: Windows candidate identity and final-sink tests\n", 1)[1]
        step = step.split("      - name:", 1)[0]
        self.assertNotRegex(step, r"(?m)^\s+if:")
        self.assertIn('RMUX_ALLOW_INTERNAL_DAEMON_IN_CALLER_JOB: "1"', step)
        self.assertIn(
            "        run: python scripts/candidate_identity.py with -- pwsh -NoProfile "
            "-File scripts/test-windows-candidate-context.ps1",
            step.splitlines(),
        )
        self.assertEqual(step.count("candidate_identity.py with"), 1)
        driver = (ROOT / "scripts/test-windows-candidate-context.ps1").read_text()
        commands = re.findall(r"^cargo (.+)$", driver, re.M)
        self.assertIn("validate-gate", driver)
        self.assertEqual(driver.count("if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }"), 5)
        self.assertEqual(commands, [
            "test --locked -p rmux --test candidate_identity_children -- --test-threads=1",
            "test --locked -p rmux-server --lib bracketed_paste_final_sink -- --test-threads=1",
            "test --locked -p rmux-server --lib handler::pane_command_tests::"
            "respawn_pane_rejects_an_interior_nul_and_the_same_child_keeps_reading "
            "-- --exact --test-threads=1",
            "test --locked -p rmux-server --lib test_shell::final_sink::windows_byte_child::tests:: "
            "-- --test-threads=1",
        ])

    @unittest.skipUnless(shutil.which("pwsh"), "PowerShell is required for the driver fixture")
    def test_windows_candidate_driver_propagates_failures_and_keeps_one_context(self):
        harness = r'''function global:Check-Identity {
          if ($args[-1] -ne 'validate-gate') { throw 'missing gate validation' }
          $global:LASTEXITCODE = [int]$env:IDENTITY_EXIT
        }
        $global:Calls = 0
        function global:cargo {
          $global:Calls += 1
          [pscustomobject]@{ argv = $args; target = $env:CARGO_TARGET_DIR } | ConvertTo-Json -Compress
          $global:LASTEXITCODE = if ($global:Calls -eq [int]$env:FAIL_CALL) { 17 } else { 0 }
        }
        & $env:CANDIDATE_DRIVER
        exit $LASTEXITCODE
        '''
        cases = [(0, 0, 0, 4), (23, 0, 23, 0)]
        cases.extend((0, call, 17, call) for call in range(1, 5))
        for identity_exit, fail_call, expected_exit, calls in cases:
            with self.subTest(identity_exit=identity_exit, fail_call=fail_call):
                env = dict(os.environ, RMUX_IDENTITY_PYTHON="Check-Identity", RMUX_IDENTITY_SCRIPT="fixture",
                           CARGO_TARGET_DIR="one-private-candidate-target", IDENTITY_EXIT=str(identity_exit),
                           FAIL_CALL=str(fail_call), CANDIDATE_DRIVER=str(ROOT / "scripts/test-windows-candidate-context.ps1"))
                result = subprocess.run([shutil.which("pwsh"), "-NoProfile", "-Command", harness],
                                        env=env, capture_output=True, text=True, timeout=30)
                self.assertEqual(result.returncode, expected_exit, result.stderr)
                rows = [json.loads(line) for line in result.stdout.splitlines()]
                self.assertEqual(len(rows), calls)
                self.assertTrue(all(row["target"] == env["CARGO_TARGET_DIR"] for row in rows))
                self.assertTrue(all(row["argv"][0] == "test" for row in rows))

    def test_web_share_validator_is_prepared_before_writer_token(self):
        action = (ROOT / ".github/actions/release-owned-repository-publish/action.yml").read_text()
        prepare = action.index("name: Prepare the exact offline Rust regex validator")
        token = action.index("    - id: app\n")
        self.assertLess(prepare, token)
        block = action[prepare:token]
        self.assertIn("inputs.channel == 'web_share'", block)
        self.assertIn("steps.decision.outputs.execute == 'true'", block)
        self.assertIn("cargo fetch --locked --manifest-path scripts/rust-regex-validator/Cargo.toml", block)
        self.assertIn("verify_engine(", block)
        self.assertIn("validator_binary()", block)
        self.assertIn("toolchain: 1.96.1", action[:prepare])

    def test_receipt_recovery_artifacts_remain_exact_tooling(self):
        declarations = json.loads((ROOT / "scripts/source-inventory/declarations.json").read_text())
        self.assertIn("scripts/release/receipt_recovery_artifacts.py", declarations["files"]["tooling"])
        self.assertNotIn("scripts/release/unlisted_recovery.py", declarations["files"]["tooling"])

    def test_bootstrap_runs_in_both_unix_suites(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        linux = workflow.split("\n  linux-tests:\n", 1)[1].split("\n  linux-source-gates:", 1)[0]
        macos = workflow.split("\n  platform-runtime:\n", 1)[1].split("\n  windows-", 1)[0]
        with self.subTest(job="linux-tests"):
            self.assertRegex(linux, r"(?m)^          - group: core\n            packages: [^\n]*-p rmux-bootstrap(?: |$)")
            self.assertIn("        run: cargo test --locked --no-fail-fast ${{ matrix.packages }}", linux.splitlines())
        with self.subTest(job="platform-runtime"):
            self.assertIn("        run: cargo test --locked --no-fail-fast "
                          "-p rmux-bootstrap -p rmux-client -- --test-threads=1", macos.splitlines())
            self.assertEqual(macos.count("-p rmux-bootstrap"), 1)

    def test_source_gates_check_head_before_installing_older_python(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        job = workflow.split("\n  linux-source-gates:\n", 1)[1].split("\n  tmux-oracle-linux:", 1)[0]
        steps = job.split("      - name: Install the release writer Python baseline", 1)[0]
        steps = steps.split('python-version: "3.12"', 1)[1]
        for name, commands in (
            ("Source inventory classification and file size limit", (
                "cargo build --locked --manifest-path scripts/source-inventory/Cargo.toml",
                "python -B scripts/source-inventory/inventory.py --repo .",
                '--revision "$(git rev-parse HEAD)"',
                '--parser "$CARGO_TARGET_DIR/debug/rmux-source-syntax"',
                '--output "$SOURCE_INVENTORY_OUT/head.json" --check-size',
            )),
            ("Source inventory production ratchet", (
                "python -B scripts/source-inventory/compare.py --repo .",
                "--release-baseline scripts/source-inventory/release-ratchets.json",
                '--after "$SOURCE_INVENTORY_OUT/head.json"',
                "--budget scripts/source-inventory/budgets.json --check-ratchets",
            )),
        ):
            with self.subTest(step=name):
                marker = "      - name: " + name + "\n"
                self.assertIn(marker, steps)
                steps = steps.split(marker, 1)[1]
                block = steps.split("      - ", 1)[0]
                self.assertNotRegex(block, r"(?m)^\s+(if|continue-on-error):")
                self.assertIn("SOURCE_INVENTORY_OUT: ${{ runner.temp }}/source-inventory", block)
                for command in commands:
                    self.assertIn(command, block)

    def test_inventory_and_benchmark_dependencies_are_listed(self):
        paths = self.policy_paths()
        for path in REQUIRED_DEPENDENCIES:
            with self.subTest(path=path):
                self.assertIn(path, paths)

    def test_unknown_tracked_scripts_are_still_refused(self):
        unknown = ["scripts/source-inventory/test_unlisted_probe.py", "scripts/unlisted_probe.py"]
        real_run = subprocess.run

        def ls_files_with_unknown(argv, *args, **kwargs):
            result = real_run(argv, *args, **kwargs)
            if list(argv) == LS_FILES:
                extra = b"".join(path.encode() + b"\x00" for path in unknown)
                result = subprocess.CompletedProcess(argv, result.returncode,
                                                     result.stdout + extra, result.stderr)
            return result

        with patch.object(self.validator.subprocess, "run", ls_files_with_unknown):
            with self.assertRaises(ValueError) as raised:
                self.validator.validate_candidate()
        self.assertEqual(
            str(raised.exception),
            f"release policy does not cover workflow-reachable files: {sorted(unknown)}")

    def test_dropping_each_required_dependency_from_the_policy_is_refused(self):
        real_load = self.validator.load

        def load_without_dependency(path):
            contract = real_load(path)
            if Path(path) == CONTRACT:
                contract["policy_paths"] = [
                    p for p in contract["policy_paths"] if p != dependency]
            return contract

        for dependency in REQUIRED_DEPENDENCIES:
            with self.subTest(path=dependency), \
                    patch.object(self.validator, "load", load_without_dependency):
                with self.assertRaises(ValueError) as raised:
                    self.validator.validate_candidate()
                self.assertEqual(
                    str(raised.exception),
                    f"release policy does not cover workflow-reachable files: {[dependency]}")


if __name__ == "__main__":
    unittest.main()
