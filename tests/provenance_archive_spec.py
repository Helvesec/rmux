"""Historical evidence stays byte-exact when only its Git locator is published."""
import copy
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import provenance_archive
import pin_revisions


class TypedArchiveTests(unittest.TestCase):
    def test_locator_size_rejects_numeric_aliases_before_git(self):
        locator = dict(schema=provenance_archive.SCHEMA, git_blob="a" * 40, sha256="b" * 64)
        for size in (True, 1.0):
            with self.subTest(size=size), patch.object(subprocess, "run") as git:
                with self.assertRaisesRegex(ValueError, "invalid historical Git locator"):
                    provenance_archive.archived_bytes(dict(locator, bytes=size), ROOT)
                git.assert_not_called()

    def test_git_size_and_blob_require_integer_status(self):
        raw = b"a"
        locator = dict(schema=provenance_archive.SCHEMA, git_blob="a" * 40, bytes=1,
                       sha256=hashlib.sha256(raw).hexdigest())
        for first, second, message in ((False, 0, "Git size"), (0, 0.0, "Git bytes")):
            results = [subprocess.CompletedProcess([], first, b"1\n"), subprocess.CompletedProcess([], second, raw)]
            with self.subTest(message=message), patch.object(subprocess, "run", side_effect=results), \
                    self.assertRaisesRegex(ValueError, message):
                provenance_archive.archived_bytes(locator, ROOT)

    def test_current_and_epoch_only_reuse_bytes_for_typed_matches(self):
        raw = b'{ "schema": 1, "previous_population": {"bytes": 7773} }\n'
        digest = hashlib.sha256(raw).hexdigest()
        locator = dict(schema=provenance_archive.SCHEMA, sha256=digest, bytes=len(raw), git_blob="a" * 40)
        document = json.dumps(dict(json.loads(raw), historical_source=locator)).encode()
        for reader, options in (("resolve", {"current": True}), ("at_epoch", {"epoch": "b" * 40})):
            source = document if reader == "resolve" else raw
            with patch.object(pin_revisions, "ARCHIVE_SHA256", digest), \
                    patch.object(provenance_archive, "archived_bytes", return_value=raw), \
                    patch.object(pin_revisions, reader) as select:
                select.return_value = json.loads(raw)
                self.assertEqual(provenance_archive.decode(source, ROOT, **options), raw)
                for field in ("schema", "bytes"):
                    selected = json.loads(raw)
                    if field == "schema":
                        selected["schema"] = True
                    else:
                        selected["previous_population"]["bytes"] = 7773.0
                    select.return_value = selected
                    with self.subTest(reader=reader, field=field):
                        result = provenance_archive.decode(source, ROOT, **options)
                        expected = json.dumps(selected, sort_keys=True, separators=(",", ":")).encode()
                        self.assertEqual(result, expected)


class ProvenanceArchiveTests(unittest.TestCase):
    def setUp(self):
        self.path = ROOT / "docs/validation/reference-applicability.json"
        # The published policy is the bare Git locator: no public projection of
        # the archived receipts is shipped, and the bytes stay exact through it.
        self.locator = json.loads(self.path.read_bytes())

    def decode(self, locator):
        return provenance_archive.decode(json.dumps(locator).encode(), ROOT)

    def test_original_receipts_and_authority_are_byte_exact(self):
        original = subprocess.check_output([
            "git", "-C", str(ROOT), "show",
            "c0272d4b5a9e59d8109e7d4b5ec09f5d4312e200:docs/validation/reference-applicability.json",
        ])
        self.assertEqual(self.decode(self.locator), original)
        self.assertEqual(provenance_archive.read(self.path, ROOT), original)

    def test_changed_digest_length_and_object_are_rejected(self):
        for key, value in (("sha256", "0" * 64), ("bytes", 0),
                           ("git_blob", "0" * 40), ("git_blob", "HEAD:file")):
            with self.subTest(field=key, value=value):
                changed = copy.deepcopy(self.locator)
                changed[key] = value
                with self.assertRaises(ValueError):
                    self.decode(changed)

    def test_unknown_locator_fields_are_rejected(self):
        self.locator["unexpected"] = True
        with self.assertRaises(ValueError):
            self.decode(self.locator)

    def test_public_receipt_changes_cannot_hide_behind_the_original_blob(self):
        original = json.loads(self.decode(self.locator))
        document = provenance_archive.public_projection(original)
        document["historical_source"] = copy.deepcopy(self.locator)
        self.assertTrue(provenance_archive.same_projection(json.loads(self.decode(document)), original))
        document["binding"]["review"]["job_id"] = "changed-authority"
        with self.assertRaisesRegex(ValueError, "projection differs"):
            self.decode(document)

    def test_regular_references_are_not_reinterpreted(self):
        raw = b'{"schema": 1, "message": "ordinary data"}\n'
        self.assertEqual(provenance_archive.decode(raw, ROOT), raw)


if __name__ == "__main__":
    unittest.main()
