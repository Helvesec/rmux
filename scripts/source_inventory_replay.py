"""Replay historical canaries on their sealed archive and current tests on HEAD.

A public squash is not a descendant of the archived implementation. These two
populations are deliberately separate; archived green never certifies HEAD.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import unittest

from public_cut import git, leaves, require

ROOT = Path(__file__).resolve().parents[1]
HISTORY = '0fac2659626ae9015c21fcc71d836cff97cc54dd'
HISTORY_TREE = '269068f4376600601ec40ae5547a2c780048fbaf'
# Exact blob pairs from the same reviewed public-cut-r13 rule.
PUBLIC_HISTORY = {
    'relocation-proofs/pass263.json': ('a632c6b1c2c0f9c1393c6f3f7ca43c01b23b68bb', '243de00ee06c96a334b2070e7005e817b3dfbe6a'),
    'relocation-proofs/pass264.json': ('9bc555e87610f77aa59ea2e724885bef3427faa5', '211922ff88e6c0fc1da0ceda8b75decdefe9a358'),
    'relocation-revisions.json': ('baffe3f0d1dbbc49a61b8882ac26ac35ae92f18b', 'ab9c9581471891abc10f6f7df9e3cb4c2b4f514c'),
}
# The historical guards in the requested e4fe9751 baseline are frozen too:
# archive results must never certify a subsequently changed current guard.
# New historical behavior needs its own proof rather than a digest refresh.
HISTORY_TOOL_PAIRS = {
    'relocation_chain.py': ('6d289e0597ec493c823cc6d682b08eb514af5f17', 'a556af6e0b71aaeb55233ff24a33e1ebe1ab2f9a'),
    'ledger_evidence.py': ('59d8bb931ef486324f84c61958dc5ccb5ef76333', '59d8bb931ef486324f84c61958dc5ccb5ef76333'),
    'production_gate.py': ('147df613a9ef8145066026197eae4f7a55f1144d', '12f67c48930d2ffac2ae095feba62c9b6ebfb45c'),
    'compare.py': ('53e4eb91300d8fc21664b247cf3a7288f10540c8', 'f1f202990b680ee51bdb8fbd1d748474436c5574'),
}
# Exact redactions already authorized by public-cut-r13.json. Do not infer
# permissions from a candidate or reinterpret the archived ledger's facts.
LEDGER_REDACTIONS = {
    '/entries/15/mandate/production_growth_justification': (
        'bf277b6aad518469d3aa80750b1ae051594d2d35be2263074cf4b920dde2c112',
        '7ddbbb4438e1ed7ff8d120ad266c8a764787ecd48b6daaa4199d9818280e3d2c'),
    '/historical_settlements/0/authority': (
        '3b11e060e082fc3f8aaa0e4bf55a49d15909d8ae289df2c0a18cd2f67c0dbfbf',
        '49a8c596980f4d6de411570d10aef2c8c8f163e676409475d18a85adbfedfc42'),
    '/composed_growth/attachments/7/lane': (
        '907c13bce8c0ecdb98381f0e074a1fede28b5f91fa47cd3a9c9395f663d470e5',
        '95fca1f4622c8fed0a32a4f79a05bb87539b3c037eb74573b7719d7da74bda17'),
    '/composed_growth/attachments/8/lane': (
        '218a6d08467434bcfd0e7b95bcdcb3e0fb9ce16fa5efa2da221cec0b93506664',
        '47f0583ebb1a7d6f8565161acd67c103eb6bd80c9835ff08218d92d876a42c76'),
}
# These cases assert historical Git ancestry, exact pre-projection bytes, or
# declarations of files deliberately excluded from the published tree. Every
# selected ID must exist and execute in the full archived suite (without skips).
HISTORICAL_MODULES = ('test_d570_epochs.', 'test_descendant_transport.',
                      'test_relocation_transport.', 'test_composed_growth.')
HISTORICAL_CASES = (
    'test_composition_coverage.RealCompositionCoverage.',
    'test_core_ratchets.CoreRatchetTests.test_core_growth_and_semantic_path_are_removed',
    *('test_repository_classification.RepositoryClassificationTests.' + name for name in (
        'test_cli_dispatch_does_not_grow_from_reviewed_size_baseline',
        'test_removed_benchmark_assets_remain_classified_in_production_reference',
        'test_pin_revisions_binding_rejects_stale_declaration_and_source',
        'test_pin_revisions_spec_binding_rejects_stale_declaration_and_source',
        'test_publication_script_binding_rejects_stale_declaration_and_source',
        'test_publication_spec_binding_rejects_stale_declaration_and_source')),
)


def flatten(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from flatten(item)
        else:
            yield item


def historical(test_id):
    return test_id.startswith(HISTORICAL_MODULES + HISTORICAL_CASES)


def discover(root):
    return list(flatten(unittest.TestLoader().discover(
        str(root / 'scripts/source-inventory'), pattern='test*.py')))


def verify_archive(root):
    require(root.is_absolute() and root.is_dir(), 'absolute historical checkout required')
    require(git(root, 'rev-parse', 'HEAD').decode().strip() == HISTORY,
            'wrong historical source commit')
    require(git(root, 'rev-parse', 'HEAD^{tree}').decode().strip() == HISTORY_TREE,
            'wrong historical source tree')
    require(not git(root, 'status', '--porcelain', '--untracked-files=normal'),
            'historical source is dirty')
    require(root != ROOT, 'historical authority must be separate from current HEAD')


def verify_ledger(root):
    path = 'scripts/source-inventory/production-ledger.json'
    before = json.loads(git(root, 'show', HISTORY + ':' + path))
    after = json.loads((ROOT / path).read_bytes())
    expected = {pointer: dict(before=pair[0], after=pair[1])
                for pointer, pair in LEDGER_REDACTIONS.items()}
    require(dict(leaves(before, after)) == expected,
            'public ledger differs outside the reviewed redactions')


def verify_public_history(root):
    for name, (before, after) in (PUBLIC_HISTORY | HISTORY_TOOL_PAIRS).items():
        path = 'scripts/source-inventory/' + name
        require(git(root, 'rev-parse', HISTORY + ':' + path).decode().strip() == before,
                'wrong archived history input: ' + name)
        raw = (ROOT / path).read_bytes()
        blob = hashlib.sha1(b'blob ' + str(len(raw)).encode() + b'\0' + raw).hexdigest()
        require(blob == after, 'unreviewed public history projection: ' + name)


def current_inventory(parser, output):
    sys.path.insert(0, str(ROOT / 'scripts/source-inventory'))
    from inventory import scan
    from compare import compare_release
    from production_budget import budget_summary, enforce, load_budget
    from production_policy import check_ratchets
    revision = git(ROOT, 'rev-parse', 'HEAD').decode().strip()
    raw = git(ROOT, 'show', revision + ':scripts/source-inventory/declarations.json')
    report = scan(ROOT, revision, parser, json.loads(raw), raw)
    require(not report['errors'], 'current source inventory errors')
    folder = ROOT / 'scripts/source-inventory'
    delta = compare_release(ROOT, json.loads((folder / 'release-ratchets.json').read_bytes()), report)
    check_ratchets(delta)
    budget = budget_summary(report, load_budget((folder / 'budgets.json').read_bytes()))
    enforce(budget)
    output.mkdir(parents=True, exist_ok=True)
    (output / 'current-inventory.json').write_text(json.dumps(report) + '\n')
    (output / 'current-ratchets.json').write_text(json.dumps(dict(delta=delta, budget=budget)) + '\n')
    print(json.dumps(dict(authority='current inventory', revision=revision,
                          files=len(report['files']), production=report['totals']['production'],
                          errors=0, ratchets='PASS')), flush=True)


def public_tests():
    tests = discover(ROOT)
    current = [test for test in tests if not historical(test.id())]
    routed = [test.id() for test in tests if historical(test.id())]
    require(routed and len(current) >= 50, 'missing current or historical test population')
    archive_ids = set(json.loads(Path(os.environ['RMUX_SOURCE_HISTORY_IDS']).read_bytes()))
    require(set(routed) <= archive_ids, 'historical cases absent from the archive')
    print(json.dumps(dict(authority='current HEAD', revision=git(ROOT, 'rev-parse', 'HEAD').decode().strip(),
                          executed=len(current), routed_to_archive=sorted(routed))), flush=True)
    result = unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(current))
    require(result.wasSuccessful() and not result.skipped, 'current inventory tests failed or skipped')


def replay(parser, output):
    root = Path(os.environ['RMUX_SOURCE_HISTORY_REPO']).resolve()
    verify_archive(root)
    verify_ledger(root)
    verify_public_history(root)
    output.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, SOURCE_SYNTAX=str(parser),
               SOURCE_AUDIT=str(output / 'historical-fixtures'), GIT_NO_REPLACE_OBJECTS='1')
    for key in list(env):
        if key.startswith(('RMUX_IDENTITY_', 'CARGO_TARGET_')) or key in (
                'CARGO_TARGET_DIR', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER'):
            env.pop(key)
    # Enumerate in a separate process so no archived module can shadow a current
    # implementation in the following current-tree run.
    listing = "import unittest,json; s=unittest.TestLoader().discover('scripts/source-inventory'); " \
              "flatten=lambda s: [t for x in s for t in (flatten(x) if isinstance(x,unittest.TestSuite) else [x])]; " \
              "print(json.dumps([t.id() for t in flatten(s)]))"
    ids = json.loads(subprocess.check_output([sys.executable, '-B', '-c', listing], cwd=root, env=env))
    require(len(ids) == len(set(ids)) and len(ids) == 193, 'incomplete archived population')
    ids_path = output / 'historical-ids.json'
    ids_path.write_text(json.dumps(ids, indent=2) + '\n')
    print(json.dumps(dict(authority='historical source', revision=HISTORY, tree=HISTORY_TREE,
                          tests=len(ids), current_head_credit=False)), flush=True)
    tested = subprocess.run([sys.executable, '-B', '-m', 'unittest', 'discover', '-s',
                             'scripts/source-inventory', '-v'], cwd=root, env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    (output / 'historical-tests.log').write_text(tested.stdout)
    print(tested.stdout, end='', flush=True)
    require(tested.returncode == 0 and 'skipped=' not in tested.stdout,
            'historical inventory tests failed or skipped')
    # The registry's fail-closed parser requires the final unittest OK summary
    # to terminate stdout. Emit inventory details before that final population.
    current_inventory(parser, output)
    env.update(SOURCE_AUDIT=str(output / 'current-fixtures'), RMUX_SOURCE_HISTORY_IDS=str(ids_path))
    subprocess.run([sys.executable, '-B', str(Path(__file__).resolve()), '--public-tests'],
                   cwd=ROOT, env=env, check=True)
    verify_archive(root)
    verify_ledger(root)
    verify_public_history(root)


if __name__ == '__main__':
    if sys.argv[1:] == ['--public-tests']:
        public_tests()
    else:
        replay(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
