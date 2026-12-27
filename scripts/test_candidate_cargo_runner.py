"""Native Cargo runner paths must retain all candidate identity checks."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch


class WindowsCargoLaunchBoundary(unittest.TestCase):
    """Portable boundary proof; the real Windows load/wait remains native proof."""

    def test_relative_and_absolute_run_and_exec_reach_the_verified_native_launch(self):
        self.exercise_launches(refused=False)

    def test_foreign_redirected_and_changed_images_never_reach_native_launch(self):
        self.exercise_launches(refused=True)

    def exercise_launches(self, refused):
        script = Path(__file__).with_name('candidate_identity.py').resolve()
        spec = importlib.util.spec_from_file_location('windows_cargo_boundary', script)
        guard = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(guard)
        retention = guard.support('candidate_identity_retention')
        audit = script.parent.parent / 'target-audit/windows-cargo-boundary'
        audit.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=audit) as directory:
            source = Path(directory).resolve()
            target = source / 'target-audit/command'
            binary = target / 'nested/debug/xtask.exe'
            binary.parent.mkdir(parents=True)
            head, source_id = 'a' * 40, 'b' * 64
            binary.write_bytes(f'RMUX_BUILD_IDENTITY_V1:{head}:{source_id}:windows:END'.encode())
            outside = source / 'outside.exe'
            outside.write_bytes(binary.read_bytes())
            changed = binary.with_name('changed.exe')
            changed.write_bytes(binary.read_bytes().replace(head.encode(), b'c' * 40))
            selected = [binary, outside, changed] if refused else [binary]
            if refused and os.name != 'nt':
                redirected = binary.with_name('redirected.exe')
                redirected.symlink_to(outside)
                selected.append(redirected)
            runtime = SimpleNamespace(launch=Mock(return_value=37))
            events = []

            def verify_built(path, *context):
                events.append('verify')
                # Exercise the real absolute-path, containment and marker predicate.
                # Compiler provenance and ConPTY are separate native/integration proofs.
                return guard.verify(path, *context)

            g = SimpleNamespace(context=lambda: (source, head, target),
                                verify_built=Mock(side_effect=verify_built),
                                record_launch=Mock(side_effect=lambda _: events.append('record')),
                                support=lambda name: runtime)
            previous = Path.cwd()
            try:
                os.chdir(source)
                with patch.object(retention, 'os', SimpleNamespace(name='nt')), \
                        patch.object(guard, 'source_identity', return_value=(source, source_id)), \
                        patch.object(guard, 'target_identity', return_value=target), \
                        patch.object(guard, 'host_os', return_value='windows'):
                    for image in selected:
                        for spelling in (str(image), os.path.relpath(image, source)):
                            for mode in ('run', 'exec'):
                                with self.subTest(image=image.name, spelling=spelling, mode=mode):
                                    g.verify_built.reset_mock()
                                    g.record_launch.reset_mock()
                                    runtime.launch.reset_mock()
                                    events.clear()
                                    args = [spelling, 'generate-completions', '--shell', 'bash']
                                    invoke = lambda: (retention.launch(g, args) if mode == 'run'
                                                      else retention.exec_action(g, args, mode))
                                    if refused and image != binary:
                                        with self.assertRaises(guard.IdentityError):
                                            invoke()
                                        g.record_launch.assert_not_called()
                                        runtime.launch.assert_not_called()
                                    else:
                                        self.assertEqual(invoke(), 37, 'preserve native exit status')
                                        g.verify_built.assert_called_once_with(image, source, head, target)
                                        self.assertEqual(events, ['verify', 'record'])
                                        record = g.record_launch.call_args.args[0][0]
                                        runtime.launch.assert_called_once_with(g, record, args[1:])
                    # Lower-level verification continues refusing relative inputs.
                    for verify in (guard.verify, guard.verify_built):
                        with self.assertRaisesRegex(guard.IdentityError, 'absolute executable path required'):
                            verify(Path(os.path.relpath(binary, source)), source, head, target)
            finally:
                os.chdir(previous)


@unittest.skipIf(os.name == 'nt', 'Unix Cargo runner path regression')
class CandidateCargoRunner(unittest.TestCase):
    def test_relative_cargo_run_and_sibling_launches_are_verified(self):
        script, guard, source, cargo, qualified = self.qualified_fixture(
            'identity-cargo-runner', {'src/main.rs': 'fn main() { println!("verified {}", std::process::id()); }\n'})
        target = Path(qualified['RMUX_IDENTITY_TARGET'])
        binary = target / 'debug/identity-cargo-runner'
        relative = os.path.relpath(binary, source)
        # Cargo invokes this runner with a relative path inside the checkout.
        result = subprocess.run([str(cargo), 'run', '--locked', '--offline', '--quiet'],
                                cwd=source, env=qualified, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        outputs = [result.stdout]
        for mode, selected in (('run', str(binary)), ('exec', str(binary)),
                               ('run', relative), ('exec', relative)):
            launched = subprocess.run([qualified['RMUX_IDENTITY_PYTHON'], str(script), mode, selected],
                                      cwd=source, env=qualified, capture_output=True, text=True)
            self.assertEqual(launched.returncode, 0, launched.stderr)
            outputs.append(launched.stdout)
        head = guard.git(source, 'rev-parse', 'HEAD')
        built = guard.verify_built(binary, source, head, target)
        launches = [json.loads(path.read_text()) for path in (target / 'identity-launches').glob('*.json')]
        for output in outputs:
            token, pid = output.strip().split()
            self.assertEqual(token, 'verified')
            matches = [row for row in launches if row.get('event') == 'exec'
                       and row['consumer']['pid'] == int(pid)
                       and row['executables'][0]['sha256'] == built['sha256']]
            self.assertEqual(len(matches), 1, 'actual exec requires its own verified producer/PID')
            self.assertTrue(matches[0]['consumer']['birth'])
        outside = source / '.test-outside'
        outside.write_bytes(binary.read_bytes())
        outside.chmod(0o755)
        symlink = target / 'redirected'
        symlink.symlink_to(outside)
        for selected in (str(outside), os.path.relpath(outside, source), os.path.relpath(symlink, source)):
            for mode in ('run', 'exec'):
                refused = subprocess.run([qualified['RMUX_IDENTITY_PYTHON'], str(script), mode, selected],
                                         cwd=source, env=qualified, capture_output=True, text=True)
                self.assertEqual(refused.returncode, 86)
                self.assertEqual(refused.stdout, '')
        # The pure verification API continues requiring absolute paths.
        with self.assertRaises(guard.IdentityError):
            guard.verify(Path(relative), source, head, target)

    def test_compiler_wrapper_keeps_cargo_names_that_are_not_shell_identifiers(self):
        # dash (Debian/Ubuntu /bin/sh) drops such names, so a #!/bin/sh
        # compiler wrapper made env!("CARGO_BIN_EXE_rmux-daemon") undefined.
        test = ('const DAEMON: &str = env!("CARGO_BIN_EXE_dash-probe");\n'
                '#[test]\nfn names_the_dashed_binary() { assert!(DAEMON.ends_with("dash-probe")); }\n')
        _, _, source, cargo, qualified = self.qualified_fixture(
            'dash-probe', {'src/main.rs': 'fn main() {}\n', 'tests/dashed.rs': test})
        result = subprocess.run([str(cargo), 'test', '--locked', '--offline', '--quiet', '--test', 'dashed'],
                                cwd=source, env=qualified, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def qualified_fixture(self, name, files):
        script = Path(__file__).with_name('candidate_identity.py').resolve()
        spec = importlib.util.spec_from_file_location('cargo_runner_identity', script)
        guard = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(guard)
        audit = script.parent.parent / 'target-audit/cargo-runner-acceptance'
        audit.mkdir(parents=True, exist_ok=True)
        source = Path(tempfile.mkdtemp(prefix='native-', dir=audit)).resolve()
        (source / '.gitignore').write_text('.test-outside\n')
        (source / 'Cargo.toml').write_text(f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n\n[workspace]\n')
        (source / 'Cargo.lock').write_text(f'version = 4\n\n[[package]]\nname = "{name}"\nversion = "0.1.0"\n')
        for relative, text in files.items():
            (source / relative).parent.mkdir(parents=True, exist_ok=True)
            (source / relative).write_text(text)
        git = ['git', '-C', str(source)]
        subprocess.run(git + ['init', '-q'], check=True)
        subprocess.run(git + ['add', '.'], check=True)
        subprocess.run(git + ['-c', 'user.name=Identity Test', '-c',
                              'user.email=identity@example.invalid', 'commit', '-qm', 'fixture'], check=True)
        # Keep the selected spelling: a rustup/snap link resolves to a multi-call proxy.
        rustc = Path(os.environ.get('RMUX_RETENTION_TEST_RUSTC') or shutil.which('rustc')).absolute()
        env = dict(os.environ, RUSTC=str(rustc), RUSTDOC=str(rustc.with_name('rustdoc')),
                   PATH=str(rustc.parent) + os.pathsep + os.environ.get('PATH', os.defpath))
        for key in tuple(env):
            if (key.startswith('RMUX_IDENTITY_')
                    or (key.startswith('CARGO_TARGET_') and key.endswith('_RUNNER'))
                    or key in ('CARGO_TARGET_DIR', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER')):
                env.pop(key)
        previous = Path.cwd()
        try:
            os.chdir(source)
            with patch.dict(os.environ, env, clear=True):
                qualified = guard.prepare()
        finally:
            os.chdir(previous)
        return script, guard, source, rustc.with_name('cargo'), qualified


if __name__ == '__main__':
    unittest.main()
