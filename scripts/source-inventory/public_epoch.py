"""Content-bound public projection; private commit IDs remain archival locators.

This is a separate authority for the exact published Rust/Cargo input population,
not a claim of Git ancestry or an independent replay of the historical R2 proof.
The ordinary private-history path is used whenever its activation object exists.
"""
import json
from pathlib import Path
import re
import subprocess

from model import canonical, digest, git

TOOL = Path(__file__).resolve().parent
PREFIX = 'scripts/source-inventory/'
ACTIVATION = '330141c0eb1eeb3f709dc12172795a040dd21f05'
POLICY_SHA256 = '2417461c650f8cf24abe8b65a14c095b58fed2ca69a5bb002f0fd21ef5b10729'
SOURCE_SHA256 = 'd9785cf97b6c6ad9c976978b2b4885b7b347ceb304087291e14e9fc7a88d3682'
SOURCE_VIEW_SHA256 = '79aecceff5cafb459895d59061c0eef3f28a1f9adf8f49d9368d990251d8ffc4'
SOURCE_ADMISSION_SHA256 = '22016314c6950117bd145f378eec93f22d2eef2d2aeb4186ff7b2b4d8063fe87'
SOURCE_ADMISSION_V3_SHA256 = 'abe5e16c420f3c41d4c53c8eacbcabe586b7b6cec8d080d0c08d7a0635601855'
PINS = {
    "relocation-revisions.json": "04bfea86982c75e3d04de491741ea97270b483187051aa4b52c080c721df99e5",
    "consumer-additions.jsonl": "e64bfa29d1080e4813ac64df4b054840fb430bf39cfcd5e546b1615514bf2b1f",
    "proof-epochs-d570.json": "361c42e4cbf3f156e6e78c2275caec4a65ee81d35cf292f9027004d0758b2705",
    "relocation-proofs/pass263.json": "d1cbcda59fafb242c5a273c450cce9f0f7fd3f94b49d5911fb0454a91833dcdf",
    "relocation-proofs/pass264.json": "5152e2bc9136ea9e7bdf98877fb0b57cf871f8cfb58ebf3697ceec060635985d",
    "relocation-proofs/review263.txt": "cf9807f9de220fe9f8e23d8a28a28aa6e65939d401c92b4c24ddc8718f516ac8",
    "relocation-proofs/review264.txt": "493f79a9ff869770bd4238bc44582a8f06d55e80ddfcee2b1c2ded97b0182979"
}


def available(repo, revision):
    result = subprocess.run(['git', '-C', str(repo), 'cat-file', '-t', revision],
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    return result.returncode == 0 and result.stdout == b'commit\n'


def invert_changes(source, changes):
    """Undo exact add, edit and delete tuples in Git's recursive path order."""
    entries = {}
    for entry in source:
        header, path = entry.split(b'\t', 1)
        if path in entries:
            return None
        entries[path] = header.decode()
    seen = set()
    for row in changes:
        path = row['path'].encode()
        if path in seen or entries.get(path) != row['after'] or row['before'] == row['after']:
            return None
        seen.add(path)
        if row['before'] is None:
            del entries[path]
        else:
            entries[path] = row['before']
    return [entries[path].encode() + b'\t' + path for path in sorted(entries)]


def source_population(repo, exact, source):
    """Bind separately admitted exact tuples back to the unchanged source seal.

    The derived view is separately sealed and tracked. Reversing its declared
    entries must recover the entire historical population, including modes and
    paths; neither another Rust change nor a repinned view can pass this check.
    """
    fingerprint = digest(b'\0'.join(source))
    if fingerprint == SOURCE_SHA256:
        return True
    name = 'public-source-view.json'
    raw = (TOOL / name).read_bytes()
    view = json.loads(raw)
    if (digest(canonical(view).encode()) != SOURCE_VIEW_SHA256
            or view['schema'] != 'rmux-public-source-view/1'
            or view['origin_source_sha256'] != SOURCE_SHA256):
        raise ValueError('public source view seal differs')
    if fingerprint != view['source_sha256']:
        name = 'public-source-admission.json'
        # Older v1 snapshots need no v2 declaration. A missing declaration
        # cannot admit a different population.
        if not (TOOL / name).is_file():
            return False
        raw = (TOOL / name).read_bytes()
        view = json.loads(raw)
        if view.get('schema') == 'rmux-public-source-admission/3':
            if digest(canonical(view).encode()) != SOURCE_ADMISSION_V3_SHA256:
                raise ValueError('public source admission v3 seal differs')
            # Two of the four paths changed again. Recover the v2 population
            # before applying its independently pinned four-tuple inverse.
            if fingerprint == view['source_sha256']:
                source = invert_changes(source, view['changes'])
                if source is None:
                    return False
                fingerprint = digest(b'\0'.join(source))
            view = view['previous']
        if (digest(canonical(view).encode()) != SOURCE_ADMISSION_SHA256
                or view['schema'] != 'rmux-public-source-admission/2'
                or view['origin_source_sha256'] != SOURCE_SHA256
                or view['policy_sha256'] != POLICY_SHA256):
            raise ValueError('public source admission seal differs')
        if fingerprint != view['source_sha256']:
            return False
    if raw != git(repo, 'show', exact + ':' + PREFIX + name):
        raise ValueError('public source view differs from tracked bytes: ' + name)
    normalized = invert_changes(source, view['changes'])
    return normalized is not None and digest(b'\0'.join(normalized)) == SOURCE_SHA256


def projection(repo, revision='HEAD'):
    return projected_source(repo, revision) is not None


def projected_source(repo, revision='HEAD'):
    """Recognize only the sealed public input population; never rescue private errors."""
    if available(repo, ACTIVATION) or not available(repo, revision):
        return None
    exact = git(repo, 'rev-parse', '--verify', revision + '^{commit}').decode().strip()
    if revision != 'HEAD' and (not re.fullmatch('[0-9a-f]{40}', revision) or exact != revision):
        raise ValueError('public projection requires an exact commit')
    entries = git(repo, 'ls-tree', '-rz', '--full-tree', exact).split(b'\0')
    source = [e for e in entries if e and (e.split(b'\t', 1)[1].endswith(b'.rs')
              or e.split(b'\t', 1)[1].split(b'/')[-1] == b'Cargo.toml')]
    if not source_population(repo, exact, source):
        return None
    policy = json.loads(git(repo, 'show', exact + ':' + PREFIX + 'declarations.json'))
    source_policy = dict({k: policy.get(k, {}) for k in
                        ('crate_roles', 'cargo_manifest_fixtures', 'rust_roots', 'includes')},
                        files={k: [p for p in v if p.endswith('.rs') or p.endswith('Cargo.toml')]
                               for k, v in policy['files'].items()})
    if digest(canonical(source_policy).encode()) != POLICY_SHA256:
        raise ValueError('public source classification differs')
    for name, expected in PINS.items():
        tracked = PREFIX + name
        if (digest((TOOL / name).read_bytes()) != expected
                or digest(git(repo, 'show', exact + ':' + tracked)) != expected):
            raise ValueError('public projection input differs: ' + name)
    return digest(b'\0'.join(source))


def chain(repo, path, historical, proofs):
    """Authenticate published evidence without manufacturing its missing old objects."""
    if not projection(repo):
        return None
    if digest(path.read_bytes()) != PINS['relocation-revisions.json']:
        raise ValueError('public relocation chain differs')
    for name in historical[0]['proofs']:
        if digest((path.parent / 'relocation-proofs' / name).read_bytes()) != PINS['relocation-proofs/' + name]:
            raise ValueError('public relocation proof differs: ' + name)
    # Validate every locally available committed version, including deletion and
    # restoration. A depth-one clone proves only its sealed visible snapshot.
    for revision in git(repo, 'log', '--format=%H', 'HEAD', '--',
                        PREFIX + 'relocation-revisions.json').decode().split():
        if digest(git(repo, 'show', revision + ':' + PREFIX + 'relocation-revisions.json')) != PINS['relocation-revisions.json']:
            raise ValueError('public relocation chain history differs')
    record = dict(historical[0], **{k: historical[1][k] for k in
                  ('manifest_sha256_before', 'manifest_sha256_after')})
    record['public_projection'] = dict(schema='rmux-source-public-projection/1',
                                       source_sha256=SOURCE_SHA256,
                                       historical_ancestry_verified=False)
    if proofs:
        record['proof_epochs'] = proofs
    return record


# This independent seal binds a public view to its unchanged historical digest.
DECLARATION_VIEW_SHA256 = '2f768b49b77ce51ef7955ea8afed876bee391aedbb453d269c76525581ef4220'
DECLARATION_ORIGIN = {
    'revision': 'cd227208a6e93da1cf28b26585d2cd7380bc56a9',
    'path': 'scripts/source-inventory/declarations.json',
    'sha256': 'e2b3b0af7ad169fb89553bcb8b55e845b709a4227d25f50dd82cbd95c72c74d0',
}


def declarations(repo, selected):
    """Return the sealed derived policy, never claim its bytes have the origin hash.

    Other historical bases and declaration additions require their own authority;
    current declarations and the private-history reader remain independent.
    """
    if not projection(repo):
        return None
    raw = (TOOL / 'public-epoch-declarations.json').read_bytes()
    tracked = PREFIX + 'public-epoch-declarations.json'
    if raw != git(repo, 'show', 'HEAD:' + tracked):
        raise ValueError('public declaration view differs from tracked bytes')
    envelope = json.loads(raw)
    metadata = envelope.pop('public_epoch_view', {})
    content = dict(schema=metadata.get('schema'), origin=metadata.get('origin'),
                   declarations=envelope)
    if (set(metadata) != {'schema', 'origin', 'sha256'}
            or metadata['schema'] != 'rmux-public-epoch-declarations/1'
            or metadata['origin'] != DECLARATION_ORIGIN
            or metadata['sha256'] != DECLARATION_VIEW_SHA256
            or digest(canonical(content).encode()) != DECLARATION_VIEW_SHA256):
        raise ValueError('public declaration view seal differs')
    if (not selected or any(row['declaration_additions'] for row in selected)
            or any(row['declaration_base_sha256'] != DECLARATION_ORIGIN['sha256']
                   or row['declaration_base_revision'] != DECLARATION_ORIGIN['revision']
                   for row in selected)):
        raise ValueError('declaration snapshot unavailable in public projection')
    return canonical(envelope).encode()
