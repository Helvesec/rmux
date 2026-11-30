"""Real local child fixtures for CLI completion with inherited output handles."""
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
import installed_wire_packages as packages


class InstalledCall(unittest.TestCase):
    def test_cli_exit_does_not_wait_for_descendant_pipe_eof(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            ready, release, done = (root / name for name in ('ready', 'release', 'done'))
            descendant = '''import sys, time
from pathlib import Path
ready, release, done = map(Path, sys.argv[1:])
ready.touch()
deadline = time.monotonic() + 5
while not release.exists() and time.monotonic() < deadline:
    time.sleep(.01)
done.touch()
'''
            cli = '''import subprocess, sys, time
from pathlib import Path
subprocess.Popen([sys.executable, '-c', sys.argv[1], *sys.argv[2:]])
deadline = time.monotonic() + 3
while not Path(sys.argv[2]).exists():
    if time.monotonic() >= deadline: raise RuntimeError('descendant did not start')
    time.sleep(.01)
print('cli stdout', flush=True)
print('cli stderr', file=sys.stderr, flush=True)
'''
            origin = {'fixture': True}
            package = SimpleNamespace(cli=Path(sys.executable), prefix=root, verify=lambda: origin)
            arguments = ['-c', cli, descendant, str(ready), str(release), str(done)]
            try:
                # Select only the Windows capture policy. These are host-native
                # Python fixtures; this does not claim native Windows evidence.
                with patch.object(packages, 'os', SimpleNamespace(name='nt')):
                    record = packages.InstalledPackage.call(package, arguments, None, timeout=1)
                self.assertFalse(release.exists())
                self.assertEqual(record['returncode'], 0)
                self.assertEqual(record['stdout'], 'cli stdout\n')
                self.assertEqual(record['stderr'], 'cli stderr\n')
                self.assertEqual(record['command'], [str(package.cli), *arguments])
            finally:
                release.touch()
                deadline = time.monotonic() + 6
                while ready.exists() and not done.exists() and time.monotonic() < deadline:
                    time.sleep(.01)
                self.assertTrue(done.exists(), 'owned descendant did not finish')

    def test_windows_cli_timeout_and_exit_code_are_still_enforced(self):
        with tempfile.TemporaryDirectory() as directory:
            package = SimpleNamespace(cli=Path(sys.executable), prefix=Path(directory), verify=lambda: {})
            with patch.object(packages, 'os', SimpleNamespace(name='nt')):
                with self.assertRaises(subprocess.TimeoutExpired):
                    packages.InstalledPackage.call(package, ['-c', 'import time; time.sleep(5)'], None, timeout=.1)
                record = packages.InstalledPackage.call(package, ['-c', 'raise SystemExit(37)'], None)
                self.assertEqual(record['returncode'], 37)


if __name__ == '__main__':
    unittest.main()
