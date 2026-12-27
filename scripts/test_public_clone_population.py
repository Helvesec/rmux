#!/usr/bin/env python3
"""Check public population qualification against blob availability and pin ancestry."""
import contextlib
import copy
import io
import json
from pathlib import Path
import subprocess
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import pin_revisions
import provenance_archive
import test_public_clone as probe


DIAGNOSTIC = 'invalid population archive: historical Git size differs or is unavailable'
INACTIVE = ('invalid population archive: public historical projection differs: '
            'undeclared or stale AST revision (pin commits outside HEAD ancestry: '
            'relative_or_string, screen_cleanup)')


class QualificationError(RuntimeError):
    pass


@contextlib.contextmanager
def substituted_text(target, text):
    """Exercise the real probe without touching the published files."""
    read = Path.read_text

    def substitute(path, *args, **kwargs):
        return text if path == target else read(path, *args, **kwargs)

    with patch.object(Path, 'read_text', substitute):
        yield


class PublicMetadataTests(unittest.TestCase):
    def test_each_payload_size_requires_an_integer(self):
        path = probe.ROOT / 'public-archive/manifest.json'
        manifest = json.loads(path.read_bytes())
        for row in manifest['files']:
            size = row['bytes']
            row['bytes'] = float(size)
            with self.subTest(payload=row['path']), substituted_text(path, json.dumps(manifest)), \
                    self.assertRaises(AssertionError):
                probe.PublicCloneTests().test_public_archive_exact_allowlist()
            row['bytes'] = size

    def test_markdown_locator_size_requires_an_integer(self):
        for name, source in probe.publication.SOURCES.items():
            path = probe.ROOT / probe.publication.DIRECTORY / name
            if path.suffix == '.md':
                text = path.read_text()
                field = f'"bytes": {source["bytes"]}'
                self.assertIn(field, text)
                with self.subTest(name=name), substituted_text(path, text.replace(field, field + '.0')), \
                        self.assertRaises(AssertionError):
                    probe.PublicCloneTests().test_public_r2_locators_disclose_missing_originals()

    def test_r2_reader_cannot_return_float_sizes(self):
        document = probe.publication.document()
        source = document['entries'][0]['artifacts'][0]['source']
        source['bytes'] = float(source['bytes'])
        rows = [{'pin': name} for name in pin_revisions.ALLOWED]
        frozen = (probe.ROOT / pin_revisions.CHAIN).read_bytes()
        with patch.object(probe.publication, 'archived_bytes', return_value=b'original'), \
                patch.object(subprocess, 'check_output',
                             side_effect=[b'original'] * len(probe.publication.SOURCES) + [frozen]), \
                self.assertRaises(AssertionError):
            probe.R2RefusalTests().run_check(available=True, publication_reader=Mock(return_value=document),
                                             revision_reader=Mock(return_value=rows))

    def test_r2_requires_integral_sizes_in_current_and_prior_chain(self):
        path = probe.ROOT / probe.publication.CHAIN
        good = path.read_bytes()
        changed = json.loads(good)
        source = changed['entries'][0]['artifacts'][0]['source']
        source['bytes'] = float(source['bytes'])
        bad = json.dumps(changed).encode()
        for current, prior, message in ((bad, good, 'chain altered'), (good, bad, 'history rewritten')):
            with self.subTest(message=message), patch.object(probe.publication, '_local', return_value=current), \
                    patch.object(probe.publication, '_history', return_value=[b'fixture']), \
                    patch.object(probe.publication, '_git', return_value=prior), \
                    self.assertRaisesRegex(ValueError, message):
                probe.publication.validate(probe.ROOT)

    def test_r2_git_status_requires_an_integer(self):
        missing = probe.publication.ORIGIN + ' missing\n'
        with self.assertRaises(AssertionError):
            probe.R2RefusalTests().run_check(git_result=subprocess.CompletedProcess([], False, missing, ''))

    def test_integer_cannot_authorize_workspace_inheritance(self):
        load = probe.toml_reader.load

        def substitute(stream):
            data = load(stream)
            if Path(stream.name) == probe.ROOT / 'crates/rmux-server/Cargo.toml':
                data['package']['version'] = {'workspace': 1}
            return data

        with patch.object(probe.toml_reader, 'load', side_effect=substitute), \
                self.assertRaises(AssertionError):
            probe.PublicCloneTests().test_candidate_versions_without_cargo()


class HistoricalPopulationTests(unittest.TestCase):
    def test_resolver_cannot_change_the_type_of_an_unchanged_field(self):
        resolve = pin_revisions.resolve

        def substitute(*args, **kwargs):
            result = resolve(*args, **kwargs)
            result['previous_population']['bytes'] = 7773.0
            return result

        with patch.object(pin_revisions, 'resolve', side_effect=substitute), self.assertRaises(AssertionError):
            HistoricalPopulationTests().test_only_published_previous_checkout_matches_the_sealed_snapshot()

    def test_only_published_previous_checkout_matches_the_sealed_snapshot(self):
        # Exercise the comparison even in a public clone without the private blob.
        published = json.loads((probe.ROOT / 'benches/perf/qualification/population.json').read_bytes())
        published.pop('historical_source')
        original = copy.deepcopy(published)
        path = 'fixture-checkout/benches/perf/driver/population.json'
        original['previous_population']['path'] = path
        projected = provenance_archive.public_projection(original)
        self.assertTrue(provenance_archive.same_projection(projected, published))
        self.assertEqual(original['previous_population']['path'], path)

        with patch.object(pin_revisions, 'entries', return_value=[]):
            for current in (False, True):
                resolved = pin_revisions.resolve(published, original, probe.ROOT, current=current)
                self.assertTrue(provenance_archive.same_projection(resolved, original))
                for field, value in (('path', path), ('path', 'previous-checkout/other'),
                                     ('sha256', '0' * 64), ('bytes', 7774), ('bytes', 7773.0),
                                     ('extra', True)):
                    changed = copy.deepcopy(published)
                    changed['previous_population'][field] = value
                    with self.subTest(current=current, field=field, value=value):
                        with self.assertRaisesRegex(ValueError, 'public historical projection differs'):
                            pin_revisions.resolve(changed, original, probe.ROOT, current=current)

        original['previous_population']['bytes'] = 7773.0
        projected = provenance_archive.public_projection(original)
        self.assertTrue(provenance_archive.same_projection(projected, original))

    def test_only_the_intact_projection_reports_inactive_pins(self):
        # Exercise the real resolver even when the public clone lacks R2 objects.
        published = json.loads((probe.ROOT / 'benches/perf/qualification/population.json').read_bytes())
        published.pop('historical_source')
        original = copy.deepcopy(published)
        rows = json.loads((probe.ROOT / pin_revisions.CHAIN).read_bytes())['entries']
        for row in rows:
            original['preserved_definitions'][row['pin']]['ast_sha256'] = row['old_ast_sha256']
        with patch.object(pin_revisions, 'entries', return_value=rows), \
                patch.object(pin_revisions, '_proof', return_value='0' * 40):
            for current in (False, True):
                with self.assertRaises(ValueError) as rejected:
                    pin_revisions.resolve(published, original, probe.ROOT, current=current)
                self.assertEqual('invalid population archive: ' + str(rejected.exception), INACTIVE)
                changed = copy.deepcopy(published)
                changed['previous_population']['bytes'] = 7773.0
                with self.assertRaisesRegex(ValueError, 'public historical projection differs') as other:
                    pin_revisions.resolve(changed, original, probe.ROOT, current=current)
                self.assertNotIn('outside HEAD ancestry', str(other.exception))

    def test_other_archives_cannot_substitute_the_population_alias(self):
        manifest = json.loads((probe.ROOT / 'benches/perf/qualification/population.json').read_bytes())
        previous = manifest['previous_population']
        original = {'previous_population': dict(previous, path='fixture-checkout/population.json')}
        raw = json.dumps(original).encode()
        locator = dict(manifest['historical_source'], sha256='0' * 64)
        with patch.object(provenance_archive, 'archived_bytes', return_value=raw):
            document = dict(original, historical_source=locator)
            self.assertEqual(provenance_archive.decode(json.dumps(document).encode(), probe.ROOT), raw)
            document['previous_population'] = dict(original['previous_population'], bytes=7773.0)
            with self.assertRaisesRegex(ValueError, 'public historical projection differs'):
                provenance_archive.decode(json.dumps(document).encode(), probe.ROOT)
            document['previous_population'] = previous
            with self.assertRaisesRegex(ValueError, 'public historical projection differs'):
                provenance_archive.decode(json.dumps(document).encode(), probe.ROOT)

    def test_complete_historical_population_consumer(self):
        # Full and shallow clones must use the same independent Git checks.
        case = probe.PublicCloneTests('test_real_benchmark_population_consumer')
        case.test_real_benchmark_population_consumer()


class PopulationRefusalTests(unittest.TestCase):
    def run_probe(self, population):
        consumer = SimpleNamespace(population=population, QualificationError=QualificationError)
        spec = SimpleNamespace(loader=SimpleNamespace(exec_module=lambda module: None))
        archive = json.loads((probe.ROOT / 'benches/perf/qualification/population.json').read_text())
        blob = archive['historical_source']['git_blob']
        missing = subprocess.CompletedProcess([], 0, blob + ' missing\n', '')
        with patch.object(probe.importlib.util, 'spec_from_file_location', return_value=spec), \
                patch.object(probe.importlib.util, 'module_from_spec', return_value=consumer), \
                patch.object(probe.subprocess, 'run', return_value=missing), \
                contextlib.redirect_stderr(io.StringIO()):
            case = probe.PublicCloneTests('test_real_benchmark_population_consumer')
            case.test_real_benchmark_population_consumer()
        population.assert_called_once_with()

    def test_exact_qualification_refusal_is_required(self):
        self.run_probe(Mock(side_effect=QualificationError(DIAGNOSTIC)))

    def test_other_diagnostics_block(self):
        for diagnostic in ('', DIAGNOSTIC + '\n', DIAGNOSTIC + ' extra',
                           'prefix ' + DIAGNOSTIC, 'historical Git size differs or is unavailable',
                           'invalid population archive: historical Git bytes differ or are unavailable',
                           'invalid population archive: R2 publication history unavailable'):
            with self.subTest(diagnostic=diagnostic), self.assertRaises(AssertionError):
                self.run_probe(Mock(side_effect=QualificationError(diagnostic)))

    def test_other_exception_types_block_even_with_exact_text(self):
        for exception in (ValueError, RuntimeError, OSError, ImportError):
            with self.subTest(exception=exception.__name__), self.assertRaises(exception):
                self.run_probe(Mock(side_effect=exception(DIAGNOSTIC)))

    def test_qualification_error_subclass_blocks(self):
        class OtherQualificationError(QualificationError):
            pass
        with self.assertRaises(AssertionError):
            self.run_probe(Mock(side_effect=OtherQualificationError(DIAGNOSTIC)))

    def test_success_blocks_even_for_the_public_projection(self):
        archived = json.loads((probe.ROOT / 'public-archive/payloads/population.json').read_text())
        for returned in (archived, None):
            with self.subTest(result=type(returned).__name__), self.assertRaises(AssertionError):
                self.run_probe(Mock(return_value=returned))


class PopulationAvailabilityTests(unittest.TestCase):
    def setUp(self):
        archive = json.loads((probe.ROOT / 'benches/perf/qualification/population.json').read_text())
        self.blob = archive['historical_source']['git_blob']
        self.archived = json.loads((probe.ROOT / 'public-archive/payloads/population.json').read_text())

    def run_probe(self, population, result=None, ancestry=(0, 0)):
        consumer = SimpleNamespace(population=population, QualificationError=QualificationError)
        spec = SimpleNamespace(loader=SimpleNamespace(exec_module=lambda module: None))
        result = result or subprocess.CompletedProcess([], 0, self.blob + ' blob\n', '')
        revisions = [{'function': name, 'pin_commit': digit * 40}
                     for name, digit in zip(pin_revisions.ALLOWED, '12')]
        checks = [subprocess.CompletedProcess([], code, '', '') for code in ancestry]
        with patch.object(probe.importlib.util, 'spec_from_file_location', return_value=spec), \
                patch.object(probe.importlib.util, 'module_from_spec', return_value=consumer), \
                patch.object(probe.publication, 'proof_bytes', return_value=json.dumps({'revisions': revisions})), \
                patch.object(probe.subprocess, 'run', side_effect=[result, *checks]) as inspect_git, \
                contextlib.redirect_stderr(io.StringIO()):
            case = probe.PublicCloneTests('test_real_benchmark_population_consumer')
            case.test_real_benchmark_population_consumer()
        inspect_git.assert_any_call(
            ['git', '--no-replace-objects', '-C', str(probe.ROOT), 'cat-file',
             '--batch-check=%(objectname) %(objecttype)'],
            input=self.blob + '\n', capture_output=True, text=True, timeout=10)
        for revision in revisions:
            inspect_git.assert_any_call(
                ['git', '--no-replace-objects', '-C', str(probe.ROOT), 'merge-base',
                 '--is-ancestor', revision['pin_commit'], 'HEAD'],
                capture_output=True, text=True, timeout=10)
        population.assert_called_once_with()

    def test_available_blob_and_active_pins_require_complete_success(self):
        self.run_probe(Mock(return_value=self.archived))
        with self.assertRaises(QualificationError):
            self.run_probe(Mock(side_effect=QualificationError(INACTIVE)))

    def test_schema_requires_an_integer(self):
        for schema in (True, 1.0):
            with self.subTest(schema=schema), self.assertRaises(AssertionError):
                self.run_probe(Mock(return_value=dict(self.archived, schema=schema)))

    def test_matching_invalid_schemas_cannot_authorize_each_other(self):
        path = probe.ROOT / 'public-archive/payloads/population.json'
        changed = dict(self.archived, schema=True)
        with substituted_text(path, json.dumps(changed)), self.assertRaises(AssertionError):
            self.run_probe(Mock(return_value=changed))

    def test_operation_public_requires_a_boolean(self):
        for index in (0, -1):
            changed = copy.deepcopy(self.archived)
            operation = changed['operations'][index]
            operation['public'] = int(operation['public'])
            with self.subTest(index=index), self.assertRaises(AssertionError):
                self.run_probe(Mock(return_value=changed))

    def test_preserved_definitions_must_be_complete_and_exact(self):
        for mutation in ('absent', 'missing', 'extra', 'stale', 'other'):
            changed = copy.deepcopy(self.archived)
            pins = changed['preserved_definitions']
            if mutation == 'absent':
                del changed['preserved_definitions']
            elif mutation == 'missing':
                del pins['screen_cleanup']
            elif mutation == 'extra':
                pins['unknown'] = pins['screen_cleanup']
            elif mutation == 'stale':
                pins['relative_or_string']['ast_sha256'] = pin_revisions.ALLOWED['relative_or_string'][1]
            else:
                pins['sanitize']['sha256'] = '0' * 64
            with self.subTest(mutation=mutation), self.assertRaises(AssertionError):
                self.run_probe(Mock(return_value=changed))

    def test_manifest_numbers_are_checked_independently_of_the_consumer(self):
        path = probe.ROOT / 'benches/perf/qualification/population.json'
        for parent, key in ((None, 'schema'), ('historical_source', 'bytes'), ('previous_population', 'bytes')):
            changed = json.loads(path.read_bytes())
            row = changed[parent] if parent else changed
            row[key] = float(row[key])
            with self.subTest(parent=parent), substituted_text(path, json.dumps(changed)), \
                    self.assertRaises(AssertionError):
                self.run_probe(Mock(return_value=self.archived))

    def test_git_status_requires_an_integer(self):
        for code in (False, 0.0):
            result = subprocess.CompletedProcess([], code, self.blob + ' blob\n', '')
            with self.subTest(code=code, command='cat-file'), self.assertRaises(AssertionError):
                self.run_probe(Mock(return_value=self.archived), result=result)
            with self.subTest(code=code, command='merge-base'), self.assertRaises(AssertionError):
                self.run_probe(Mock(return_value=self.archived), ancestry=(0, code))

    def test_readable_non_ancestors_require_only_the_exact_refusal(self):
        self.run_probe(Mock(side_effect=QualificationError(INACTIVE)), ancestry=(1, 1))
        for diagnostic in (DIAGNOSTIC, INACTIVE + ' extra', INACTIVE.split(' (')[0]):
            with self.subTest(diagnostic=diagnostic), self.assertRaises(AssertionError):
                self.run_probe(Mock(side_effect=QualificationError(diagnostic)), ancestry=(1, 1))
        with self.assertRaises(AssertionError):
            self.run_probe(Mock(return_value=self.archived), ancestry=(1, 1))
        with self.assertRaises(ValueError):
            self.run_probe(Mock(side_effect=ValueError(INACTIVE)), ancestry=(1, 1))

    def test_each_pin_requires_its_own_ancestor(self):
        for codes, pin in (((1, 0), 'relative_or_string'), ((0, 1), 'screen_cleanup')):
            diagnostic = INACTIVE.replace('relative_or_string, screen_cleanup', pin)
            with self.subTest(pin=pin):
                self.run_probe(Mock(side_effect=QualificationError(diagnostic)), ancestry=codes)

    def test_git_ancestry_errors_never_select_refusal(self):
        population = Mock(side_effect=QualificationError(INACTIVE))
        with self.assertRaises(AssertionError):
            self.run_probe(population, ancestry=(1, 128))
        population.assert_not_called()

    def test_available_blob_never_accepts_the_inherited_refusal(self):
        with self.assertRaisesRegex(QualificationError, '^' + DIAGNOSTIC + '$'):
            self.run_probe(Mock(side_effect=QualificationError(DIAGNOSTIC)))

    def test_available_blob_rejects_incomplete_population(self):
        for key in ('schema', 'operations', 'public_operations', 'tools'):
            changed = dict(self.archived, **{key: []})
            with self.subTest(key=key), self.assertRaises(AssertionError):
                self.run_probe(Mock(return_value=changed))

    def test_git_errors_and_other_object_types_never_select_absence(self):
        for code, output, error in (
                (128, '', 'not a repository'), (0, '', ''),
                (0, self.blob + ' commit\n', ''),
                (0, self.blob + ' tree\n', ''),
                (0, self.blob + ' missing\n', 'object store error'),
                (0, self.blob + ' missing\nextra\n', '')):
            population = Mock(side_effect=QualificationError(DIAGNOSTIC))
            with self.subTest(code=code, output=output, error=error):
                with self.assertRaises(AssertionError):
                    self.run_probe(population, subprocess.CompletedProcess([], code, output, error))
                population.assert_not_called()


if __name__ == '__main__':
    unittest.main(verbosity=2)
