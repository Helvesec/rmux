"""Exercise the maintained qualification recipe with a real native libtest."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import qualification_campaign as campaign
from qualification_recipe import default_manifest

ROOT = Path(__file__).resolve().parents[1]
METADATA = json.dumps({'workspace_members': ['fixture'], 'packages': [
    {'id': 'fixture', 'name': 'fixture', 'features': {}}]})


class DefaultQualificationPopulation(unittest.TestCase):
    @patch('qualification_recipe.subprocess.check_output', return_value=METADATA)
    def test_default_recipe_executes_every_listed_native_test_without_children(self, metadata):
        audit = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'qualification-fixtures'
        audit.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=audit) as directory:
            source = Path(directory) / 'fixture.rs'
            binary = Path(directory) / ('fixture.exe' if os.name == 'nt' else 'fixture')
            source.write_text('''
#[test] fn ordinary_parent() {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "child_only", "--nocapture"])
        .env("QUALIFICATION_CHILD", "1").status().unwrap();
    assert!(status.success());
}
#[test] #[ignore = "child only"] fn child_only() {
    assert_eq!(std::env::var("QUALIFICATION_CHILD").unwrap(), "1");
}
''')
            subprocess.run([shutil.which('rustc'), '--test', str(source), '-o', str(binary)], check=True)
            manifest = default_manifest(ROOT, 'a' * 40)
            for name in ('workspace',):
                scenario = next(s for s in manifest['scenarios'] if s['id'] == name)
                command = scenario['command']
                flags = command[command.index('--') + 1:]
                if command[:2] == ['cargo', 'test']:
                    native = [str(binary), *flags]
                else:
                    self.assertEqual(command[:3], ['python', 'scripts/qualification_tests.py', 'cargo'])
                    native = [sys.executable, str(ROOT / command[1]), str(binary), '--', *flags]
                listed = subprocess.run(campaign.listing_command(native) if '--' in native
                                        else native + ['--list'], capture_output=True, text=True, check=True)
                result = subprocess.run(native, capture_output=True, text=True, check=True)
                population = campaign.test_population(listed.stdout)
                campaign.check_output(result.stdout + result.stderr, scenario, population)
                self.assertEqual(population, {'ordinary_parent': 1})


    def test_captured_rerun_diagnostics_are_not_outer_results(self):
        audit = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'qualification-fixtures'
        audit.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=audit) as directory:
            source = Path(directory) / 'reruns.rs'
            binary = source.with_suffix('.exe' if os.name == 'nt' else '')
            helper = ROOT / 'tests/support/rerun_exact.rs'
            source.write_text(f'#[path = r"{helper}"] mod test_rerun;\n'
                              '#[test] fn unavailable() { eprintln!("SKIP: unavailable"); }\n')
            subprocess.run([shutil.which('rustc'), '--edition=2021', '--test', str(source),
                            '-o', str(binary)], check=True)
            scenario = {'tests': True, 'command': ['python', 'scripts/qualification_tests.py']}

            def run(*names):
                return subprocess.check_output([str(binary), '--show-output', '--test-threads=1',
                                                '--exact', *names], text=True)

            for parent in ('test_rerun::rerun_of_an_ignored_test_beside_another_fails',
                           'test_rerun::rerun_judged_by_an_earlier_summary_fails'):
                with self.subTest(parent=parent):
                    output = run(parent)
                    self.assertIn('running 2 tests', output)
                    campaign.check_output(output, scenario, {parent: 1})
                    with self.assertRaisesRegex(ValueError, 'population'):
                        campaign.check_output(output, scenario, {'test_rerun::other_rerun_target': 1})

            ordinary = 'test_rerun::other_rerun_target'
            with self.assertRaisesRegex(ValueError, 'skip'):
                campaign.check_output(run(ordinary, 'test_rerun::ignored_rerun_target'),
                                      scenario, {ordinary: 1})
            with self.assertRaisesRegex(ValueError, 'skip'):
                campaign.check_output(run('unavailable'), scenario, {'unavailable': 1})

    def test_outer_report_rejects_missing_duplicate_wrong_and_ignored_results(self):
        scenario = {'tests': True, 'command': ['python', 'scripts/qualification_tests.py']}
        report = ('running 1 test\nsuccesses:\n    ordinary_parent\n'
                  'test result: ok. 1 passed; 0 failed; 0 ignored;\n')
        campaign.check_output(report, scenario, {'ordinary_parent': 1})
        mutants = (
            report.replace('    ordinary_parent\n', ''),
            report.replace('    ordinary_parent\n', '    ordinary_parent\n    ordinary_parent\n'),
            report.replace('ordinary_parent', 'child_only'),
            report.replace('0 ignored', '1 ignored'),
            report.replace('running 1 test\n', ''),
            'SKIP: missing prerequisite\n' + report,
        )
        for mutant in mutants:
            with self.subTest(mutant=mutant), self.assertRaises(ValueError):
                campaign.check_output(mutant, scenario, {'ordinary_parent': 1})

    def test_substring_collision_refuses_to_remove_an_ordinary_native_test(self):
        audit = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'qualification-fixtures'
        audit.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=audit) as directory:
            source = Path(directory) / 'collision.rs'
            binary = Path(directory) / ('collision.exe' if os.name == 'nt' else 'collision')
            source.write_text('#[test] fn child_only_neighbor() {}\n'
                              '#[test] #[ignore] fn child_only() { panic!("child only"); }\n')
            subprocess.run([shutil.which('rustc'), '--test', str(source), '-o', str(binary)], check=True)
            result = subprocess.run([sys.executable, str(ROOT / 'scripts/qualification_tests.py'),
                                     str(binary), '--', '--list'], capture_output=True, text=True)
            self.assertEqual(result.returncode, 2)
            self.assertIn('also removes an ordinary test', result.stderr)


if __name__ == '__main__':
    unittest.main()
