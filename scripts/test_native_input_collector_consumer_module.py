"""Keep mutation hooks on the cached support module across fixture sessions."""
import os
import unittest
from unittest.mock import patch

import candidate_identity as guard


class ConsumerSupportModule(unittest.TestCase):
    def test_mutation_hook_keeps_its_module_when_fixture_session_starts(self):
        with patch.dict(os.environ):
            os.environ.pop('RMUX_NATIVE_INPUT_MANIFEST', None)
            before = guard.support('native_input_windows_consumer')
            with patch.object(before, 'retain') as retain:
                for manifest in ('qualified', 'another-manifest'):
                    with self.subTest(manifest=manifest), patch.dict(
                            os.environ, {'RMUX_NATIVE_INPUT_MANIFEST': manifest}):
                        active = guard.support('native_input_windows_consumer')
                        self.assertIs(active, before)
                        self.assertIs(active.retain, retain)


if __name__ == '__main__':
    unittest.main()
