"""Timestamp publication regression: python3 -B tests/issue34_slow_attach_spec.py."""
import ast
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]


def smoke_instructions():
    shell = (ROOT / "scripts/smoke-issue34-slow-attach-unix.sh").read_text()
    embedded = shell.split("<<'PY'\n", 1)[1].rsplit("\nPY", 1)[0]
    tree = ast.parse(embedded)
    write = next(node for node in tree.body if isinstance(node, ast.Expr)
                 and isinstance(node.value, ast.Call)
                 and ast.unparse(node.value.func) == "heavy_script.write_text")
    producer = eval(compile(ast.Expression(write.value.args[0]), "<producer>", "eval"),
                    {"marker": "RMUX_ISSUE34_SLOW_ATTACH_DONE"})
    read = next(node for node in ast.walk(tree) if isinstance(node, ast.Assign)
                and ast.unparse(node.targets[0]) == "done_at")
    return producer, compile(ast.Module([read], type_ignores=[]), "<consumer>", "exec")


# Execute the real generated producer, pausing after opening its timestamp for
# writing. No invalid bytes are injected and no producer statements are removed.
RUNNER = '''
from pathlib import Path
import runpy
import sys
import time

producer, directory = sys.argv[1:]
root = Path(directory)
original_open = Path.open

def scheduled_open(path, *args, **kwargs):
    stream = original_open(path, *args, **kwargs)
    mode = args[0] if args else kwargs.get("mode", "r")
    if path.parent == root and mode == "w":
        (root / "opened").touch()
        deadline = time.monotonic() + 10
        while not (root / "resume").exists():
            if time.monotonic() >= deadline:
                raise TimeoutError("test did not release producer")
            time.sleep(0.01)
    return stream

Path.open = scheduled_open
sys.argv = [producer, str(root / "producer.done"), "0"]
runpy.run_path(producer, run_name="__main__")
'''


class SlowAttachTimestamp(unittest.TestCase):
    def test_consumer_sees_only_a_complete_timestamp(self):
        producer, consume = smoke_instructions()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            script = root / "producer.py"
            script.write_text(producer, encoding="utf-8")
            env = dict(os.environ)
            env.pop("PYTHONPATH", None)
            with subprocess.Popen([sys.executable, "-B", "-c", RUNNER, str(script), str(root)],
                                  env=env, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, text=True) as child:
                try:
                    deadline = time.monotonic() + 5
                    while not (root / "opened").exists():
                        self.assertIsNone(child.poll(), "producer exited before publication")
                        self.assertLess(time.monotonic(), deadline, "producer did not reach write")
                        time.sleep(0.01)
                    # The smoke's exists() loop must still wait during the write.
                    done = root / "producer.done"
                    self.assertFalse(done.exists(), "consumer can observe an unfinished timestamp")
                finally:
                    (root / "resume").touch()
                    stdout, stderr = child.communicate(timeout=15)
                self.assertEqual(child.returncode, 0, stderr)
            scope = {"done_file": done}
            exec(consume, scope)
            self.assertGreater(scope["done_at"], 0)
            self.assertLessEqual(scope["done_at"], time.perf_counter())
            self.assertEqual(stdout.count("RMUX_ISSUE34_SLOW_ATTACH_DONE"), 1)


if __name__ == "__main__":
    unittest.main()
