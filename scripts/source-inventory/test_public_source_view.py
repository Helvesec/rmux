"""Real public Git input checks for the sealed source derivations."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import consumer_declarations as consumers
from model import canonical, digest, source_syntax_parser
import public_epoch as public
import relocation_chain

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'scripts/source-inventory/'
VIEW = PREFIX + 'public-source-view.json'
SPEC = 'tests/release_automation_spec.rs'
ADMISSION = PREFIX + 'public-source-admission.json'


class PublicSourceViewTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix='source-view-')
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.git('init', '-q')
        self.tree_options = ()
        store = subprocess.check_output(['git', '-C', str(ROOT), 'rev-parse',
                                         '--absolute-git-dir']).decode().strip()
        # Keep private activation objects in the caller's environment out
        # of the depth-one public repository, including during projection.
        environment = patch.dict(os.environ)
        environment.start()
        self.addCleanup(environment.stop)
        os.environ.pop('GIT_ALTERNATE_OBJECT_DIRECTORIES', None)
        self.git('fetch', '--no-tags', '--depth=1', Path(store).as_uri(), 'HEAD')
        self.git('update-ref', 'HEAD', self.git('rev-parse', 'FETCH_HEAD').decode().strip())
        self.tip = self.git('rev-parse', 'HEAD').decode().strip()

    def git(self, *args, data=None):
        result = subprocess.run(['git', '-C', str(self.root), *args], input=data,
                                capture_output=True, check=True)
        return result.stdout

    def commit(self, path, raw, mode='100644'):
        self.git('read-tree', 'HEAD')
        if raw is None:
            self.git('update-index', '--force-remove', path)
        else:
            blob = self.git('hash-object', '-w', '--stdin', data=raw).decode().strip()
            self.git('update-index', '--add', '--cacheinfo', mode, blob, path)
        self.commit_index()

    def commit_index(self):
        tree = self.git('write-tree', *self.tree_options).decode().strip()
        original = self.git('cat-file', 'commit', self.tip)
        headers, message = original.split(b'\n\n', 1)
        headers = b'\n'.join([b'tree ' + tree.encode(), b'parent ' + self.tip.encode(),
                              *[line for line in headers.splitlines()[1:]
                                if not line.startswith(b'parent ')]])
        tip = self.git('hash-object', '-t', 'commit', '-w', '--stdin',
                       data=headers + b'\n\n' + message).decode().strip()
        self.git('update-ref', 'HEAD', tip)

    def altered_source(self, path):
        raw = self.git('show', 'HEAD:' + path)
        self.commit(path, raw + b'\n')
        self.assertFalse(public.projection(self.root))

    def test_t087_public_population_is_accepted(self):
        self.assertTrue(public.projection(self.root))
        self.assertEqual(public.SOURCE_SHA256,
                         'd9785cf97b6c6ad9c976978b2b4885b7b347ceb304087291e14e9fc7a88d3682')

    def test_foreign_rust_change_is_rejected_by_sibling_reader(self):
        self.altered_source('scripts/source-inventory/src/main.rs')
        with self.assertRaises(ValueError):
            relocation_chain.load_chain(self.root, ROOT / PREFIX / 'relocation-revisions.json')

    def test_further_t087_change_is_rejected(self):
        self.altered_source(SPEC)

    def test_foreign_population_without_view_uses_ordinary_path(self):
        self.commit(VIEW, None)
        self.altered_source(SPEC)

    def test_cargo_change_is_rejected(self):
        self.altered_source('Cargo.toml')

    def test_added_rust_path_is_rejected(self):
        self.commit('tests/source_view_foreign.rs', b'// foreign source\n')
        self.assertFalse(public.projection(self.root))

    def test_mode_change_is_rejected(self):
        self.commit(SPEC, self.git('show', 'HEAD:' + SPEC), '100755')
        self.assertFalse(public.projection(self.root))

    def test_historical_population_still_passes(self):
        self.restore_v2()
        entries = self.git('ls-tree', '-rz', '--full-tree', 'HEAD').split(b'\0')
        source = [e for e in entries if e and (e.split(b'\t', 1)[1].endswith(b'.rs')
                  or e.split(b'\t', 1)[1].split(b'/')[-1] == b'Cargo.toml')]
        for row in self.admission()['changes']:
            after = (row['after'] + '\t' + row['path']).encode()
            if row['before'] is None:
                source.remove(after)
            else:
                source[source.index(after)] = (row['before'] + '\t' + row['path']).encode()
        self.assertEqual(digest(b'\0'.join(source)), public.SOURCE_SHA256)
        self.assertTrue(public.source_population(self.root, self.tip, source))

    def check_view_mutation(self, mutate, tracked=True):
        value = json.loads((ROOT / VIEW).read_bytes())
        mutate(value)
        raw = (json.dumps(value, indent=2) + '\n').encode()
        local = self.root / VIEW
        local.parent.mkdir(parents=True)
        local.write_bytes(raw)
        if tracked:
            self.commit(VIEW, raw)

        class Files:
            def __truediv__(_, name):
                return local if name == 'public-source-view.json' else ROOT / PREFIX / name

        with patch.object(public, 'TOOL', Files()), self.assertRaises(ValueError):
            public.projection(self.root)

    def test_resealing_a_foreign_source_does_not_change_authority(self):
        self.altered_source(SPEC)
        entries = self.git('ls-tree', '-rz', '--full-tree', 'HEAD').split(b'\0')
        source = [e for e in entries if e and (e.split(b'\t', 1)[1].endswith(b'.rs')
                  or e.split(b'\t', 1)[1].split(b'/')[-1] == b'Cargo.toml')]
        self.check_view_mutation(lambda v: v.update(source_sha256=digest(b'\0'.join(source))))

    def test_changed_origin_is_rejected(self):
        self.check_view_mutation(lambda v: v.update(origin_source_sha256='0' * 64))

    def test_seal_alone_cannot_admit_foreign_source(self):
        self.altered_source('scripts/source-inventory/src/main.rs')
        entries = self.git('ls-tree', '-rz', '--full-tree', 'HEAD').split(b'\0')
        source = [e for e in entries if e and (e.split(b'\t', 1)[1].endswith(b'.rs')
                  or e.split(b'\t', 1)[1].split(b'/')[-1] == b'Cargo.toml')]
        view = json.loads((ROOT / VIEW).read_bytes())
        view['source_sha256'] = digest(b'\0'.join(source))
        raw = (json.dumps(view, indent=2) + '\n').encode()
        local = self.root / VIEW
        local.parent.mkdir(parents=True)
        local.write_bytes(raw)
        self.commit(VIEW, raw)

        class Files:
            def __truediv__(_, name):
                return local if name == 'public-source-view.json' else ROOT / PREFIX / name

        with patch.object(public, 'TOOL', Files()), patch.object(
                public, 'SOURCE_VIEW_SHA256', digest(canonical(view).encode())):
            self.assertFalse(public.projection(self.root))

    def test_changed_delta_is_rejected(self):
        self.check_view_mutation(lambda v: v['changes'][0].update(before='100644 blob ' + '0' * 40))

    def test_uncommitted_view_is_rejected(self):
        self.check_view_mutation(lambda v: v.update(lot='foreign'), tracked=False)

    def test_source_view_seal_matches_its_exact_declaration(self):
        view = json.loads((ROOT / VIEW).read_bytes())
        self.assertEqual(digest(canonical(view).encode()), public.SOURCE_VIEW_SHA256)
        self.assertEqual(view['lot'], 'T087')
        self.assertEqual([r['path'] for r in view['changes']], [SPEC])


    def current(self):
        return json.loads((ROOT / ADMISSION).read_bytes())

    def admission(self):
        return self.current()['previous']

    def restore_tuples(self, rows):
        # A public squash has the sealed tree entries but may lack the old
        # blob contents. Exercise ls-tree using those OIDs, never invented data.
        self.git('read-tree', 'HEAD')
        updates = []
        for row in rows:
            if row['before'] is None:
                header = '0 ' + '0' * 40
            else:
                header = row['before']
            updates.append((header + '\t' + row['path'] + '\0').encode())
        self.git('update-index', '-z', '--index-info', data=b''.join(updates))
        self.tree_options = ('--missing-ok',)
        self.commit_index()

    def restore_v2(self):
        self.restore_tuples(self.current()['changes'])
        self.tip = self.git('rev-parse', 'HEAD').decode().strip()
        self.assertTrue(public.projection(self.root))
        entries = self.git('ls-tree', '-rz', '--full-tree', 'HEAD').split(b'\0')
        source = [e for e in entries if e and (e.endswith(b'.rs')
                  or e.split(b'\t', 1)[1].split(b'/')[-1] == b'Cargo.toml')]
        self.assertEqual(digest(b'\0'.join(source)), self.admission()['source_sha256'])
        self.assertEqual(public.projected_source(self.root), self.admission()['source_sha256'])

    def test_v1_population_remains_accepted_without_v2(self):
        self.restore_tuples(self.current()['changes'] + self.admission()['changes'][1:])
        self.commit(ADMISSION, None)
        self.assertTrue(public.projection(self.root))
        self.assertTrue(relocation_chain.load_chain(self.root)['public_projection'])

    def test_v3_public_relocation_is_bounded(self):
        view = self.current()
        self.assertEqual(public.projected_source(self.root), relocation_chain.V3_SOURCE_SHA256)
        self.assertEqual(view['schema'], 'rmux-public-source-admission/3')
        self.assertEqual(digest(canonical(view).encode()), public.SOURCE_ADMISSION_V3_SHA256)
        self.assertEqual(len(view['changes']), 355)
        self.assertEqual(len({row['path'] for row in view['changes']}), 355)
        self.assertEqual(sum(row['after'] is None for row in view['changes']), 6)
        self.assertEqual(sum(row['before'] is None for row in view['changes']), 25)
        record = relocation_chain.load_chain(self.root)
        self.assertIs(record['public_projection']['historical_ancestry_verified'], False)
        with self.assertRaisesRegex(ValueError, 'historical activation snapshot unavailable'):
            relocation_chain.activation_snapshot(self.root, record)

    def test_v3_real_descendant_rejects_each_obsolete_identity(self):
        from inventory import scan
        from model import read_tree

        tree = read_tree(self.root, self.tip)
        raw = tree[PREFIX + 'declarations.json']['data']
        report = scan(self.root, self.tip, source_syntax_parser(), json.loads(raw), raw)
        self.assertEqual(report['errors'], [])
        record = relocation_chain.load_chain(self.root)
        admitted = relocation_chain.admitted_semantics(self.root, self.tip, record)
        relocation_chain.validate_descendant(report, tree, record, admitted)

        rows = {r['path']: r for r in report['files']}
        diagnostic, gnu = relocation_chain.explicit_proof_epochs(self.root, (
            'D570-cd227208-semantic-admissions', 'D570-39119d50-linux-gnu-common'))
        self.assertEqual(len(diagnostic['semantic_additions']), 5)
        for item in diagnostic['semantic_additions']:
            path, attribute, groups = item['key']
            row = rows[path]
            self.assertEqual(row['consumers'], groups)
            with self.subTest(owner=attribute['owner']), patch.dict(
                    row, semantic_attributes=row['semantic_attributes'] + [attribute]):
                with self.assertRaisesRegex(ValueError, 'descendant semantic'):
                    relocation_chain.validate_descendant(report, tree, record, admitted)

        old, = gnu['semantic_additions']
        current, = gnu['semantic_removals']
        self.assertEqual(admitted[canonical(current['key'])], 1)
        common = rows['tests/common/mod.rs']
        groups = common['consumers']
        for change in (dict(consumers=old['key'][2]), dict(semantic_attributes=[]),
                       dict(consumers=[dict(groups[0], condition=True), *groups[1:]]),
                       dict(consumers=[dict(groups[0], consumers=[]), *groups[1:]])):
            with patch.dict(common, change), self.assertRaisesRegex(ValueError, 'descendant semantic'):
                relocation_chain.validate_descendant(report, tree, record, admitted)

    def test_v3_consumers_share_existing_harness_edges(self):
        rows = consumers.parse_declarations(consumers.DECLARATIONS.read_bytes())
        moves = {
            'tests/attach_sigkill_restore.rs:mod': (
                'tests/daemon/attach_sigkill_restore.rs', 'tests/unix_daemon_resource_acceptance.rs:mod'),
            'tests/cleanup_ownership.rs:mod': (
                'tests/daemon/cleanup_ownership.rs', 'tests/unix_daemon_resource_acceptance.rs:mod'),
            'tests/attach_read_only_hardening.rs:mod': (
                'tests/attach/read_only_hardening.rs', 'tests/cli_attach_flow.rs:mod'),
            'tests/harness_endpoint_isolation.rs:mod': (
                'tests/support/harness_endpoint_isolation.rs', 'tests/queued_server_startup.rs:mod'),
        }
        self.assertCountEqual(moves, [row['consumer'] for row in rows])
        self.assertEqual(consumers.declared_consumers(self.root, self.tip), [])
        admitted = relocation_chain.admitted_semantics(
            self.root, self.tip, relocation_chain.load_chain(self.root))
        graph = consumers.introduction_contexts(str(self.root), self.tip, str(source_syntax_parser()))
        for row in rows:
            old = row['consumer']
            module, owner = moves[old]
            with self.subTest(consumer=old):
                consumers.validate_context(self.root, self.tip, row)
                group, = [g for path, _, contexts in map(json.loads, admitted)
                          if path == row['path'] for g in contexts
                          if g['condition'] == row['condition']]
                self.assertEqual(group['consumers'].count(owner), 1)
                self.assertNotIn(old, group['consumers'])
                child, = graph[module].values()
                helper, = [g for g in graph[row['path']].values() if owner in g['consumers']]
                for edge in (child, helper):
                    for change in (dict(role='production'), dict(condition='windows'),
                                   dict(ancestry=[]), dict(module_dir='tests/other'),
                                   dict(consumers={'tests/other.rs:mod'})):
                        with self.subTest(change=change), patch.dict(edge, change):
                            with self.assertRaisesRegex(ValueError, 'provenance differs'):
                                consumers.validate_context(self.root, self.tip, row)
                for path in (module, owner[:-4], row['path']):
                    with self.subTest(missing=path), patch.dict(graph, {path: {}}), self.assertRaisesRegex(
                            ValueError, 'provenance differs'):
                        consumers.validate_context(self.root, self.tip, row)
                with self.assertRaisesRegex(ValueError, 'provenance differs'):
                    consumers.validate_context(self.root, self.tip, dict(row, introduced_commit='0' * 40))
                with patch.object(public, 'projection', return_value=False), self.assertRaisesRegex(
                        ValueError, 'provenance differs'):
                    consumers.validate_context(self.root, self.tip, row)

    def test_v3_partial_inverse_and_resealed_delta_are_rejected(self):
        view = self.current()
        by_path = {row['path']: row for row in view['changes']}
        for kind, row in (
                ('removed', next(r for r in view['changes'] if r['after'] is None)),
                ('added', next(r for r in view['changes'] if r['before'] is None)),
                ('changed', by_path[SPEC]),
                ('tag', by_path['tests/release_tag_contract_spec.rs']),
                ('msrv', by_path['xtask/src/msrv/context_tests.rs']),
                ('isolated', by_path['crates/rmux-core/src/command_parser/isolated_pane.rs']),
                ('cleanup', by_path['tests/support/windows_cleanup.rs']),
                ('key', by_path['tests/support/windows_key.rs']),
                ('rows', by_path['tests/tmux_compat_surface_matrix/choose_client_rows.rs']),
                ('clients', by_path['tests/tmux_compat_surface_matrix/client_control.rs']),
                ('viewport', by_path['tests/tmux_compat_surface_matrix/copy_viewport.rs']),
                ('viewport-tests', by_path['tests/tmux_compat_surface_matrix/copy_viewport/tests.rs']),
                ('support', by_path['tests/tmux_compat_surface_matrix/support.rs'])):
            with self.subTest(kind=kind):
                self.git('update-ref', 'HEAD', self.tip)
                self.restore_tuples([row])
                self.assertFalse(public.projection(self.root))
                with self.assertRaises(ValueError):
                    relocation_chain.load_chain(self.root)
        self.git('update-ref', 'HEAD', self.tip)
        view['changes'].pop()
        raw = (json.dumps(view, indent=2) + '\n').encode()
        self.commit(ADMISSION, raw)
        local = self.root / ADMISSION
        local.parent.mkdir(parents=True)
        local.write_bytes(raw)

        class Files:
            def __truediv__(_, name):
                return local if name == local.name else ROOT / PREFIX / name

        with patch.object(public, 'TOOL', Files()):
            with self.assertRaisesRegex(ValueError, 'v3 seal differs'):
                public.projection(self.root)
            with patch.object(public, 'SOURCE_ADMISSION_V3_SHA256', digest(canonical(view).encode())):
                self.assertFalse(public.projection(self.root))

    def test_four_exact_tuples_and_separate_admission(self):
        view = self.admission()
        self.assertEqual(view['schema'], 'rmux-public-source-admission/2')
        self.assertEqual(view['origin_source_sha256'], public.SOURCE_SHA256)
        self.assertEqual(view['policy_sha256'], public.POLICY_SHA256)
        self.assertEqual(digest(canonical(view).encode()), public.SOURCE_ADMISSION_SHA256)
        self.assertEqual(len(view['changes']), 4)
        self.assertEqual(view['changes'][0], json.loads((ROOT / VIEW).read_bytes())['changes'][0])
        self.assertTrue(public.projection(self.root))

    def test_only_full_four_tuple_inverse_recovers_origin(self):
        self.restore_v2()
        rows = self.admission()['changes']
        entries = self.git('ls-tree', '-rz', '--full-tree', 'HEAD').split(b'\0')
        source = [e for e in entries if e and (e.split(b'\t', 1)[1].endswith(b'.rs')
                  or e.split(b'\t', 1)[1].split(b'/')[-1] == b'Cargo.toml')]
        for mask in range(16):
            with self.subTest(mask=mask):
                normalized = list(source)
                for i, row in enumerate(rows):
                    if mask & (1 << i):
                        after = (row['after'] + '\t' + row['path']).encode()
                        if row['before'] is None:
                            normalized.remove(after)
                        else:
                            normalized[normalized.index(after)] = (row['before'] + '\t' + row['path']).encode()
                self.assertEqual(digest(b'\0'.join(normalized)) == public.SOURCE_SHA256,
                                 mask == 15)

    def test_partial_inversions_respect_v1_and_historical_compatibility(self):
        self.restore_v2()
        rows = self.admission()['changes']
        for mask in range(1, 16):
            with self.subTest(mask=mask):
                self.git('update-ref', 'HEAD', self.tip)
                self.restore_tuples([row for i, row in enumerate(rows) if mask & (1 << i)])
                # The v1 T087-only population is deliberately still compatible;
                # the full inverse is the unchanged historical population.
                self.assertEqual(public.projection(self.root), mask in (14, 15))

    def test_each_admitted_path_rejects_foreign_blob_mode_or_deletion(self):
        for row in self.admission()['changes']:
            for mutation in ('blob', 'mode', 'delete'):
                with self.subTest(path=row['path'], mutation=mutation):
                    self.git('update-ref', 'HEAD', self.tip)
                    raw = self.git('show', 'HEAD:' + row['path'])
                    self.commit(row['path'], None if mutation == 'delete' else
                                raw + b'\n' if mutation == 'blob' else raw,
                                '100755' if mutation == 'mode' else '100644')
                    self.assertFalse(public.projection(self.root))
                    with self.assertRaises(ValueError):
                        relocation_chain.load_chain(self.root)

    def test_v2_reseal_does_not_admit_foreign_source(self):
        self.restore_v2()
        self.altered_source('src/tiny_main/pane_transport.rs')
        entries = self.git('ls-tree', '-rz', '--full-tree', 'HEAD').split(b'\0')
        source = [e for e in entries if e and (e.split(b'\t', 1)[1].endswith(b'.rs')
                  or e.split(b'\t', 1)[1].split(b'/')[-1] == b'Cargo.toml')]
        value = self.admission()
        value['source_sha256'] = digest(b'\0'.join(source))
        raw = (json.dumps(value, indent=2) + '\n').encode()
        local = self.root / ADMISSION
        local.parent.mkdir(parents=True, exist_ok=True)
        local.write_bytes(raw)
        self.commit(ADMISSION, raw)

        class Files:
            def __truediv__(_, name):
                return local if name == 'public-source-admission.json' else ROOT / PREFIX / name

        with patch.object(public, 'TOOL', Files()), patch.object(
                public, 'SOURCE_ADMISSION_SHA256', digest(canonical(value).encode())):
            self.assertFalse(public.projection(self.root))

    def test_v2_declaration_mutations_and_untracked_bytes_are_rejected(self):
        self.restore_v2()
        self.commit(ADMISSION, (json.dumps(self.admission(), indent=2) + '\n').encode())
        self.tip = self.git('rev-parse', 'HEAD').decode().strip()
        for mutation in ('origin', 'policy', 'before', 'after', 'path', 'schema', 'untracked'):
            with self.subTest(mutation=mutation):
                self.git('update-ref', 'HEAD', self.tip)
                value = self.admission()
                if mutation in ('origin', 'policy'):
                    value[mutation + '_source_sha256' if mutation == 'origin' else 'policy_sha256'] = '0' * 64
                elif mutation in ('before', 'after', 'path'):
                    value['changes'][1][mutation] = 'foreign'
                elif mutation == 'schema':
                    value['schema'] = 'foreign'
                raw = (json.dumps(value, indent=2) + '\n').encode()
                if mutation == 'untracked':
                    raw += b'\n'
                local = self.root / ADMISSION
                local.parent.mkdir(parents=True, exist_ok=True)
                local.write_bytes(raw)
                if mutation != 'untracked':
                    self.commit(ADMISSION, raw)

                class Files:
                    def __truediv__(_, name):
                        return local if name == 'public-source-admission.json' else ROOT / PREFIX / name

                with patch.object(public, 'TOOL', Files()), self.assertRaises(ValueError):
                    public.projection(self.root)


if __name__ == '__main__':
    unittest.main()
