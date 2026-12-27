#!/usr/bin/env python3
"""Fail closed on public snapshots and real consumers, including a depth-one clone.

The public archive carries approved public files and a population projection.
It does not replace the original sealed proof, Git ancestry, or native evidence.
The real population consumer requires the historical blob and both AST pin
commits in HEAD ancestry. Missing bytes and readable non-ancestors have
distinct exact refusals. Public population authority remains deferred to 0.12.
R2 proof consumers require full authentication when their origin is available,
or both exact inherited refusals when it is absent, with canaries in both cases.
No Cargo, terminal server, network fetch, or publication is part of this probe.
"""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
import toml_reader
import pin_proof_publication as publication
import pin_revisions
from provenance_archive import same_projection

PUBLIC_FILES = {
    'payloads/install-unix-archive.sh.txt',
    'payloads/install-windows.ps1.txt',
    'payloads/human-friendly-config.md.txt',
    'payloads/population.json',
}


def git(*argv, cwd=ROOT):
    return subprocess.check_output(['git', '--no-replace-objects', '-C', str(cwd), *argv],
                                   stderr=subprocess.PIPE).decode().strip()


def exit_code(case, result):
    case.assertIs(type(result.returncode), int)
    return result.returncode


def inactive_population_pins(case, archive):
    """Check the published revisions independently of the resolver's rev-list."""
    revisions = json.loads(publication.proof_bytes(ROOT))['revisions']
    case.assertCountEqual([row['function'] for row in revisions], list(pin_revisions.ALLOWED))
    commits = {row['function']: row['pin_commit'] for row in revisions}
    inactive = []
    for name, (_, _, revised) in pin_revisions.ALLOWED.items():
        case.assertEqual(archive['preserved_definitions'][name]['ast_sha256'], revised)
        case.assertRegex(commits[name], r'^[0-9a-f]{40}\Z')
        result = subprocess.run(['git', '--no-replace-objects', '-C', str(ROOT), 'merge-base',
                                 '--is-ancestor', commits[name], 'HEAD'],
                                capture_output=True, text=True, timeout=10)
        code = exit_code(case, result)
        case.assertIn(code, (0, 1), result.stderr)
        case.assertEqual((result.stdout, result.stderr), ('', ''))
        if code == 1:
            inactive.append(name)
    return inactive


def check_r2_authority(case, repository):
    # Inspect availability independently: a validation failure must never select
    # the public exception. Git errors and unexpected object types fail closed.
    origin = publication.ORIGIN
    result = subprocess.run(['git', '--no-replace-objects', '-C', str(repository),
                             'cat-file', '--batch-check=%(objectname) %(objecttype)'],
                            input=origin + '\n', capture_output=True, text=True, timeout=10)
    case.assertEqual(exit_code(case, result), 0, result.stderr)
    case.assertEqual(result.stderr, '')
    case.assertIn(result.stdout, (origin + ' commit\n', origin + ' missing\n'))
    if result.stdout == origin + ' missing\n':
        for reader, diagnostic in (
                (publication.validate, 'R2 publication history unavailable'),
                (pin_revisions.entries, 'R2 proof unreadable: R2 publication history unavailable')):
            with case.assertRaises(ValueError) as rejected:
                reader(repository)
            case.assertIs(type(rejected.exception), ValueError)
            case.assertEqual(str(rejected.exception), diagnostic)
        print('0.11.1 inherited R2 limit: publication validation and pin revisions '
              'gave both exact refusals; authority remains deferred to 0.12', file=sys.stderr)
        return
    case.assertTrue(same_projection(publication.validate(repository), publication.document()),
                    'R2 publication differs')
    # Preserve the original source/blob binding and the frozen pin-chain anchor.
    for name in publication.SOURCES:
        original = subprocess.check_output(['git', '--no-replace-objects', '-C', str(repository),
            'show', origin + ':' + (publication.DIRECTORY / name).as_posix()],
            stderr=subprocess.PIPE, timeout=10)
        case.assertEqual(original, publication.archived_bytes(publication.locator(name), repository))
    path = pin_revisions.CHAIN.as_posix()
    frozen = subprocess.check_output(['git', '--no-replace-objects', '-C', str(repository),
        'show', '3dd786b0b5975d9449993ed1e746d4bf805a14b3:' + path],
        stderr=subprocess.PIPE, timeout=10)
    case.assertEqual((repository / path).read_bytes(), frozen)
    rows = pin_revisions.entries(repository)
    case.assertEqual([row['pin'] for row in rows], list(pin_revisions.ALLOWED))


class PublicCloneTests(unittest.TestCase):
    def test_real_r2_proof_consumers(self):
        check_r2_authority(self, ROOT)

    def test_public_r2_locators_disclose_missing_originals(self):
        policy = json.loads((ROOT / 'scripts/source-inventory/declarations.json').read_bytes())
        for name in publication.SOURCES:
            path = publication.DIRECTORY / name
            with self.subTest(name=name):
                if path.suffix == '.md':
                    text = (ROOT / path).read_text(encoding='utf-8')
                    self.assertIn('commit and blob are absent from the squashed public history', text)
                    self.assertIn('If the historical source is available', text)
                    self.assertNotIn('remains byte-exact in Git history', text)
                    self.assertIn(f'`{publication.ORIGIN}:{path.as_posix()}`', text)
                    locator = json.loads(text.split('```json\n')[1].split('```')[0])
                    self.assertTrue(same_projection(locator, publication.locator(name)), name)
                row = policy['documents'][path.as_posix()]
                self.assertIn('absent from the squashed public history', row['role'])
                self.assertNotIn('retained in Git history', row['role'])

    def test_public_archive_exact_allowlist(self):
        archive = ROOT / 'public-archive'
        manifest = json.loads((archive / 'manifest.json').read_text(encoding='utf-8'))
        self.assertEqual(manifest['schema'], 'rmux-public-archive/1')
        self.assertIs(manifest['qualification'], False)
        self.assertIs(manifest['private_evidence_included'], False)
        self.assertEqual(len(manifest['files']), len(PUBLIC_FILES))
        self.assertEqual({row['path'] for row in manifest['files']}, PUBLIC_FILES)
        actual = {p.relative_to(archive).as_posix() for p in archive.rglob('*') if p.is_file()}
        self.assertEqual(actual, PUBLIC_FILES | {'manifest.json'})
        for row in manifest['files']:
            path = archive / row['path']
            self.assertEqual(path.resolve(), path.absolute())
            raw = path.read_bytes()
            self.assertGreater(len(raw), 0)
            self.assertIs(type(row['bytes']), int, row['path'])
            self.assertEqual(len(raw), row['bytes'])
            self.assertEqual(hashlib.sha256(raw).hexdigest(), row['sha256'])
            self.assertRegex(row['source_git_sha'], r'^[0-9a-f]{40}$')
            self.assertRegex(row['source_blob'], r'^[0-9a-f]{40}$')
            self.assertIsNone(re.search(rb'/home/|/Users/', raw))
            # Match private names anywhere, including inside paths, without publishing them.
            folded = raw.lower()
            for size, digest in (
                (5, 'ef2af8d7a9663b18f3010435cfe4eaf2cb99c961915dd00d87d5f0ea9928ded8'),
                (6, '30efbd01aef4509e2cb25631709951fbbd90927e7cb8e6277ed1c759d8200785'),
                (19, 'aaaad3951eb9f7b188c672015721ededc8e48ccc18b962bc141d5e9cd3912a7b'),
            ):
                self.assertFalse(any(
                    hashlib.sha256(folded[i:i + size]).hexdigest() == digest
                    for i in range(len(folded) - size + 1)
                ))

    def test_candidate_versions_without_cargo(self):
        def load(path):
            with path.open('rb') as stream:
                return toml_reader.load(stream)
        workspace = load(ROOT / 'Cargo.toml')
        version = workspace['workspace']['package']['version']
        self.assertEqual(version, '0.11.1')
        members = [load(ROOT / p / 'Cargo.toml') for p in workspace['workspace']['members']]
        self.assertEqual(len(members), 14)
        names = {m['package']['name'] for m in members}
        requirements = 0
        for member in members:
            declared = member['package']['version']
            if declared != version:
                self.assertTrue(same_projection(declared, {'workspace': True}), declared)
            sections = [member] + list(member.get('target', {}).values())
            for section in sections:
                for kind in ('dependencies', 'build-dependencies', 'dev-dependencies'):
                    for name, dependency in section.get(kind, {}).items():
                        if (isinstance(dependency, dict) and 'path' in dependency
                                and dependency.get('package', name) in names):
                            # Cargo strips path-only dev edges from packages.
                            if kind == 'dev-dependencies' and 'version' not in dependency:
                                continue
                            self.assertEqual(dependency.get('version'), version)
                            requirements += 1
        self.assertGreater(requirements, 0)
        for name in ('Cargo.lock', 'scripts/fuzz/Cargo.lock'):
            packages = [p for p in load(ROOT / name)['package']
                        if p['name'] in names and 'source' not in p]
            self.assertTrue(packages, name)
            self.assertTrue(all(p['version'] == version for p in packages), name)
        self.assertIn('version: "0.11.1"', (ROOT / 'snap/snapcraft.yaml').read_text())
        self.assertIn('version="0.11.1.0"', (ROOT / 'resources/windows/rmux.exe.manifest').read_text())
        self.assertIn('"RMUX 0.11.1"', (ROOT / 'docs/man/rmux.1').read_text())
        checked = subprocess.run([sys.executable, '-B', 'scripts/check-changelog-release.py'],
                                 cwd=ROOT, capture_output=True, text=True)
        self.assertEqual(exit_code(self, checked), 0, checked.stdout + checked.stderr)

    def test_historical_0110_fixture_stays_frozen(self):
        fixture = ROOT / 'tests/fixtures/release-history-0.11.0'
        binding = json.loads((fixture / 'source.json').read_text())
        self.assertEqual(binding['source_commit'], '8277c3ef80718dd73b2037fec99401950e4d206b')
        self.assertEqual(binding['release'], '0.11.0')
        self.assertEqual(set(binding['files']), {'Cargo.toml', 'CHANGELOG'})
        for name, digest in binding['files'].items():
            self.assertEqual(hashlib.sha256((fixture / name).read_bytes()).hexdigest(), digest)
        with (fixture / 'Cargo.toml').open('rb') as stream:
            self.assertEqual(toml_reader.load(stream)['workspace']['package']['version'], '0.11.0')
        changelog = (fixture / 'CHANGELOG').read_text()
        self.assertEqual(re.findall(r'^## (.+)$', changelog, re.M)[0], '0.11.0')
        self.assertIn('wire version 9', changelog.split('\n## 0.10.0\n')[0])

    def test_real_benchmark_population_consumer(self):
        sys.path.insert(0, str(ROOT / 'scripts/bench'))
        spec = importlib.util.spec_from_file_location('public_clone_qualification',
                                                     ROOT / 'scripts/bench/qualification.py')
        consumer = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(consumer)
        # Select the contract independently of the consumer's outcome. Git errors
        # and unexpected object types must never become the inherited exception.
        archive = json.loads((ROOT / 'benches/perf/qualification/population.json').read_text())
        self.assertIs(type(archive['schema']), int)
        self.assertEqual(archive['schema'], 1)
        for key in ('historical_source', 'previous_population'):
            self.assertIs(type(archive[key]['bytes']), int, key)
        blob = archive['historical_source']['git_blob']
        result = subprocess.run(['git', '--no-replace-objects', '-C', str(ROOT),
                                 'cat-file', '--batch-check=%(objectname) %(objecttype)'],
                                input=blob + '\n', capture_output=True, text=True, timeout=10)
        self.assertEqual(exit_code(self, result), 0, result.stderr)
        self.assertEqual(result.stderr, '')
        self.assertIn(result.stdout, (blob + ' blob\n', blob + ' missing\n'))
        if result.stdout == blob + ' missing\n':
            diagnostic = 'historical Git size differs or is unavailable'
        else:
            inactive = inactive_population_pins(self, archive)
            if not inactive:
                population = consumer.population()
                archived = json.loads((ROOT / 'public-archive/payloads/population.json').read_text())
                self.assertIs(type(population.get('schema')), int)
                self.assertIs(type(archived.get('schema')), int)
                for key in ('schema', 'operations', 'public_operations', 'tools', 'preserved_definitions'):
                    self.assertIn(key, population)
                    self.assertIn(key, archived)
                    self.assertTrue(same_projection(archive[key], archived[key]), key)
                    self.assertTrue(same_projection(population[key], archived[key]), key)
                self.assertEqual(len(population['operations']), 33)
                self.assertEqual(len(population['public_operations']), 10)
                self.assertEqual(len(population['preserved_definitions']), 105)
                return
            diagnostic = ('public historical projection differs: undeclared or stale AST revision '
                          '(pin commits outside HEAD ancestry: ' + ', '.join(inactive) + ')')
        with self.assertRaises(consumer.QualificationError) as rejected:
            consumer.population()
        self.assertIs(type(rejected.exception), consumer.QualificationError)
        self.assertEqual(str(rejected.exception), 'invalid population archive: ' + diagnostic)
        print('0.11.1 inherited population limit: ' + str(rejected.exception), file=sys.stderr)

    def test_real_document_gate(self):
        checked = subprocess.run([sys.executable, '-B', 'scripts/release_docs_allowlist.py'],
                                 cwd=ROOT, capture_output=True, text=True)
        self.assertEqual(exit_code(self, checked), 0, checked.stdout + checked.stderr)

    def test_document_witness_canaries(self):
        def gate():
            return subprocess.run([sys.executable, '-B', 'scripts/release_docs_allowlist.py'],
                                  cwd=ROOT, capture_output=True, text=True)
        control = gate()
        self.assertEqual(exit_code(self, control), 0, control.stdout + control.stderr)
        manifest_path = ROOT / 'public-archive/manifest.json'
        original = manifest_path.read_bytes()
        manifest = json.loads(original)
        payload = ROOT / 'public-archive/payloads/install-unix-archive.sh.txt'
        payload_bytes = payload.read_bytes()
        policy_path = ROOT / '.github/release/docs-allowlist.json'
        policy_bytes = policy_path.read_bytes()
        cases = []
        for field, replacement in (('source_git_sha', 'f' * 40),
                                   ('source_blob', '0' * 40),
                                   ('source_path', 'scripts/not-the-guide.sh'),
                                   ('sha256', '0' * 64), ('bytes', 1)):
            changed = json.loads(original)
            changed['files'][0][field] = replacement
            cases.append((field, changed))
        for mode in ('corrupt', 'missing', 'extra'):
            changed = json.loads(original)
            objects = changed['guide_source_objects']
            oid = next(iter(objects))
            if mode == 'corrupt':
                objects[oid]['hex'] += '00'
            elif mode == 'missing':
                del objects[oid]
            else:
                objects['0' * 40] = {'kind': 'tree', 'hex': '00'}
            cases.append(('object-' + mode, changed))
        try:
            for name, changed in cases:
                with self.subTest(mutation=name):
                    manifest_path.write_text(json.dumps(changed))
                    rejected = gate()
                    self.assertNotEqual(exit_code(self, rejected), 0, rejected.stdout + rejected.stderr)
                    self.assertIn('public guide', rejected.stderr)
            # A resealed manifest cannot authorize different source bytes.
            changed = json.loads(original)
            altered = payload_bytes + b'\n# altered public snapshot\n'
            changed['files'][0].update(bytes=len(altered), sha256=hashlib.sha256(altered).hexdigest(),
                                       source_blob=hashlib.sha1(
                                           f'blob {len(altered)}\0'.encode() + altered).hexdigest())
            manifest_path.write_text(json.dumps(changed))
            payload.write_bytes(altered)
            rejected = gate()
            self.assertNotEqual(exit_code(self, rejected), 0, rejected.stdout + rejected.stderr)
            self.assertIn('public guide source binding differs', rejected.stderr)
            manifest_path.write_bytes(original)
            payload.write_bytes(payload_bytes)
            policy = json.loads(policy_bytes)
            policy['external_guides']['unix_installation']['source_ref'] = 'f' * 40
            policy_path.write_text(json.dumps(policy))
            rejected = gate()
            self.assertNotEqual(exit_code(self, rejected), 0, rejected.stdout + rejected.stderr)
            self.assertIn('f' * 40, rejected.stderr)
        finally:
            manifest_path.write_bytes(original)
            payload.write_bytes(payload_bytes)
            policy_path.write_bytes(policy_bytes)
        restored = gate()
        self.assertEqual(exit_code(self, restored), 0, restored.stdout + restored.stderr)


class CandidateVersionTests(unittest.TestCase):
    def check_dependency(self, kind, target, renamed, requirement):
        """Exercise the real version probe with one substituted manifest edge."""
        load = toml_reader.load

        def substituted(stream):
            manifest = load(stream)
            if Path(stream.name) == ROOT / 'crates/rmux-server/Cargo.toml':
                section = manifest if target is None else manifest.setdefault(
                    'target', {}).setdefault(target, {})
                dependency = {'path': '../rmux-client'}
                name = 'rmux-client'
                if renamed:
                    name = 'client-alias'
                    dependency['package'] = 'rmux-client'
                if requirement is not None:
                    dependency['version'] = requirement
                dependencies = section.setdefault(kind, {})
                if name in dependencies:
                    # Negative cases expect AssertionError only from the probe.
                    raise ValueError(f'cannot replace real {kind} entry {name} for {target}')
                dependencies[name] = dependency
            return manifest

        with patch.object(toml_reader, 'load', side_effect=substituted):
            case = PublicCloneTests('test_candidate_versions_without_cargo')
            case.test_candidate_versions_without_cargo()

    def test_path_only_dev_dependencies_are_allowed(self):
        for target in (None, 'cfg(unix)', 'cfg(windows)'):
            for renamed in (False, True):
                with self.subTest(target=target, renamed=renamed):
                    self.check_dependency('dev-dependencies', target, renamed, None)

    def test_production_and_build_dependencies_require_versions(self):
        for kind in ('dependencies', 'build-dependencies'):
            for target in (None, 'cfg(unix)', 'cfg(windows)'):
                for renamed in (False, True):
                    with self.subTest(kind=kind, target=target, renamed=renamed), \
                            self.assertRaises(AssertionError):
                        self.check_dependency(kind, target, renamed, None)

    def test_explicit_versions_are_checked_for_every_kind(self):
        for kind in ('dependencies', 'build-dependencies', 'dev-dependencies'):
            for target in (None, 'cfg(unix)', 'cfg(windows)'):
                for renamed in (False, True):
                    for requirement in ('0.10.0', '*', ''):
                        with self.subTest(kind=kind, target=target, renamed=renamed,
                                          requirement=requirement), \
                                self.assertRaises(AssertionError):
                            self.check_dependency(kind, target, renamed, requirement)

    def test_matching_versions_are_allowed_for_every_kind(self):
        for kind in ('dependencies', 'build-dependencies', 'dev-dependencies'):
            for target in (None, 'cfg(unix)', 'cfg(windows)'):
                for renamed in (False, True):
                    with self.subTest(kind=kind, target=target, renamed=renamed):
                        self.check_dependency(kind, target, renamed, '0.11.1')


class R2RefusalTests(unittest.TestCase):
    def run_check(self, available=False, publication_reader=None, revision_reader=None,
                  git_result=None):
        origin = publication.ORIGIN
        result = git_result or subprocess.CompletedProcess(
            [], 0, origin + (' commit\n' if available else ' missing\n'), '')
        first = publication_reader or Mock(side_effect=ValueError('R2 publication history unavailable'))
        second = revision_reader or Mock(side_effect=ValueError(
            'R2 proof unreadable: R2 publication history unavailable'))
        with patch.object(subprocess, 'run', return_value=result), \
                patch.object(publication, 'validate', first), \
                patch.object(pin_revisions, 'entries', second):
            check_r2_authority(self, ROOT)
        first.assert_called_once_with(ROOT)
        second.assert_called_once_with(ROOT)

    def test_absent_origin_requires_both_exact_refusals(self):
        self.run_check()

    def test_absent_origin_rejects_success(self):
        for slot in ('publication_reader', 'revision_reader'):
            for value in (None, publication.document(), []):
                with self.subTest(reader=slot, value=value), self.assertRaises(AssertionError):
                    self.run_check(**{slot: Mock(return_value=value)})

    def test_absent_origin_rejects_other_diagnostics(self):
        for slot, exact in (
                ('publication_reader', 'R2 publication history unavailable'),
                ('revision_reader', 'R2 proof unreadable: R2 publication history unavailable')):
            for diagnostic in ('', exact + '\n', exact + ' extra', 'prefix ' + exact,
                               'historical Git size differs or is unavailable',
                               'R2 publication chain altered or removed'):
                with self.subTest(reader=slot, diagnostic=diagnostic), \
                        self.assertRaises(AssertionError):
                    self.run_check(**{slot: Mock(side_effect=ValueError(diagnostic))})

    def test_absent_origin_rejects_other_exception_types(self):
        class OtherValueError(ValueError):
            pass
        for slot, exact in (
                ('publication_reader', 'R2 publication history unavailable'),
                ('revision_reader', 'R2 proof unreadable: R2 publication history unavailable')):
            for kind in (RuntimeError, OSError, ImportError, OtherValueError):
                expected = AssertionError if kind is OtherValueError else kind
                with self.subTest(reader=slot, kind=kind), self.assertRaises(expected):
                    self.run_check(**{slot: Mock(side_effect=kind(exact))})

    def test_present_origin_never_accepts_the_public_refusal(self):
        with self.assertRaisesRegex(ValueError, '^R2 publication history unavailable$'):
            self.run_check(available=True)

    def test_present_origin_requires_the_full_pin_consumer(self):
        rows = [{'pin': name} for name in pin_revisions.ALLOWED]
        frozen = (ROOT / pin_revisions.CHAIN).read_bytes()
        for reader in (Mock(return_value=rows), Mock(return_value=[]), Mock(side_effect=ValueError(
                'R2 proof unreadable: R2 publication history unavailable'))):
            # Only exercise branch selection here; the real-source test above
            # authenticates the unchanged original bytes and anchor without mocks.
            with self.subTest(reader=reader), \
                    patch.object(publication, 'archived_bytes', return_value=b'original'), \
                    patch.object(subprocess, 'check_output',
                                 side_effect=[b'original'] * len(publication.SOURCES) + [frozen]):
                kwargs = dict(available=True, publication_reader=Mock(return_value=publication.document()),
                              revision_reader=reader)
                if reader.side_effect is not None:
                    with self.assertRaisesRegex(ValueError, '^R2 proof unreadable: '
                                                'R2 publication history unavailable$'):
                        self.run_check(**kwargs)
                elif reader.return_value == []:
                    with self.assertRaises(AssertionError):
                        self.run_check(**kwargs)
                else:
                    self.run_check(**kwargs)

    def test_git_failures_and_wrong_object_types_are_not_absence(self):
        origin = publication.ORIGIN
        for code, output, error in ((128, '', 'not a repository'), (0, '', ''),
                                    (0, origin + ' blob\n', ''),
                                    (0, origin + ' missing\n', 'object store error')):
            with self.subTest(code=code, output=output, error=error), \
                    self.assertRaises(AssertionError):
                self.run_check(git_result=subprocess.CompletedProcess([], code, output, error))


class R2PublicFixtureTests(unittest.TestCase):
    def setUp(self):
        audit = ROOT / '.rmux-audit/public-r2-tests'
        audit.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=audit)
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        # Only the public locators and revision chain; no originals, alternates,
        # source refs, fetch or private history enter this independent fixture.
        for path in (publication.CHAIN, pin_revisions.CHAIN,
                     *(publication.DIRECTORY / name for name in publication.SOURCES)):
            target = self.root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes((ROOT / path).read_bytes())
        for argv in (('init', '-q'), ('add', '.'),
                     ('-c', 'user.name=Public fixture', '-c', 'user.email=fixture@example.invalid',
                      '-c', 'commit.gpgsign=false', '-c', 'core.hooksPath=' + os.devnull,
                      'commit', '-qm', 'Public R2 locators only')):
            subprocess.run(['git', '-C', str(self.root), *argv], check=True,
                           capture_output=True, timeout=10)

    def test_real_absent_origin_requires_exact_refusals(self):
        check_r2_authority(self, self.root)

    def test_r2_locator_sets_are_exact_and_never_replace_the_originals(self):
        for public in (True, False):
            directory = self.root / publication.DIRECTORY
            for name in publication.SOURCES:
                raw = publication.publication(name, public=public)
                if public:
                    self.assertEqual((directory / name).read_bytes(), raw)
                else:
                    (directory / name).write_bytes(raw)
            check_r2_authority(self, self.root)
            for name in publication.SOURCES:
                path = directory / name
                original = path.read_bytes()
                mutations = [original + b'changed']
                if path.suffix == '.md':
                    mutations.append(publication.publication(name, public=not public))
                for changed in mutations:
                    path.write_bytes(changed)
                    with self.assertRaisesRegex(ValueError, 'differs from declared locator'):
                        publication.validate(self.root)
                path.write_bytes(original)

    def test_real_publication_chain_canaries_block_the_bounded_refusal(self):
        path = self.root / publication.CHAIN
        original = path.read_bytes()
        for raw in (None, b'{}', original.replace(b'"entries":', b'"entries": [], "entries":', 1)):
            with self.subTest(mutation=raw):
                if raw is None:
                    path.unlink()
                else:
                    path.write_bytes(raw)
                with self.assertRaises(AssertionError):
                    check_r2_authority(self, self.root)
                path.write_bytes(original)
        check_r2_authority(self, self.root)

    def test_real_pin_chain_canaries_block_the_bounded_refusal(self):
        path = self.root / pin_revisions.CHAIN
        original = path.read_bytes()
        for field, replacement in (('pin', 'unapproved'), ('sha256', '0' * 64),
                                   ('attribution', 'other reviewer'), ('proof', {})):
            with self.subTest(field=field):
                value = json.loads(original)
                value['entries'][0][field] = replacement
                path.write_text(json.dumps(value), encoding='utf-8')
                with self.assertRaises(AssertionError):
                    check_r2_authority(self, self.root)
                path.write_bytes(original)
        check_r2_authority(self, self.root)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--depth1', action='store_true', help='clone local HEAD with depth one')
    parser.add_argument('--probe-dir', type=Path, help='new durable clone directory, required with --depth1')
    args = parser.parse_args()
    if args.depth1:
        if args.probe_dir is None or args.probe_dir.exists():
            parser.error('--depth1 requires an absent --probe-dir')
        if git('status', '--porcelain', '--untracked-files=normal'):
            parser.error('commit the candidate before cloning')
        destination = args.probe_dir.absolute()
        expected = git('rev-parse', 'HEAD')
        environment = dict(os.environ, PYTHONDONTWRITEBYTECODE='1',
                           GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull,
                           GIT_TERMINAL_PROMPT='0')
        for key in list(environment):
            if key.startswith('GIT_') and key not in (
                    'GIT_CONFIG_NOSYSTEM', 'GIT_CONFIG_GLOBAL', 'GIT_TERMINAL_PROMPT'):
                environment.pop(key)
        for key in ('RMUX', 'RMUX_PANE', 'TMUX', 'TMUX_PANE'):
            environment.pop(key, None)
        subprocess.run(['git', '-c', 'core.hooksPath=' + os.devnull, 'clone', '--quiet',
                        '--depth=1', '--no-local', '--single-branch', '--no-tags',
                        ROOT.as_uri(), str(destination)], env=environment, check=True)
        def cloned_git(*argv):
            return subprocess.check_output(['git', '-C', str(destination), *argv],
                                           env=environment, text=True).strip()
        assert cloned_git('rev-parse', 'HEAD') == expected
        assert cloned_git('rev-parse', '--is-shallow-repository') == 'true'
        assert cloned_git('rev-list', '--count', 'HEAD') == '1'
        assert not (destination / '.git/objects/info/alternates').exists()
        print(json.dumps(dict(source_sha=expected, clone_sha=cloned_git('rev-parse', 'HEAD'),
                              shallow=True, commits=1, alternates=False)), flush=True)
        return subprocess.run([sys.executable, '-B', str(destination / 'scripts/test_public_clone.py')],
                              cwd=destination, env=environment).returncode
    if args.probe_dir is not None:
        parser.error('--probe-dir requires --depth1')
    result = unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(
        unittest.defaultTestLoader.loadTestsFromTestCase(case)
        for case in (PublicCloneTests, CandidateVersionTests, R2RefusalTests, R2PublicFixtureTests)))
    return 0 if result.wasSuccessful() else 1


if __name__ == '__main__':
    raise SystemExit(main())
