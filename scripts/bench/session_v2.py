"""Prospective session_v2 capture recipes, separate from the frozen population.

Only the two payload captures opt in. Their timed commands, payloads and fixture
cleanup are inherited; Linux terminal readiness is the deliberate version change.
No canonical collection, admission or performance claim is made by this module.
"""
from __future__ import annotations

import bench_unix as bench

VERSION = "session_v2"


def wait_for_payload(
    adapter: bench.Adapter, socket: str, target: str, lines: int, *, timeout: float = 20.0,
) -> None:
    """Observe the full final line outside the capture timer."""
    sentinel = bench.output_sentinel(lines)
    deadline = bench.time.monotonic() + timeout
    while (remaining := deadline - bench.time.monotonic()) > 0:
        screen = bench.captured(adapter.command(socket, ["capture-pane", "-p", "-t", target]),
                                timeout=min(5.0, remaining))
        if sentinel in screen.splitlines():
            return
        bench.time.sleep(min(0.01, remaining))
    raise TimeoutError(f"terminal did not consume {sentinel} within {timeout:.0f}s")


def session(
    adapter: bench.Adapter,
    socket: str,
    *,
    name: str = "bench",
    command: str | None = None,
    width: int | None = None,
    height: int | None = None,
    ready_lines: int | None = None,
) -> None:
    if bench.sys.platform == "linux" and ready_lines is not None and command != bench.output_command(ready_lines):
        raise ValueError("readiness must match the declared output workload")
    bench.session(adapter, socket, name=name, command=command, width=width,
                  height=height, ready_lines=ready_lines)
    if bench.sys.platform == "linux" and ready_lines is not None:
        wait_for_payload(adapter, socket, name, ready_lines)


def capture_payload(adapter: bench.Adapter, *, lines: int, operation: str,
                    width: int | None = None, height: int | None = None,
                    history: bool = False) -> float:
    socket = bench.socket_name(operation, adapter.tool)
    args = ["capture-pane", "-p"]
    if history:
        args.extend(["-S", "-10000"])
    args.extend(["-t", "bench"])
    with adapter.fixture(socket):
        session(adapter, socket, command=bench.output_command(lines),
                width=width, height=height, ready_lines=lines)
        return bench.timed(adapter.command(socket, args), timeout=30.0)


def capture_pane_5000_lines(adapter: bench.Adapter) -> float:
    return capture_payload(adapter, lines=5000,
                           operation="capture_pane_5000_lines_session_v2")


def capture_pane_200x50_scrollback_10k(adapter: bench.Adapter) -> float:
    return capture_payload(adapter, lines=10000, width=200, height=50, history=True,
                           operation="capture_pane_200x50_scrollback_10k_session_v2")


OPERATIONS = {
    "capture_pane_5000_lines_session_v2": capture_pane_5000_lines,
    "capture_pane_200x50_scrollback_10k_session_v2": capture_pane_200x50_scrollback_10k,
}
