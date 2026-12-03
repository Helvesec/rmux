"""Documentation publication checks; synthetic fixtures are not measurements."""

import copy
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import publication, render
else:
    import publication
    import render


ROOT = Path(__file__).resolve().parents[2]


class Publication(unittest.TestCase):
    def setUp(self):
        fixture = tempfile.TemporaryDirectory()
        self.addCleanup(fixture.cleanup)
        self.root = Path(fixture.name)
        self.inputs, self.payloads = [], []
        self.campaign = publication.read_campaign(ROOT / "docs/benchmarks/campaign.json")
        self.campaign["scripts_sha"] = "a" * 40
        for platform in publication.PLATFORMS:
            tools = ["rmux"] if platform == "windows" else ["rmux", "tmux"]
            data = {"platform": {"id": platform, "name": platform}, "native_only": True,
                    "git": {"commit": "a" * 40}, "tools": tools,
                    "tool_versions": {"rmux": "rmux 0.11.0"},
                    "operations": [{"id": operation, "metrics": {
                        tool: {"p50_ms": index + 1, "p95_ms": index + 1,
                               "samples_ms": [index + 1]} for index, tool in enumerate(tools)}}
                                   for operation in render.VISIBLE_OPERATION_ORDER]}
            path = self.root / (platform + ".json")
            path.write_text(json.dumps(data), encoding="utf-8")
            self.inputs.append(path)
            self.payloads.append(data)
            self.campaign["inputs"][platform] = {
                "json_sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
                "csv_sha256": hashlib.sha256(render.csv_text(data).encode()).hexdigest()}
        self.metadata = self.root / "campaign.json"
        self.write_metadata()

    def write_metadata(self):
        self.metadata.write_text(json.dumps(self.campaign), encoding="utf-8")

    def test_source_hashes_script_revision_and_binary_version_are_bound(self):
        self.assertEqual(publication.load_campaign(
            self.metadata, self.payloads, self.inputs, render.csv_text), self.campaign)
        for field, value in (("git", {"commit": "b" * 40}),
                             ("tool_versions", {"rmux": "rmux 0.10.0"})):
            changed = copy.deepcopy(self.payloads)
            changed[0][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                publication.load_campaign(self.metadata, changed, self.inputs, render.csv_text)
        self.inputs[0].write_text("{}", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "JSON differs"):
            publication.load_campaign(self.metadata, self.payloads, self.inputs, render.csv_text)

    def test_malformed_metadata_and_changed_csv_are_rejected(self):
        original = copy.deepcopy(self.campaign)
        for field, value in (("version", "0.12.0"), ("scripts_sha", "main"),
                             ("inputs", True), ("inputs", ["linux", "macos", "windows"]),
                             ("unexpected_field", True)):
            with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                self.campaign[field] = value
                self.write_metadata()
                publication.read_campaign(self.metadata)
            self.campaign = copy.deepcopy(original)
        self.campaign["inputs"]["linux"]["csv_sha256"] = "0" * 64
        self.write_metadata()
        with self.assertRaisesRegex(ValueError, "CSV differs"):
            publication.load_campaign(self.metadata, self.payloads, self.inputs, render.csv_text)

    def test_publication_is_reproducible_and_preserves_native_windows(self):
        repo = self.root / "repo"
        for path in ("scripts/bench/render.py", "scripts/bench/publication.py",
                     "docs/rmux-logo-dark.svg", "docs/rmux-logo-light.svg"):
            target = repo / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / path, target)
        metadata = repo / "docs/benchmarks/campaign.json"
        metadata.parent.mkdir(parents=True)
        metadata.write_text(json.dumps(self.campaign), encoding="utf-8")
        command = [sys.executable, "scripts/bench/render.py", *map(str, self.inputs),
                   "--native-only", "--publish-docs", "--campaign", str(metadata),
                   "--output", "docs/benchmarks.md", "--asset-dir", "docs/benchmarks"]
        for options in (command[:-2] + ["--asset-dir", "docs/unlisted"],
                        [item for item in command if item != "--native-only"]):
            result = subprocess.run(options, cwd=repo, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse((repo / "docs/benchmarks.md").exists())
        for _ in range(2):
            result = subprocess.run(command, cwd=repo, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            snapshot = {str(path.relative_to(repo)): path.read_bytes()
                        for path in (repo / "docs").rglob("*") if path.is_file()}
            if _ == 0:
                first = snapshot
            else:
                self.assertEqual(first, snapshot)
        page = (repo / "docs/benchmarks.md").read_text(encoding="utf-8")
        tables = publication.Tables()
        tables.feed(page)
        self.assertEqual(tables.tables[1][0], ["Scenario", "rmux"])
        self.assertIn("hero-v0.11.0-rmux", page)
        self.assertNotIn("MacBook Pro", page)
        self.assertNotIn("pending", page)
        self.assertNotIn("rmux-packages", page)
        self.assertNotIn(".zip", page)
        self.assertNotIn("annexe-", page)
        self.assertNotIn("## Method\n", page)
        self.assertNotIn("## Regenerate", page)
        self.assertIn("## Reproducing", page)
        self.assertIn("## Methodology", page)
        self.assertLess(page.index('<a id="linux">'), page.index("## Reproducing"))
        self.assertIn("RMUX v0.11.0", (metadata.parent / "hero-v0.11.0-rmux-light.svg").read_text())

    def test_committed_tables_match_csv_and_reject_changed_values_or_windows_ratios(self):
        page = (ROOT / "docs/benchmarks.md").read_text(encoding="utf-8")
        directory = ROOT / "docs/benchmarks"
        self.assertEqual(publication.snapshot_errors(ROOT), [])
        changed = page.replace("7.516 ms", "0.001 ms", 1)
        self.assertTrue(publication.table_errors(changed, directory))
        changed = page.replace("2.2x slower", "2.2x faster", 1)
        self.assertTrue(publication.table_errors(changed, directory))
        changed = page.replace('<th align="right">rmux</th></tr>',
                               '<th align="right">rmux</th><th>vs tmux</th></tr>')
        self.assertTrue(publication.table_errors(changed, directory))


if __name__ == "__main__":
    unittest.main()
