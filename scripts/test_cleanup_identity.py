"""Cleanup launch contract; proof boundaries are modelled, not a strict runner."""
import ast
import hashlib
import importlib.util
import json
import shutil
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parent


def load(name):
    spec = importlib.util.spec_from_file_location(name, SCRIPTS / (name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@unittest.skipIf(os.name == 'nt', 'Unix generated launcher contract')
class CleanupLauncherIdentity(unittest.TestCase):
    def test_current_rust_template_is_certified_and_child_keeps_launch_tag(self):
        fixture = load('candidate_identity_fixtures')
        with tempfile.TemporaryDirectory(dir=os.environ.get('RMUX_TEST_TMPDIR')) as directory:
            root = Path(directory)
            launcher, pid_path = root / 'launcher', root / 'pid'
            output = root / 'child-env'
            executable = root / 'producer'
            executable.write_text('#!' + sys.executable + '\nimport os, pathlib\n'
                                  + f'pathlib.Path({str(output)!r}).write_bytes(os.environb[b"RMUX_TEST_CLEANUP_LAUNCH"] + b"|" + os.environb[b"CARGO_BIN_EXE_rmux-daemon"])\n')
            executable.chmod(0o700)
            # Read the actual Rust writer rather than a parallel template.
            writer = (SCRIPTS.parent / 'tests/common/mod.rs').read_text().split(
                'pub(crate) fn write_hidden_launcher(', 1)[1]
            literal = re.search(r'format!\(\s*("(?:[^"\\]|\\.)*")', writer)[1]
            template = ast.literal_eval(literal)
            launcher.write_text(template.format("RMUX_TEST_CLEANUP_LAUNCH='123-456-0'",
                                                executable, pid_path))
            build = root / 'build.json'
            build.write_text('{"kind":"rust-test","input":"test.rs","input_sha256":"input","compiler":"rustc","compiler_sha256":"compiler"}')
            runner = root / 'guard.py'
            runner.write_text('import os, sys\nos.execv(sys.argv[2], sys.argv[2:])\n')
            verified = []
            def verify_built(path, *args):
                verified.append(Path(path))
                return dict(build=str(build), sha256='producer', path=str(path))
            retained = SimpleNamespace(retain=lambda g, path, *args: path,
                                       publish=lambda *args: None)
            native = load('candidate_identity_unix')
            guard = SimpleNamespace(context=lambda: (root, 'a'*40, root),
                source_identity=lambda *args: (root, 'b'*64), verify_built=verify_built,
                stamp=lambda stat: (stat.st_ino, stat.st_mtime_ns), __file__=str(runner),
                IdentityError=RuntimeError, host_os=lambda: 'linux',
                support=lambda name: native if name == 'candidate_identity_unix' else retained,
                verify=lambda path, *args: dict(sha256='fixture'))
            with patch.object(fixture, 'parent_executable', return_value=root / 'test'):
                self.assertEqual(fixture.certify([str(launcher), 'cli'], guard), 0)
            self.assertIn(executable, verified)
            env = dict(os.environ, RMUX_TEST_CLEANUP_LAUNCH='wrong', **{'CARGO_BIN_EXE_rmux-daemon': 'retained'})
            subprocess.run([str(launcher)], env=env, check=True)
            import time
            deadline = time.monotonic() + 5
            expected = b'123-456-0|retained'
            while time.monotonic() < deadline:
                if output.exists() and output.read_bytes() == expected:
                    break
                time.sleep(.01)
            self.assertEqual(output.read_bytes(), expected)
            self.assertGreater(int(pid_path.read_text()), 0)

    def test_only_the_exact_cleanup_assignment_is_accepted(self):
        fixture = load('candidate_identity_fixtures')
        base = b'#!/bin/sh\nRMUX_TEST_CLEANUP_LAUNCH=\'123-456-0\' \'/binary\' "$@" >/dev/null 2>&1 &\necho $! > \'/pid\'\nexit 0\n'
        self.assertIsNotNone(fixture.CLI_TEMPLATE.fullmatch(base))
        for value in (b"x'; touch /bad; '", b'1\n2', b'', b'$(id)', b'123-456-0 OTHER=bad'):
            self.assertIsNone(fixture.CLI_TEMPLATE.fullmatch(base.replace(b'123-456-0', value)))
        self.assertIsNone(fixture.CLI_TEMPLATE.fullmatch(base + b'touch /bad\n'))
        self.assertEqual(fixture.SDK_TEMPLATE, b'#!/bin/sh\ncd / || exit 1\nexec "$RMUX_SDK_REAL_DAEMON" "$@"\n')


@unittest.skipUnless(sys.platform == 'linux', 'native /proc executable selection')
class RetainedCleanupSelection(unittest.TestCase):
    def test_cargo_alias_and_live_retained_image_select_the_same_launcher(self):
        """Real retain/select and /proc; compiler proof boundary is modelled."""
        retention = load('candidate_identity_retention')
        with tempfile.TemporaryDirectory(dir=os.environ.get('RMUX_TEST_TMPDIR')) as directory:
            root = Path(directory)
            cargo = root / 'compiler-output'
            shutil.copyfile(shutil.which('sleep'), cargo)
            cargo.chmod(0o700)
            digest = hashlib.sha256(cargo.read_bytes()).hexdigest()
            guard = SimpleNamespace(IdentityError=RuntimeError,
                                    stamp=lambda stat: (stat.st_ino, stat.st_size, stat.st_mtime_ns))
            producer = retention.retain(guard, cargo, root, digest)
            self.assertNotEqual(cargo.stat().st_ino, producer.stat().st_ino)
            build = root / 'compiler.json'
            build.write_text(json.dumps(dict(kind='rust-bin', path=str(producer), input='test.rs',
                input_sha256='input', compiler='rustc', compiler_sha256='compiler')))
            verified = []
            def verify(path, *args):
                path = Path(path).resolve(strict=True)
                return dict(path=str(path), sha256=hashlib.sha256(path.read_bytes()).hexdigest())
            def verify_built(path, *args):
                verified.append(Path(path))
                record = verify(path)
                if Path(path).resolve() in (cargo, producer) and record['sha256'] != digest:
                    raise RuntimeError('changed compiler output')
                return dict(record, build=str(build))
            guard.verify = verify
            guard.verify_built = verify_built
            guard.read_bytes = lambda path: Path(path).read_bytes()
            guard.file_hash = lambda path: hashlib.sha256(Path(path).read_bytes()).hexdigest()
            with subprocess.Popen([str(producer), '30']) as child:
                try:
                    process = Path(f'/proc/{child.pid}/exe')
                    self.assertEqual(process.resolve(), producer)
                    # Transport compilation and completed-build authority are
                    # outside this bounded module test, not silently certified.
                    with patch.object(retention, 'launcher_bytes', return_value=b'verified transport'), \
                            patch.object(retention, 'publish'):
                        expected = retention.select_uncached(guard, cargo, root, 'a'*40, root)
                        actual = retention.select_uncached(guard, process, root, 'a'*40, root)
                    self.assertEqual(expected['path'], actual['path'])
                    self.assertEqual(Path(expected['path']).stat().st_ino,
                                     Path(actual['path']).stat().st_ino)
                    self.assertIn(cargo, verified)
                    self.assertIn(process, verified)
                finally:
                    child.terminate()
                    child.wait()


if __name__ == '__main__':
    unittest.main()
