"""Capture setup must observe the terminal's final payload line before timing."""
import ast
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import MagicMock, Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts/bench"))
import bench_unix as bench
import session_v2 as scenario


class PayloadReadiness(unittest.TestCase):
    def test_linux_capture_waits_for_complete_terminal_line_before_timer(self):
        for tool in ("rmux", "tmux"):
            for lines, operation, args in (
                (5000, scenario.capture_pane_5000_lines,
                 ["capture-pane", "-p", "-t", "bench"]),
                (10000, scenario.capture_pane_200x50_scrollback_10k,
                 ["capture-pane", "-p", "-S", "-10000", "-t", "bench"]),
            ):
                with self.subTest(tool=tool, lines=lines):
                    sentinel = bench.output_sentinel(lines)
                    screens = iter(["rmux-bench-00000", sentinel + "0", sentinel[:-1],
                                    "prefix-" + sentinel, sentinel + "\n"])
                    consumed = []

                    def capture(command, **kwargs):
                        self.assertEqual(command, [tool, "-L", "fixture", "capture-pane",
                                                   "-p", "-t", "bench"])
                        value = next(screens)
                        consumed.append(value)
                        return value

                    def timer(command, **kwargs):
                        self.assertEqual(consumed, ["rmux-bench-00000", sentinel + "0",
                                                    sentinel[:-1], "prefix-" + sentinel,
                                                    sentinel + "\n"])
                        self.assertEqual(command, [tool, "-L", "fixture", *args])
                        return 1.0

                    with patch.object(bench.sys, "platform", "linux"), \
                            patch.object(bench, "darwin_driver", None), \
                            patch.object(bench, "socket_name", return_value="fixture"), \
                            patch.object(bench, "quiet") as quiet, \
                            patch.object(bench, "captured", side_effect=capture), \
                            patch.object(bench.time, "sleep"), \
                            patch.object(bench, "timed", side_effect=timer):
                        self.assertEqual(operation(bench.Adapter(tool, tool)), 1.0)
                    self.assertIn(bench.output_command(lines), quiet.call_args_list[0].args[0])
                    self.assertEqual(quiet.call_args_list[-1].args[0],
                                     [tool, "-L", "fixture", "kill-server"])

    def test_missing_marker_aborts_without_timer_and_cleans_fixture(self):
        with patch.object(bench, "darwin_driver", None), \
                patch.object(bench.sys, "platform", "linux"), \
                patch.object(bench, "socket_name", return_value="fixture"), \
                patch.object(bench, "quiet") as quiet, \
                patch.object(bench, "captured", return_value="rmux-bench-0499"), \
                patch.object(bench.time, "monotonic", side_effect=[0, 0, 20]), \
                patch.object(bench.time, "sleep"), \
                patch.object(bench, "timed") as timer:
            with self.assertRaisesRegex(TimeoutError, "rmux-bench-04999"):
                scenario.capture_pane_5000_lines(bench.Adapter("rmux", "rmux"))
            timer.assert_not_called()
            self.assertEqual(quiet.call_args_list[-1].args[0],
                             ["rmux", "-L", "fixture", "kill-server"])

    def test_probe_failure_is_not_readiness(self):
        error = subprocess.CalledProcessError(1, ["probe"])
        with patch.object(bench, "darwin_driver", None), \
                patch.object(bench.sys, "platform", "linux"), \
                patch.object(bench, "quiet") as quiet, \
                patch.object(bench, "captured", side_effect=error), \
                patch.object(bench, "timed") as timer:
            with self.assertRaises(subprocess.CalledProcessError) as raised:
                scenario.capture_pane_5000_lines(bench.Adapter("rmux", "rmux"))
            self.assertIs(raised.exception, error)
            timer.assert_not_called()
            self.assertEqual(quiet.call_args_list[-1].args[0][-1], "kill-server")

    def test_linux_declaration_must_match_payload(self):
        with patch.object(bench, "darwin_driver", None), \
                patch.object(bench.sys, "platform", "linux"), \
                patch.object(bench, "quiet") as quiet:
            with self.assertRaisesRegex(ValueError, "declared output workload"):
                scenario.session(bench.Adapter("rmux", "rmux"), "fixture",
                                 command=bench.output_command(5000), ready_lines=10000)
            quiet.assert_not_called()

    def test_empty_capture_does_not_wait_for_a_payload(self):
        with patch.object(bench, "darwin_driver", None), \
                patch.object(bench, "quiet"), \
                patch.object(bench, "captured") as probe, \
                patch.object(bench, "timed", return_value=1.0):
            self.assertEqual(bench.capture_pane_80x24(bench.Adapter("rmux", "rmux")), 1.0)
            probe.assert_not_called()

    def test_other_unix_platform_is_unchanged(self):
        with patch.object(bench.sys, "platform", "freebsd"), \
                patch.object(bench, "darwin_driver", None), \
                patch.object(bench, "quiet"), \
                patch.object(bench, "captured") as probe:
            scenario.session(bench.Adapter("rmux", "rmux"), "fixture",
                             command=bench.output_command(5000), ready_lines=5000)
            probe.assert_not_called()

    def test_darwin_keeps_its_producer_acknowledgement(self):
        driver = MagicMock()
        ready = driver.Readiness.return_value.__enter__.return_value
        ready.shell_signal = "private-signal"
        adapter = Mock()
        adapter.command.side_effect = lambda socket, args: [socket, *args]
        with patch.object(bench.sys, "platform", "darwin"), \
                patch.object(bench, "darwin_driver", driver), \
                patch.object(bench, "quiet") as quiet, \
                patch.object(bench, "captured") as probe:
            scenario.session(adapter, "fixture", command=bench.output_command(5000), ready_lines=5000)
            ready.wait.assert_called_once_with()
            adapter.observe_fixture.assert_called_once_with("fixture")
            self.assertIn("private-signal", quiet.call_args.args[0][-1])
            probe.assert_not_called()

    def test_screen_keeps_terminal_wait_and_full_history_capture(self):
        def fixture(executable, operation, args, **kwargs):
            self.assertEqual(args[:3], ["-X", "hardcopy", "-h"])
            self.assertEqual(kwargs["program"], bench.output_argv(10000))
            self.assertEqual(kwargs["scrollback"], 10000)
            kwargs["setup"]("private-screen")
            return 1.0

        with patch.object(bench, "with_screen_session", side_effect=fixture), \
                patch.object(bench, "wait_for_screen_payload") as wait:
            self.assertEqual(bench.screen_capture_scrollback("screen"), 1.0)
            wait.assert_called_once_with("screen", "private-screen", "rmux-bench-09999")

    def test_other_adapter_populations_stay_frozen(self):
        population = bench.qualification.population()
        self.assertEqual(set(bench.zellij_operations("zellij", 1)), set(population["tools"]["zellij"]))
        self.assertEqual(set(bench.screen_operations("screen", 1)), set(population["tools"]["screen"]))
        self.assertNotIn("capture_pane_200x50_scrollback_10k", bench.zellij_operations("zellij", 1))
        self.assertNotIn("capture_pane_5000_lines", bench.screen_operations("screen", 1))

    def test_historical_guard_accepts_source_and_rejects_session_mutation(self):
        source = Path(bench.__file__).read_text()
        bench.qualification.verify_source(source, bench.OPERATIONS)
        tree = ast.parse(source)
        session = next(n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name == "session")
        session.body.insert(0, ast.Pass())
        with self.assertRaisesRegex(bench.qualification.QualificationError,
                                    "frozen recipe/setup changed: session"):
            bench.qualification.verify_source(ast.unparse(tree), bench.OPERATIONS)
        self.assertEqual(len(bench.OPERATIONS), 33)
        self.assertEqual(set(scenario.OPERATIONS), {
            "capture_pane_5000_lines_session_v2", "capture_pane_200x50_scrollback_10k_session_v2"})
        self.assertTrue(set(scenario.OPERATIONS).isdisjoint(dict(bench.OPERATIONS)))


if __name__ == "__main__":
    unittest.main(verbosity=2)
