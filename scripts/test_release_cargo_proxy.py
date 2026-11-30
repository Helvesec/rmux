"""Resolve real Cargo metadata through both rustup and concrete toolchain paths."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts/release'))
import release_sbom


class CargoProxyResolution(unittest.TestCase):
    def test_proxy_and_concrete_cargo_resolve_the_same_locked_graph(self):
        proxy = Path(shutil.which('cargo'))
        concrete = Path(subprocess.check_output(['rustup', 'which', 'cargo'], text=True).strip())
        host = next(line.removeprefix('host: ') for line in subprocess.check_output(
            [str(proxy), '-vV'], text=True).splitlines() if line.startswith('host: '))
        audit = ROOT / 'target/cargo-proxy'
        audit.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=audit) as directory:
            source = Path(directory)
            (source / 'src').mkdir()
            (source / 'src/main.rs').write_text('fn main() {}\n')
            (source / 'Cargo.toml').write_text(
                '[package]\nname="cargo-proxy-fixture"\nversion="0.1.0"\nedition="2021"\n[workspace]\n')
            subprocess.run([str(proxy), 'generate-lockfile', '--offline'], cwd=source, check=True)
            expected = release_sbom.cargo_resolution(source, host, concrete)
            actual = release_sbom.cargo_resolution(source, host, proxy)
            self.assertEqual(actual, expected)
            self.assertEqual(actual[0]['packages'][0]['name'], 'cargo-proxy-fixture')


if __name__ == '__main__':
    unittest.main()
