"""Check release documentation, upgrade instructions and publication links."""

from pathlib import Path
import json
import os
import re
import shlex
import subprocess
import tempfile
import textwrap
import unittest
from urllib.parse import unquote, urlsplit

from toml_reader import loads


ROOT = Path(__file__).resolve().parent.parent
NOTES = ROOT / "docs/release/0.11.0.md"
GUIDE = ROOT / "docs/migration/0.10-to-0.11.md"
SDK_GUIDES = {
    "crates/rmux-sdk/README.md": ("rmux-sdk",),
    "docs/scripting-sdk.md": ("rmux-sdk",),
    "crates/ratatui-rmux/README.md": ("ratatui-rmux", "rmux-sdk"),
}


def published_version():
    policy = json.loads((ROOT / ".github/release/docs-allowlist.json").read_text())
    return policy["release"]["url"].rsplit("/v", 1)[1]


class ReleaseMigrationDocs(unittest.TestCase):
    def test_upgrade_instructions_do_not_require_a_separate_guide(self):
        self.assertFalse(GUIDE.exists())
        for path in [ROOT / "README.md", *sorted((ROOT / "docs").rglob("*.md"))]:
            with self.subTest(document=path.relative_to(ROOT)):
                self.assertNotIn("migration/0.10-to-0.11.md", path.read_text(encoding="utf-8"))
        windows = (ROOT / "docs/windows.md").read_text(encoding="utf-8")
        self.assertIn("](release/0.11.1.md#before-upgrading)", windows)
        self.assertIn("## Before Upgrading", (ROOT / "docs/release/0.11.1.md").read_text(encoding="utf-8"))

    def test_readmes_link_the_published_release_and_matching_sdk(self):
        version = published_version()
        channels = {
            "Homebrew Core": "https://formulae.brew.sh/formula/rmux",
            "WinGet": f"https://github.com/microsoft/winget-pkgs/tree/master/manifests/h/Helvesec/RMUX/{version}",
            "Chocolatey": f"https://community.chocolatey.org/packages/rmux/{version}",
        }
        for path in [ROOT / "README.md", *sorted((ROOT / "docs/i18n").glob("README.*.md"))]:
            with self.subTest(document=path.relative_to(ROOT)):
                text = path.read_text(encoding="utf-8")
                commands = re.findall(r"^cargo add [^\n]*rmux-sdk[^\n]*$", text, re.M)
                self.assertEqual([shlex.split(line) for line in commands],
                                 [["cargo", "add", "rmux-sdk@0.11.1"]])
                self.assertIn("releases/tag/v0.11.1", text)
                self.assertIn("rmux-0.11.1-informational.svg", text)
                self.assertNotIn("rmux-0.11.0-informational.svg", text)
                for name, url in channels.items():
                    self.assertIn(f"[{name}]({url}) ({version})", text)
                self.assertIn("`brew install rmux`", text)

    def test_sdk_install_examples_select_the_matching_version(self):
        checkout = r"C:\src\review\rmux"
        for guide, crates in SDK_GUIDES.items():
            text = (ROOT / guide).read_text(encoding="utf-8")
            block = text.split("```toml\n", 1)[1].split("```", 1)[0]
            for crate in crates:
                with self.subTest(document=guide, crate=crate):
                    example = loads(block.replace("/path/to/rmux", checkout))
                    dependency = example["dependencies"][crate]
                    manifest = (ROOT / "crates" / crate / "Cargo.toml").read_text(encoding="utf-8")
                    version = loads(manifest)["package"]["version"]
                    if guide == "docs/scripting-sdk.md":
                        self.assertEqual(dependency, published_version())
                        continue
                    self.assertIsInstance(dependency, dict, "the source guide must select its checkout")
                    self.assertEqual(dependency["version"], version)
                    self.assertEqual(dependency["path"], f"{checkout}/crates/{crate}")

    def test_sdk_windows_checkout_and_registry_switch(self):
        checkout = "C:/src/team's/rmux"
        for guide, crates in SDK_GUIDES.items():
            text = (ROOT / guide).read_text(encoding="utf-8")
            with self.subTest(document=guide, source="checkout"):
                blocks = re.findall(r"```toml\n(.*?)\n```", text, re.S)
                example = next((block for block in blocks if checkout in block), None)
                self.assertIsNotNone(example, "missing Windows path with an apostrophe")
                dependencies = loads(example)["dependencies"]
                for crate in crates:
                    manifest = (ROOT / "crates" / crate / "Cargo.toml").read_text(encoding="utf-8")
                    self.assertEqual(dependencies[crate]["path"], f"{checkout}/crates/{crate}")
                    self.assertEqual(dependencies[crate]["version"], loads(manifest)["package"]["version"])
            with self.subTest(document=guide, source="registry"):
                paragraphs = [" ".join(p.split()) for p in text.split("\n\n") if "crates.io" in p]
                self.assertTrue(any("published" in p and "remove `path`" in p and "keep `version`" in p
                                    for p in paragraphs), "missing checkout-to-registry instructions")

    def test_uninstall_example_names_the_matching_windows_archive(self):
        guide = (ROOT / "docs/windows.md").read_text(encoding="utf-8")
        example = next(line for line in guide.splitlines() if " -Uninstall " in line)
        self.assertTrue(example.startswith(r"& .\install.ps1 -Uninstall "))
        version = published_version()
        self.assertRegex(example, rf"-PreviousPackageRoot '[^']*\\rmux-{re.escape(version)}-windows-x86_64'")

    def test_readme_local_links_assets_and_explicit_anchors_resolve(self):
        for path in [ROOT / "README.md", *sorted((ROOT / "docs/i18n").glob("README.*.md"))]:
            text = path.read_text(encoding="utf-8")
            destinations = re.findall(r'\b(?:href|src|srcset)="([^"]+)"', text)
            destinations += re.findall(r"\]\(([^)]+)\)", text)
            for destination in destinations:
                with self.subTest(document=path.relative_to(ROOT), link=destination):
                    url = urlsplit(destination)
                    if url.scheme or url.netloc:
                        continue
                    if url.path:
                        target = (path.parent / unquote(url.path)).resolve()
                        self.assertTrue(target.is_relative_to(ROOT) and target.is_file(), destination)
                    elif url.fragment:
                        self.assertIn(f'id="{url.fragment}"', text)

    def test_published_notes_keep_user_changes_not_internal_review_prose(self):
        text = NOTES.read_text(encoding="utf-8")
        self.assertNotIn("Draft", text)
        self.assertNotRegex(text, r"[0-9a-f]{40}")
        for phrase in ("Candidate reference", "qualification run", "source inspection",
                       "production lines", "No performance claim"):
            self.assertNotIn(phrase, text)
        for heading in ("Before Upgrading", "What's New", "Fixes", "Known Limitations",
                        "Install", "Thanks"):
            self.assertIn("## " + heading, text)

    def test_release_notes_links_resolve_before_tagging(self):
        documents = sorted((ROOT / "docs/release").glob("*.md"))
        self.assertTrue(documents, "versioned release notes must exist")
        for path in documents:
            text = path.read_text(encoding="utf-8")
            inline = re.findall(r"!?\[[^\]\n]*\]\(\s*(<[^>\n]*>|[^\s)]*)", text)
            references = re.findall(r"^ {0,3}\[[^\]\n]+\]:\s*(<[^>\n]*>|\S+)",
                                    text, re.M)
            for destination in inline + references:
                link = destination.removeprefix("<").removesuffix(">")
                with self.subTest(document=path.name, link=link):
                    if link.startswith("../../") and link in inline:
                        target = (path.parent / link.partition("#")[0]).resolve()
                        self.assertTrue(target.is_relative_to(ROOT) and target.is_file(), link)
                        continue
                    self.assertTrue(link.startswith("#") or
                                    re.match(r"[A-Za-z][A-Za-z0-9+.-]*:", link),
                                    f"release link has no scheme: {link}")
                    repository = "https://github.com/Helvesec/rmux/blob/"
                    if link.startswith(repository):
                        version = repository + "v" + path.stem + "/"
                        self.assertTrue(link.startswith(version),
                                        f"release link must use its version tag: {link}")
                        target = ROOT / link.removeprefix(version).split("#", 1)[0]
                        self.assertTrue(target.is_file(), f"broken release link: {link}")

    def test_publication_only_rewrites_links_in_versioned_notes(self):
        workflow = (ROOT / ".github/workflows/release-github-publish.yml").read_text()
        self.assertIn("ref: ${{ inputs.expected_source_sha }}", workflow)
        publish = workflow.split("      - id: publish\n", 1)[1]
        self.assertIn("NOTES_SOURCE_SHA: ${{ inputs.expected_source_sha }}", publish)
        self.assertIn('--notes-file "$root/release-notes.md"', publish)
        # Execute only local preparation, stopping before the publisher command.
        prepare = textwrap.dedent(publish.split("        run: |\n", 1)[1]
                                  .split("          python3 scripts/release/", 1)[0])
        notes = NOTES.read_bytes()
        for release, run, sha, document, success in (
            ("v0.11.0", "4242", "a" * 40, True, True),
            ("v0.11.0-rc.1", "5252", "b" * 40, True, True),
            ("v0.12.0", "4242", "a" * 40, True, False),
            ("v0.11.0", "4242", "a" * 40, False, False),
        ):
            with self.subTest(release=release, document=document):
                with tempfile.TemporaryDirectory() as directory:
                    fixture = Path(directory)
                    root = fixture / "rmux-publication"
                    for folder, filename in (
                        ("authorization", "promotion-authorization-predicate.json"),
                        ("authorization", "SHA256SUMS.sigstore.json"),
                        ("envelope", "promotion-authorization-envelope.json"),
                    ):
                        target = root / folder / filename
                        target.parent.mkdir(parents=True, exist_ok=True)
                        target.write_text("{}")
                    (root / "release-assets").mkdir()
                    if document:
                        target = fixture / "docs/release/0.11.0.md"
                        target.parent.mkdir(parents=True)
                        target.write_bytes(notes)
                    values = {"inputs.release_ref": release,
                              "inputs.candidate_run_id": run,
                              "inputs.expected_source_sha": sha,
                              "github.server_url": "https://github.com",
                              "github.repository": "Helvesec/rmux"}
                    script = prepare
                    for key, value in values.items():
                        script = script.replace("${{ " + key + " }}", value)
                    self.assertNotIn("${{", script)
                    result = subprocess.run(
                        ["bash", "-c", script], cwd=fixture,
                        env={**os.environ, "RUNNER_TEMP": directory, "NOTES_SOURCE_SHA": sha},
                        capture_output=True, text=True, timeout=10,
                    )
                    if not success:
                        self.assertNotEqual(result.returncode, 0)
                        continue
                    self.assertEqual(result.returncode, 0, result.stderr)
                    published = (root / "release-notes.md").read_bytes()
                    prefix = f"](https://github.com/Helvesec/rmux/blob/{sha}/".encode()
                    rendered = notes.replace(b"](../../", prefix)
                    self.assertEqual(published, rendered)
                    self.assertIn(prefix + b"SECURITY.md#verifying-releases)", published)
                    self.assertNotIn(b"](../../", published)

    def test_upgrade_preserves_shutdown_warning_matching_versions_and_rollback(self):
        text = NOTES.read_text(encoding="utf-8")
        upgrade = text.split("## Before Upgrading\n", 1)[1].split("\n## ", 1)[0]
        prose = " ".join(upgrade.split())
        for required in ("0.10 and 0.11 clients and daemons cannot connect",
                         "Save your work before stopping", "ends its sessions",
                         "programs running inside them", "Use your old client",
                         "`-L` or `-S`", "`rmux-sdk` together to 0.11.0",
                         "reinstall the complete 0.10 package",
                         "does not restore the old sessions"):
            self.assertIn(required, prose)
        self.assertLess(upgrade.index("Save your"), upgrade.index("rmux kill-server"))
        self.assertEqual(re.findall(r"```sh\n(.*?)\n```", upgrade, re.S), ["rmux kill-server"])
        for required in ("Ratatui 0.29", "Ratatui 0.30", "Exited", "Closed",
                         "#238", "#254", "#259", "experimental", "loopback"):
            self.assertIn(required, text)


if __name__ == "__main__":
    unittest.main()
