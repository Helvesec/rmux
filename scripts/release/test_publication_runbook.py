"""Acceptance coverage for the reusable maintainer publication procedure."""

from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[2]


class PublicationRunbookTest(unittest.TestCase):
    def test_crate_onboarding(self):
        text = (ROOT / "docs/release/publication-runbook.md").read_text(encoding="utf-8")
        section = text.split("## Release publication", 1)[1].split("\n## ", 1)[0]
        procedure = " ".join(section.split())
        with self.subTest(check="new names only"):
            self.assertNotIn("first `rmux-bootstrap` publication", procedure)
            self.assertIn("new crate name", procedure)
            self.assertIn("Trusted Publishing cannot create", procedure)
        with self.subTest(check="authority and receipt before upload"):
            self.assertIn("wait for the stable publication receipt", procedure)
            self.assertIn("defer the whole channel before the first upload", procedure)
        with self.subTest(check="dependency order"):
            self.assertIn("`publish_order` through the last new name", procedure)
            self.assertIn("Never publish a new crate ahead of its workspace dependencies", procedure)
        with self.subTest(check="verify each package before advancing"):
            self.assertRegex(procedure, r"dry-run each package.*?archive hash.*?"
                                        r"publish and redownload it before advancing")
            self.assertIn("Skip an existing version only if its bytes match", procedure)
            self.assertIn("Stop on any mismatch", procedure)
        with self.subTest(check="single writer"):
            self.assertIn("Never run two writers concurrently", procedure)
        with self.subTest(check="handoff"):
            self.assertRegex(procedure, r"Configure Trusted Publishing.*?"
                                        r"revoke the onboarding credential.*?resume the regular writer")

    def test_runbook_is_an_english_procedure_for_any_release(self):
        text = (ROOT / "docs/release/publication-runbook.md").read_text(encoding="utf-8")
        forbidden = (
            r"\bsponsor\b", r"\bD\d+(?:-bis)?\b", r"\bL\d+\.\d+\b",
            r"\b\d{4}-\d{2}-\d{2}\b",
            r"\b\d{1,2}\s+(?:October|November)\b",
            r"\b(?:En attente|répétition|livraison|décision)\b",
            r"\bv?\d+\.\d+\.\d+\b",
        )
        violations = [match.group(0) for pattern in forbidden
                      for match in re.finditer(pattern, text, re.IGNORECASE)]
        self.assertEqual(violations, [], "internal planning escaped into the runbook")
        self.assertIn("maintainer", text)
        self.assertIn("## Candidate rehearsal", text)
        self.assertIn("## Release publication", text)


if __name__ == "__main__":
    unittest.main()
