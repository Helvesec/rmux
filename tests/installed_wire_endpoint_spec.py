"""Migration endpoint contract; token fixtures are not native runtime evidence."""
import os
from pathlib import Path, PurePosixPath
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from installed_wire_endpoint import migration_endpoint
from installed_wire_migration import Migration
from installed_wire_correction_spec import Package


class MigrationEndpoint(unittest.TestCase):
    def test_token_sid_and_integrity_ranges_match_the_endpoint_contract(self):
        sid = 'S-1-5-21-1-2-3-1001'
        for rid, label in ((0, 'untrusted'), (4095, 'untrusted'), (4096, 'low'),
                           (8191, 'low'), (8192, 'medium'), (12287, 'medium'),
                           (12288, 'high'), (16383, 'high'), (16384, 'system')):
            with self.subTest(rid=rid), patch('installed_wire_endpoint.os', SimpleNamespace(name='nt')), \
                    patch('installed_wire_endpoint.windows_token_sids', return_value=(sid, f'S-1-16-{rid}')):
                first = migration_endpoint(Path('/unused'), 0)
                second = migration_endpoint(Path('/unused'), 0)
                self.assertTrue(first.startswith(rf'\\.\pipe\rmux-{sid}-il-{label}-migration-'))
                self.assertNotEqual(first, second)

    def test_invalid_token_components_fail_before_endpoint_use(self):
        for sids in (('', 'S-1-16-8192'), ('S-1-5-21-bad', 'S-1-16-8192'),
                     ('S-1-5-21-1', 'S-1-5-8192'), ('S-1-5-21-1', 'S-1-16--1')):
            with self.subTest(sids=sids), patch('installed_wire_endpoint.os', SimpleNamespace(name='nt')), \
                    patch('installed_wire_endpoint.windows_token_sids', return_value=sids):
                with self.assertRaises(ValueError):
                    migration_endpoint(Path('/unused'), 0)

    def test_unix_endpoint_and_length_limit(self):
        with patch('installed_wire_endpoint.os', SimpleNamespace(name='posix', fsencode=os.fsencode)), \
                patch('installed_wire_endpoint.windows_token_sids') as token:
            self.assertEqual(migration_endpoint(PurePosixPath('/private/output'), 3), '/private/output/s3')
            with self.assertRaisesRegex(ValueError, 'too long'):
                migration_endpoint(PurePosixPath('/' + 'x' * 104), 0)
            token.assert_not_called()

    def test_cell_uses_the_private_endpoint_for_start_snapshot_and_cleanup(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            state = {}
            old, new = (Package(root, wire, state) for wire in (8, 9))
            endpoint = r'\\.\pipe\rmux-S-1-5-21-1-il-medium-migration-fixture'
            with patch('installed_wire_migration.migration_endpoint', return_value=endpoint) as allocate:
                runner = Migration(old, new, root / 'cells')
                runner.cell(0, old, new, 'absent')
            allocate.assert_called_once_with(runner.output, 0)
            self.assertEqual(runner.current['endpoint'], endpoint)
            self.assertTrue(all(c['command'][1:3] == ['-S', endpoint] for c in runner.current['commands']))
            self.assertNotIn(endpoint, state)

    @unittest.skipUnless(os.name == 'nt', 'requires the native Windows process token')
    def test_native_token_produces_a_scoped_endpoint(self):
        self.assertRegex(migration_endpoint(Path('unused'), 0),
                         r'^\\\\\.\\pipe\\rmux-S-1-(?:[0-9]+-)*[0-9]+-il-(?:untrusted|low|medium|high|system)-migration-[0-9a-f]{32}$')


if __name__ == '__main__':
    unittest.main()
