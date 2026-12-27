"""Drive the Windows fixture through unit attribution without running rustc."""
from contextlib import ExitStack
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import candidate_identity as guard


class WindowsFinalSink(unittest.TestCase):
    def setUp(self):
        stack = ExitStack()
        self.addCleanup(stack.close)
        enter = stack.enter_context
        source = Path(__file__).resolve().parents[1]
        root = Path(enter(tempfile.TemporaryDirectory())).resolve()
        self.target = root / 'target'
        self.directory = self.target / 'fixture-inputs' / 'build-0'
        self.directory.mkdir(parents=True)
        origin = source / 'crates/rmux-server/src/test_shell/final_sink/windows_byte_child.rs'
        main = origin.read_text(encoding='utf-8').split('CHILD_MAIN_SOURCE: &str = r##"', 1)[1]
        (self.directory / 'main.rs').write_bytes(main.split('"##;', 1)[0].encode())
        observer = origin.with_name('byte_observer.rs')
        (self.directory / observer.name).write_bytes(observer.read_bytes())

        self.compiler = root / 'rustc.exe'
        self.compiler.write_bytes(b'bound compiler')
        self.bound = str(root / 'rustc.EXE')
        self.library = root / 'std.rlib'
        self.library.write_bytes(b'library')
        parent = self.target / 'test.exe'
        parent.write_bytes(b'producer')
        self.producer = dict(path=str(parent), sha256=guard.file_hash(parent), unit=dict(kind='rust-test'))

        # Model Windows returning the on-disk name for the PATHEXT spelling.
        resolve = Path.resolve

        def resolve_path(path, *args, **kwargs):
            return resolve(self.compiler if str(path) == self.bound else path, *args, **kwargs)

        if os.name != 'nt':
            enter(patch.object(Path, 'resolve', resolve_path))
        enter(patch.dict(os.environ, RMUX_IDENTITY_RUSTC=self.bound))
        enter(patch.object(guard, 'host_os', return_value='windows'))
        enter(patch.object(guard, 'context', return_value=(source, 'a' * 40, self.target)))
        enter(patch.object(guard, 'source_identity', return_value=(source, None)))
        enter(patch.object(guard, 'tracked_input', return_value='pinned'))
        enter(patch.object(guard, 'verify_built', return_value=self.producer))
        self.windows = guard.support('candidate_identity_windows')
        units = guard.support('candidate_identity_units')
        enter(patch.object(self.windows, 'parent_executable', return_value=parent))
        self.probe = enter(patch.object(self.windows, 'subprocess')).check_output
        self.probe.return_value = str(root)
        enter(patch.object(units, 'graph_object', return_value=[]))
        self.compile = enter(patch.object(units, 'compile_observed', return_value=0))
        self.publish = enter(patch.object(self.windows, 'publish'))
        self.args = ['final-sink-build', str(self.directory), self.bound, '--edition', '2021',
                     '--crate-name', 'rmux_final_sink_child', '--crate-type', 'bin', '-o',
                     str(self.directory / 'rmux-final-sink-child.partial.exe'),
                     str(self.directory / 'main.rs')]

    def test_bound_pathext_spelling_and_canonical_override(self):
        for spelling in (self.bound, str(self.compiler)):
            with self.subTest(spelling=spelling):
                self.args[2] = spelling
                self.assertEqual(self.windows.final_sink(self.args, guard), 0)
                self.probe.assert_called_once_with([str(self.compiler), '--print', 'target-libdir'], text=True)
                self.probe.reset_mock()
                self.compile.assert_called_once()
                _, argv, unit, *_ = self.compile.call_args.args
                self.compile.reset_mock()
                graph = unit['graph']
                self.assertEqual(argv[0], str(self.compiler))
                self.assertEqual(graph['compiler'], argv[0])
                self.assertEqual(graph['compiler_sha256'], guard.file_hash(self.compiler))
                self.assertEqual(graph['dependencies'][0], self.producer['unit'])
                self.assertEqual(graph['dependencies'][1]['sha256'], guard.file_hash(self.library))
                self.assertEqual(graph['input']['kind'], 'final-sink')
                self.assertEqual(argv[8], str(self.directory / 'rmux-final-sink-child.compiler.exe'))
                self.assertEqual(json.loads((self.directory / 'rustc-observed-argv.json').read_text()), argv)
                self.publish.assert_called_once()
                self.publish.reset_mock()
                token = graph['input']['generation']['session']
                ticket = self.target / 'identity-generators' / (token + '.json')
                self.assertFalse(json.loads(ticket.read_text())['active'])

    def reject(self, args, reason):
        with self.assertRaisesRegex(guard.IdentityError, reason):
            self.windows.final_sink(args, guard)
        self.probe.assert_not_called()
        self.compile.assert_not_called()
        self.publish.assert_not_called()

    def test_rejects_other_compiler_and_unbound_aliases(self):
        foreign = self.target / 'rustc.exe'
        foreign.write_bytes(b'foreign compiler')
        self.reject([*self.args[:2], str(foreign), *self.args[3:]], 'compiler or directory differs')
        with patch.dict(os.environ, RMUX_IDENTITY_RUSTC=str(self.compiler)):
            self.reject(self.args, 'compilation arguments differ')
        alias = str(self.target / '..' / self.compiler.name)
        with patch.dict(os.environ, RMUX_IDENTITY_RUSTC=alias):
            self.reject([*self.args[:2], alias, *self.args[3:]], 'compilation arguments differ')

    def test_rejects_directory_escape_and_argv_changes(self):
        self.reject([self.args[0], str(self.target), *self.args[2:]], 'compiler or directory differs')
        for index, value in [(4, '2024'), (6, 'other'), (8, 'lib'), (10, self.args[10].upper()),
                             (11, str(self.directory / 'byte_observer.rs')), (12, '--test')]:
            with self.subTest(index=index, value=value):
                args = self.args.copy()
                args[index:index + 1] = [value]
                self.reject(args, 'compilation arguments differ')

    def test_rejects_existing_output(self):
        Path(self.args[10]).write_bytes(b'old output')
        self.reject(self.args, 'refuses an existing executable')

    def test_rejects_wrong_producer_and_changed_input(self):
        with patch.dict(self.producer['unit'], kind='bin'):
            self.reject(self.args, 'only a verified Rust test')
        (self.directory / 'main.rs').write_bytes(b'other source')
        self.reject(self.args, 'inputs differ from pinned generator')


if __name__ == '__main__':
    unittest.main()
