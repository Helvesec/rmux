"""Identity fixtures must reach their assertions inside and outside a gate."""
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

import candidate_identity_harness as harness
import test_candidate_identity_manifest as manifest_tests


class GateFixtureRegression(unittest.TestCase):
    def test_harness043_projection_accounts_for_every_reference_pin(self):
        raw = (Path(__file__).resolve().parent / 'fixtures/HARNESS043.json').read_bytes()
        self.assertEqual(hashlib.sha256(raw).hexdigest(), harness.MANIFEST_SHA256)
        record = json.loads(raw)
        self.assertEqual(record['head'], harness.HEAD)
        active = record['files']
        self.assertEqual(active['scripts/candidate_identity.py'], harness.SCRIPT_SHA256)

        projection = record['projection']
        commit = 'd9f8563c07478319ed595c56cbe4cbeba1d483a7'
        original_sha256 = hashlib.sha256(HARNESS043_0_11_0).hexdigest()
        self.assertEqual(original_sha256,
                         '42eace034eece187fd92df8a544a887733042f4c0ab09a194235a18a570f5295')
        reference = json.loads(HARNESS043_0_11_0)['files']
        self.assertEqual(projection.get('reference_commit'), commit)
        self.assertEqual(projection['reference_manifest_sha256'], original_sha256)
        self.assertLessEqual(active.keys(), reference.keys())
        omitted = {p: h for p, h in reference.items() if p not in active}
        replaced = {p: reference[p] for p, h in active.items() if h != reference[p]}
        self.assertEqual((len(active), len(omitted), len(replaced)), (320, 18, 10))
        self.assertEqual(projection['omitted_files'], omitted)
        self.assertEqual(projection['replaced_file_pins'], replaced)

        # Pin the complete 0.11.1 path-to-hash map independently of the projection.
        expected = {p: h for p, h in reference.items() if p not in OMITTED_0_11_1}
        expected.update(REPLACEMENTS_0_11_1)
        canonical = json.dumps(expected, sort_keys=True, separators=(',', ':')).encode()
        self.assertEqual(hashlib.sha256(canonical).hexdigest(),
                         'b95f8f6274dcb9054628c51095737a13afa599d9b939e19ba7da7ac823fe5fa4')
        self.assertEqual(active.keys(), expected.keys())
        for relative, digest in expected.items():
            self.assertEqual(active[relative], digest, relative)

    def test_provenance_fixtures_reach_their_positive_and_negative_assertions(self):
        names = ('test_candidate_build_probe', 'test_candidate_empty_metadata',
                 'test_candidate_producer_history')
        suite = unittest.defaultTestLoader.loadTestsFromNames(names)
        output = io.StringIO()
        result = unittest.TextTestRunner(stream=output, verbosity=2).run(suite)
        self.assertTrue(result.wasSuccessful(), output.getvalue())

    def test_standalone_fixture_owns_fresh_context_without_changing_outer_gate(self):
        inherited = dict(RMUX_IDENTITY_HEAD='outer-gate-head',
                         RMUX_IDENTITY_SOURCE='/outer-gate-source',
                         RMUX_IDENTITY_TARGET='/outer-gate-target',
                         CARGO_TARGET_DIR='/outer-gate-target',
                         RUSTC_WRAPPER='/outer-gate-wrapper',
                         CARGO_TARGET_FIXTURE_RUNNER='/outer-gate-runner')
        with patch.dict(os.environ, inherited):
            outer = dict(os.environ)
            fixture = manifest_tests.StandaloneManifestIdentity()
            fixture.setUp()
            env, target = fixture.prepare()
            self.assertEqual(env['RMUX_IDENTITY_HEAD'], fixture.head)
            self.assertEqual(env['RMUX_IDENTITY_SOURCE'], str(fixture.repo))
            self.assertEqual(target, fixture.g.target_directory(
                fixture.repo, fixture.head, target.name))
            self.assertEqual(dict(os.environ), outer)
            # Isolation belongs to the fixture. The production entrypoint
            # must still reject an inherited identity before the scenario.
            rejected = subprocess.run(
                [sys.executable, str(manifest_tests.SCRIPT), 'with-manifest',
                 str(fixture.manifest), '--', sys.executable, '-c',
                 'print("scenario reached")'], cwd=fixture.repo,
                env=outer, capture_output=True, text=True)
            self.assertEqual(rejected.returncode, 86, rejected.stderr)
            self.assertIn('requires a fresh identity context', rejected.stderr)
            self.assertEqual(rejected.stdout, '')


# Public 0.11.0 scripts/fixtures/HARNESS043.json, byte for byte, including
# the final LF. Keep both release snapshots usable in a checkout without Git.
HARNESS043_0_11_0 = b'''{
  "head": "d2977a2ff564249d75dcbb53f73912af9fbcebe9",
  "review": "R1-190 PASS",
  "archive_sha256": "474a941e88605bf28b19a0f82e1ae18d1bfba1b3844ebfeba5e8f746520ca41d",
  "files": {
    "scripts/native_input_windows_buildscript.py": "8c0dba8f54d6ebed33141b541a8d915dde9e2e4ab2a2514b41a808a239a2f1c5",
    "scripts/gate-windows-fast.ps1": "cf3f283fbb588eab0384f5de0a87a265bdfddbad684ab23ad50334ce4522d6fb",
    "scripts/package-unix.sh": "2e190308b1ffe8bafc50a6cf1bf19160894aef7f529a66569cde584940d559a1",
    "scripts/test_candidate_compiler_output.py": "e8890f1193b48fa7e7bf0bf0b041ebe2493c971d6ce95a78abb307b24111aec7",
    "scripts/test_candidate_cargo_runner.py": "cb80d707b9e7789b155f382d8110e35ff840666fbfec4e8b229c3ffd6eabc9cd",
    "scripts/test_candidate_consumer_boundaries.py": "d25c3467bf431fa75a778abb160e6a52109a16dd564658f9c912174cf617e53d",
    "scripts/ratatui-rmux-budget.sh": "56ceab2d08642b1edbb216b572b85437f488eb3ee50fe73bdcc631d59425702e",
    "scripts/test_candidate_stamp_cache.py": "4840faaf158bd96d5475bc7abf06d3e554e7a98ddbd80e8a7677146f37a486db",
    "scripts/check-changelog-release.py": "ffbf2d6598a773d7b94516c4f37d0d6c14539b0a859334a418832d3531ff1a74",
    "scripts/test_native_input_alias_neighbors.py": "b896f175ffb118d58d5fa63c30ab6b63c1be51a1212bc3bcd1762ce7e77e9b7d",
    "scripts/native_input_windows_trace.py": "dadc332e8f80896477ebb431a2c7b15feca35387bc3c1d0d12e3770c516ad0d3",
    "scripts/no-debug-assert-side-effects.sh": "09a95804af74fa65736bf706954d0ef81691e98aee3d902c333998424b6af9c4",
    "scripts/generate-homebrew-formula.sh": "cd9902a2e5edef5808708650b936fda8371ec5de5d102fda658d76703e0a1bb1",
    "scripts/candidate_identity_cache.py": "3f4038e30617a33f27d5d82420f6e4d16d9b5e6c4f30d8d7b0af269c5fac80e5",
    "scripts/windows_ctrl_matrix.ps1": "aa786b87d411fd02f67d84eaaa0e546b4d12704126aa28a5ac209d7c13d8a10c",
    "scripts/test_candidate_windows_doctest.py": "512359749985962872d987103de99a16d7ae707571c4ebc0b6e75243ec9746b7",
    "scripts/cfg-check.sh": "6bb900e1314c870c2ea5ac28c6122761edb84304853c40eb06ef75936abb66a1",
    "scripts/kitty_corpus.py": "6966f8e2df8e609dbdb196d8ab1042dd5fc1e8caaf8a936eebb98daa907f84e8",
    "scripts/test_native_input_collector_consumer_launch.py": "df48235c66e5cdeecba7ff3e061aaff08fb65f42000c7bbe5cba90811526067a",
    "scripts/test_candidate_doctest_runner.py": "4c708e1b615341f9da799bd24f54352989262cb42f141ecd64cf9f74e5a650f8",
    "scripts/candidate_identity_retention.py": "2ce3950295c640ad2ce84afd1045283cf683fcaa5f873955ad984b4fb53e7d5c",
    "scripts/no-network-in-runtime.sh": "cdf8ef56d8a0fff946162fee39506d8ef6104824dd85abcbdc1321c43a3fbf86",
    "scripts/test_candidate_identity_stamp.py": "fe1c6cf7a1e2e9b066c0b8df8d4a136fafeb42478de49a00350f1a88f0586b33",
    "scripts/generate-chocolatey-package.sh": "0592a6ea751526b62630117deb55a74ea82ec8a099fd5c1b5b49c7551d9b4f22",
    "scripts/native_input_collector.py": "298c84f278c91d60b81ae8889dc0dc49adf8017f1baf27ac8f350016562564d4",
    "scripts/release-local.sh": "b0145ea1a5067f3c5a3e43fb26ce6783c2ae92bed9d6ddcc562b976c1ebf0305",
    "scripts/native_input_windows_command.py": "e5b8873a57eddcba137f83f1946a1d0199598978f4c0527d45ebf6b372e2fcd2",
    "scripts/test_candidate_identity.py": "8168affe3edffc24f74d2fe4722cb27cb98c38ea6f621a02f51ab7e03a69b5cc",
    "scripts/test_native_input_collector_windows_evidence.py": "efecde2950beaecea40f69f0edf078171c807e4a09904ca5d1c2c3940485576f",
    "scripts/check-worktree-hygiene.sh": "29bc5d3e75762a7a74f155ebb558d39e5402dfbc17146fca1397ae84ba6029a5",
    "scripts/native_input_rust_consumer.py": "ec5d9405b90884e3e0e9c51c4b126d89badda392d00b0205c2dce77b6d0e4979",
    "scripts/test-kitty-conformance.py": "4e2aed3fe26aa443eafe1dd621455e646e8da34b54f116aae2228b517af48ce6",
    "scripts/release-review-gate.sh": "05a6a32ef041fdd09fd9de9d4c1cc664f6c45e890b7110a494e2b655fc7002ae",
    "scripts/tiny-cli-cwd-routes.sh": "9fe23265ea0a57ce0e11852db6ebd5400a890cc3e6571ae78e11f3518fa266be",
    "scripts/test_candidate_jobserver.py": "2706320529581b2b48a3bed366bf11388223e37e1c5f6a7f6b9f604e5072a14d",
    "scripts/test_native_input_collector_git_index.py": "e5653e62a2f4c1e083a43252313bdea777eed1356c0cd84c1322858af260cd05",
    "scripts/verify-package-repository-base.sh": "d0dd39c90eabe52744d7a8584c58c713c20fa706df53a414fd87d1ff04892000",
    "scripts/test_native_input_collector_consumer_module.py": "7177880d2198e67470a704256b33dd36c481365d4b725a8a27fea2ef536ca273",
    "scripts/verify-debian-package.sh": "284a58f0e31bf67ebf56c0f74fc549dc8bb22aa4117c75c14678ee45aa9b7149",
    "scripts/release-review-gate-windows.ps1": "875dc473ef487ef31f89b02c8aec52316bcd0244e8e24b258a047b716be58c73",
    "scripts/installed_consumer_packages.py": "4c320d7f5c9277e06939e3285316cc289817475c36b07ba49e658da0c58b5952",
    "scripts/test_candidate_transitive.py": "3fed6e73296127381df704660c68d42d2ae78654cb5037d4bba24af83c9d7f85",
    "scripts/candidate_identity_paths.py": "0985ac8b8864403494b6de2155018abb1747bbeb2efa96711cda06572c20e254",
    "scripts/validate-scope.py": "0ac3a48b1be903b646f4b1dda6c86b39a15d419e748a8bfbb7ff0cc57faafb11",
    "scripts/tmux-compat-linux-check.py": "9ca385b558cdf280640c97a0d7a9114d2f21db4426a293a3ca15c7b6717fedc4",
    "scripts/public-api-gate.md": "bc951a0e8b11d1014bfe51163ce9bf26f371373ce6320a986921a1fa908353eb",
    "scripts/check-perf-baseline.py": "336805c08e0cb3388c09efd673c8c7ddd39c58ea96b66a71756dc29d646e4f2d",
    "scripts/apt-repository-inventory.sh": "82e0d8e6ea2d6253d5db56db0242790a35fd326f4b340375b69ce842de290ffd",
    "scripts/check-tmux-release-ledger.py": "12b7b98ec66cfd922e4eb6cfeca4ea288df46e06a86072fee38befd8cd7f633b",
    "scripts/test_native_input_collector_windows_consumer.py": "a45d4a4c33021efdc7d4219c46ceefaf4080b45de6e9acfd8c7e5f628b607078",
    "scripts/build-web-crypto-wasm.sh": "a2ea3fce61df7c337ff968d702b3a758204e82e5670df50656ea69f0c9a0264e",
    "scripts/check-perf-current.py": "4514aaeb50ff76c70d2bb6d896c79a19821be62cbdd3416d68d98191d0c8a08e",
    "scripts/test_candidate_consumer.py": "b2c8effe2643075f248c28ec9bacc1ba5ef31791ed55a1049d6c5c0bfe43670a",
    "scripts/generate-apt-repository.sh": "d7467e48523052240f0e710f2e1f58fb800fb1fc6b7f900319a84b7f68fa5084",
    "scripts/test_candidate_identity_warm.py": "0dcba22efd2a86a07bc8e1657703bfe1078b5293645751b96317489cfa1548ad",
    "scripts/test_native_input_collector_child_session.py": "8d2a2597f0e25aefbe0d81ad5290dfa35f66a8b71a06cef7a2eb8b7c122470c1",
    "scripts/candidate_identity_units.py": "3a8fe2b550329c6486ba5bad1350b3e207fc5e9a683fe5f924a9166454c697bf",
    "scripts/installed_consumers.py": "377e1c14b0214c9f625c0224036cfd4d9afbbb8af556d5bffbaeb6232616d5d2",
    "scripts/test_candidate_build_identity.py": "ade1b215cc44346106feb10fdde6903a110c815e25abc2f8f091be6f651537af",
    "scripts/check-kitty-conformance.py": "ad5c1fa61324a1d8b597fe6f7e734776f72ec08219a9b46e24ae8f5579a1da10",
    "scripts/package-windows-archive.ps1": "906be9a71909ff58403119babff80a49b1743abbd78958d92e341db44c00b0b3",
    "scripts/check-platform-neutrality.sh": "90aa994a0aecf3564a2d50001f52924d6c9ed2a7079097d8a1364aa3d3a77e95",
    "scripts/test_candidate_empty_metadata.py": "106a841dba306a6678b6fc610024e9e60314e2a4139ed9b586ad5786111cd7fc",
    "scripts/test_rust_parental_wait.py": "52d9c77dd47d94f61b9822c9b4ade1e2cfe6a91ac0ae20413b39e5e7a9c7279e",
    "scripts/generate-scoop-manifest.sh": "ed1870e83b090c408d6f9a4fbb9a48024022288a6a06cab720898060dfbac73f",
    "scripts/file-size-report.sh": "23fc7ef9cbca664bfe5200ee91dad00ffcaecf92e1885a8be2d13bd69ef41729",
    "scripts/test_native_input_collector_build_script.py": "d9c782daaba86a03f7b0e70acf21735b4df4102cd8b8db904f493d9866ccf920",
    "scripts/check_candidate_cleanup.py": "e8c8ac949100d34d2544b8bda8a172f6e425db3fe68c5876e7c88ad0605448cb",
    "scripts/smoke-issue34-responsiveness-unix.sh": "240dd782fb5f5322a628f96f7b9ec147731769d8309ffe104f6248865c9618c4",
    "scripts/test_rust_parental_wait_neighbors.py": "6760eec7fa04e1e9ba3721bfc62be8e95d97088fdad19c39a42d0cb898e5e35e",
    "scripts/public_api_gate.py": "53ccbb96333bbd92e8c9209761da730db20d3df13164ddc736a15d65ff49ae3a",
    "scripts/candidate_identity_buildscripts.py": "bfbe74e925ed0550106d5e9577fd07d1bd87983b95f4dee342cc2503e5c74271",
    "scripts/test_native_input_aliases.py": "11e31f6d2208435353d6ffd18166f3ce3b5f0760d64385a35c44b22fde6b6040",
    "scripts/toml_reader.py": "5b30a806a5e763926de4b12d4a4bab450162c9b56f136f9c3eb6032608bd18e2",
    "scripts/test_native_input_collector_windows_argv.py": "07908e1d85e5fe91822e094232fb1aa051572a520e174eea933954f0b89e70d5",
    "scripts/audit-await-holding-lock.sh": "f954974891a2bfc0c810da92136c9cc2ad6d0cd02f158eaf1940c5f902d3a926",
    "scripts/verify-rpm-package.sh": "0e77e86f9c21ac43f5799de0a78074704116d6b0144121673a40a776a7e591fa",
    "scripts/test_candidate_generated_retention.py": "15e85c5759cb54d9faf14da50bf7cc47edc22af1c33d53b5ddefceea91e21ada",
    "scripts/retain-linux-package-history.py": "6d145ac1f7dfe58ca565970d26bb4f4ad096eb87e051d6636aec6a1a5e6594dd",
    "scripts/smoke-sdk-v1.sh": "7afa47b2cb405791cdae899549f5377a5a5ad45f2ba274c5e4208deb61138176",
    "scripts/verify-release-ref.sh": "a1ee60e31814a5a36f8a40dbeb92a11c41274afc65674eaaa858d5bb8530ef80",
    "scripts/candidate_identity_process.py": "ac3cc0605ead787961a6542fdde6341c80172647ffe423441f4ead551a614c3c",
    "scripts/perf_artifact.py": "e214ea9a8b81173c99bc5063e3db1f90aeb097521445cecababeb19ad390d25e",
    "scripts/test_candidate_windows_path_boundaries.py": "a78b8389c7b0c1c23a01cdedb283f3f12ee7be738dd126a8a431be9ebde0532a",
    "scripts/install-unix-archive.sh": "99fa0431d5f577c12b40a61b202e9a51c10d105b67975664ffece1f5207bdaae",
    "scripts/test_candidate_cargo_freshness.py": "b92a74b1e244a0028344b9c9191b54644ad788b1da2cc208225f1c6c275b3f86",
    "scripts/perf-bench.sh": "3f16346245acb6898ceddad074abf8efddb27b8491cbca9c8c1b99946086381d",
    "scripts/glibc-symbol-floor.sh": "17dd033033bbfa192f8170bb970478e13465b4bfb77fe3988d324aad55192c18",
    "scripts/test_candidate_registry_case.py": "3130a7a3da4efa76a7634f204e6a0e2d07cafe615a95e097a0f16c947399b12c",
    "scripts/test_candidate_build_probe.py": "afd9ec2791793338599d43f5e79e027a5d8eee7ac3a3f697f7b91a4588e76585",
    "scripts/check_candidate_override.py": "4318ce7c80531a47aae6d8096c5e3569eef723751b3c152a594baaf4d2c4962e",
    "scripts/installed_consumer_checks.py": "33e4e1cea8820fd6d1016a3b60c0408b1e7b455b8c379ed97b77d9d43bd803ae",
    "scripts/assert-cargo-filter-nonempty.ps1": "cbfb950d6bace7b42aec206fa95f7b4dbcff8a882d6a66a731511cb09caebdf2",
    "scripts/native_input_windows.py": "79e144fd3d3de38d9ce320add57a7926ad15467ac00746c543743d55884ffc1f",
    "scripts/public_api_policy.py": "8aabe4646fdc06c1bfd7220303a9a158f3193507f39cbc808cd6b3b9ac9d5657",
    "scripts/candidate_identity_windows.rs": "a175a9ed85408ce4a247ad56564af0761e5337d4e68db7c11ddef1804d22d429",
    "scripts/test_native_input_collector.py": "3f17340c953c895627ef5c7d31dafa76b490e08295dd0c783726664d8ac61310",
    "scripts/verify-release-tag-protection.sh": "bf4c6e58fe4dfa3f228554d21c7bf00ac4a27d4de989c5e83dce48580549cb04",
    "scripts/perf-provenance.sh": "251cca2b2d1917cd0b33eab49ddfb71b7a125325e8fc221aa2179970a6c505c9",
    "scripts/install-windows.ps1": "8ee6cdf462c2117ee7ecf32b1fdbadaa079ce61e4495c12d6f71654e2355cec2",
    "scripts/test-conpty-packaging.ps1": "b5a6fdfd717ae76bf6e91a6f1b4e621316577d23a3eb40b7de7e2008cb8343e5",
    "scripts/test_native_input_collector_consumer.py": "4c30a1a07d4313049008930600edc4bcccfbd271d8f890f3267c029c2ad80822",
    "scripts/smoke-installed-rmux.sh": "de269c15769e8c1b5927029e9847f634ff9774712659577663b8a11671a27870",
    "scripts/test_candidate_tracked_source.py": "7f539d06ed0aad954caefa78cd84ab75aec8ba90e4cc75923fbabb27c7900f54",
    "scripts/smoke-snap-package.sh": "434e9fa40c88f6fa58ab0605c4167393d225e714dec2bd8f0aaeffc3b23f1776",
    "scripts/check-release-versions.sh": "1dcafee0663e872f7ac338f0422f1b772e768ce074027a2e067ffb2443febf14",
    "scripts/smoke-unix.sh": "0f42a2aea5786160dcb9fdfe9d0a22180b2ae688711a21014e3b3efccca683c7",
    "scripts/smoke-config-corpus.sh": "2e84fabaaa366532989b94388fd8dbbe32ade546fa4b5ba53c16af92125dd48d",
    "scripts/smoke-linux-glibc-baseline.sh": "06cb9707f1087dba627b6bd72888c933934fb93e9e0f673e84dd7409eac6138f",
    "scripts/test_candidate_payload_path.py": "3ec2afb6323ef08abbb44948327abd939d96fd042f44cbc784805f855604b6fe",
    "scripts/verify-package-windows.ps1": "b3a8ea7d95304fab6cd1631248f94794703f25ba3dff49ad19d7f5ef3b857534",
    "scripts/test_candidate_publication.py": "22664e5a48f3536076c044f2212ee50cd3f696e79eb2dfe9e8c47030db0b9dec",
    "scripts/verify-package.sh": "db42737df674880b2bb5d0bf34db6ab7e8ed1c72ecef5d0cb622df83ab64c5dd",
    "scripts/test_candidate_depinfo_paths.py": "8073c7c8338e1549c092efbfedc44686121c9005e4104fda281cf211a0b75927",
    "scripts/native_input_windows_process.py": "50eb81f2d017e556495b19cdf49269f09d7938042cff97b6c0a6403f9eb1c12e",
    "scripts/generate-rpm-repository.sh": "b798808f3984a35242be31f4c6146044589913c903a8c862379b8d9abaf428d9",
    "scripts/native_input_windows_consumer.py": "ee65f9ee76dcbb5a0f9d81aaf05845eef46d1e7e861311e863751c1153d4b924",
    "scripts/validate-winget-manifest.ps1": "186d88370e40d0b4f7f038f7c5519e8d13639e0c3c7a63a35b11e09d26ce4fb0",
    "scripts/test_candidate_windows_path_budget.py": "91f789f65c5f062d9a51cc3984d25d4b5e0d4ea9348c99ce378842fbc558b7ed",
    "scripts/smoke-rss-fd-drift-unix.sh": "16688ca7a2dcaa473376e71554ae94ff9775cdb0d99651046c346f624a699fb9",
    "scripts/package-debian.sh": "21e12d7d8aceac32dc51ce32ccf2b38d8589973bd3ce7ef522aa0cfaccf45ac0",
    "scripts/test_candidate_command_isolation.py": "c8e0e138c252d4078898dd268232b2fb4dd3251c7406b199dc1cdaf0cc0f4478",
    "scripts/smoke-installed-rmux.ps1": "65961a110c2034b313cdd03d47d76df6c5fe1f76911ebb125c42928bb4ae0c8f",
    "scripts/check_candidate_direct.py": "b8a15f233e901607b0018964639bb21c30cd6a62488f41a420e71ebc9e90893b",
    "scripts/unsafe-check.sh": "825bfe713c4f00e5091b7b5e7d8781448dd4b9af74c1c8ad6ef676a62c8deb02",
    "scripts/gate-unix-fast.sh": "e3c62deac5671008b23816f593aa070fe3f709811b6838e16c8395c0b5885277",
    "scripts/generate-winget-manifest.sh": "372217694ad6d4e6c72f3bca6ff2266f3b6464825dfaded7b1b5ddf3a8ba4d46",
    "scripts/assert-windows-static-crt.ps1": "38145ac22ed9a8f17675e6d80858543abb9e6d228889cebd8bf4b5aaa6cee586",
    "scripts/release-identity.sh": "38a2c34185179e744c8bc13b132cd3dc2894a5b53bdf65de5ceaecf582ed18da",
    "scripts/smoke-paste-runtime-unix.sh": "96cc149109fda4be184c5477a3d0308cec9dc878a34679f1ede6a5ee931b5821",
    "scripts/test_candidate_windows_retention.py": "43d5d4c86035295ba7b6d4e52e548493fdb6d70317c6072f11a347aeefce145d",
    "scripts/test_candidate_launch_provenance.py": "7a4e57335f2a0896182f4df5a43542e241a6985b64381a85dfe0138759e3dc11",
    "scripts/test_native_input_collector_child_neighbors.py": "f80450cf200dd33ac1fe34e5e936ad6620661a2d2ecc91a909272c1ec473a1eb",
    "scripts/test_native_input_collector_windows.py": "58ed4293562909d30cc3597e55b86390bcf4fb8b63051e51bc532649733e8e48",
    "scripts/run-nextest-package-smoke.ps1": "4035147580b427df85fd294743641d3c81c5e74f53716069eb56a7b8da7987c2",
    "scripts/smoke-issue34-slow-attach-unix.sh": "4d785ab96192562a33bd5c91e539d13e99dbbf3afb1a48291e1de41890e98904",
    "scripts/test_candidate_metadata_order.py": "a027bbcfeb51e7551545e726dc756c65ad916c03614a8cba021821bc461c3e8b",
    "scripts/package-windows.ps1": "ea24fd57c78edfb27217954fa421a26acafd11ef499e9549e36012d49429b057",
    "scripts/public_api_consumers.py": "9fcc7750b6ddb7eff56013a640b8a35ae3b1b6d1e329884168e1d6f12ec0af34",
    "scripts/candidate_identity_consumers.py": "392e12dc3ab598ed705e24691164a1c95ef03182aac7f2d2316f05f61dfd00ba",
    "scripts/test_candidate_producer_history.py": "36c44c6f87efe40ba489bacdc11e5af27fca333c9c09985f1ad1427fad52e0b3",
    "scripts/smoke-tiny-release-review.sh": "641731706bcbc0cd15e44b63a94c40d7522c947dd9eb1b3056ba8942f0336efe",
    "scripts/generate-command-signatures.py": "8cfa9e8b8d584fb66e146f12072194511d1b66c5c67e0e06efd4c695d189db6d",
    "scripts/test-release-versions-windows.ps1": "b600b5fdd5a49d55e469eb7939d43114733046c1822152d47531a6925a60a523",
    "scripts/perf-baseline.sh": "f4ccee957fde56e1d0f9a4d29ee53791334d6fa63dbb1bf4776db93c4ede46a1",
    "scripts/perf-diff.py": "ce67db1a9245489ae08b3a56bbc7b3bd9fc7ede63bd9cc3f88614fb0e2e4c2a6",
    "scripts/candidate_identity_fixtures.py": "093439a05227b08dcd3b44f7f94a391df9808d62e10396f33e60cb866a92f8d7",
    "scripts/input-golden-traces-unix.sh": "8ca92bc9eca35f78553360cfd71ea0e89e8fa769233d4db3d63be7e6378a7b82",
    "scripts/assert-cargo-filter-nonempty.sh": "d8f3cf237c3909528af74a024944da93af22ef23913c9bb68620958617348874",
    "scripts/package-rpm.sh": "dde748fd2a9db75adb9fca60b1a142b8b4e01f5a3f3fc7287fc39a0feef4c139",
    "scripts/smoke-macos.sh": "29fda53a4e6ac4b0c91bd6f732d8510497adc5712f46c6701713cf9a4f6aa45d",
    "scripts/candidate_identity.py": "f99fa4b8ec57ce742baafe205bddf83542f701543d4e17bb122841ea20941a17",
    "scripts/smoke-unix-deep.sh": "b59e87677e9dd7c85b56fdadea0a602d6cf8aaa87fda877368fb681ef51f0c91",
    "scripts/test_candidate_consumer_fixture_paths.py": "a236ce5f6d949018be700af6f079ad60709b7f5efdfdbde4dc8cb25c6796907e",
    "scripts/candidate_identity_windows.py": "8c8f5f5143193e89069d4715ee3f460df765189acbd0aa8ff17dd999aa9b0af4",
    "scripts/installed_consumer_diagnostics.py": "b8b04bb60ecd7397f21dc2176f2be114c2baae8e77de4c46d7d9c0929b60b24c",
    "scripts/packaging/layout-current": "9a4017f694651cb0fddc79dfa214e9286ddabef43fbc64a32176bf7486b0134e",
    "scripts/packaging/layout_dispatch.py": "a82da91ce8ce9db73c98b83cf88b75320aac9ce82328d7e7cec4a47d7e9999c1",
    "scripts/packaging/notice-layout.json": "73a069700fdd68894c6bfd6a6b6ae9946972e047406eaadb6be4222833d28805",
    "scripts/packaging/layout.py": "8f74f22a2a4ae07ee33f67152cc841ca9165563e5787e70fb44cb73f09c7bbee",
    "scripts/packaging/layout": "26eeffcce1668e545ce88ddd11d540cd88fa64692e65ae76d19ee4feacb64d62",
    "scripts/packaging/notices.py": "74f8b22ae217f5161540944268597361b2bc4a0fd0e4adf577f92789eff476c7",
    "scripts/packaging/sbom.py": "0b6decf7e4b0461ee2af0e552112333114236ead0a497c3b5713c979338d7f40",
    "scripts/packaging/layout_profiles.py": "a517237882426a0650f9f3a98928dfcd0af152a0b3babb6256a0fda7177adbc5",
    "scripts/packaging/layout_rpm.py": "fd3a80f8d9f373aab377acecb6ed235bf1ddc78bf4519fa195e9bdcb40deee31",
    "scripts/packaging/prepare-sources.sh": "82d96ed3f9f71749cdaec486946891a39fbe8501ca220afb6cd7782f016f560c",
    "scripts/packaging/sbom-schema-v1.json": "836fcea84b079df995fa28ed9b92d9786b2cdf675028c489f5078bf5afcebe75",
    "scripts/packaging/layout-tool.ps1": "42652d93a676ac604c3c0ef4789dd25a598cb3c52bc7636eb86765783c81f8b0",
    "scripts/packaging/rmux-package-layout.json": "102c8ba0867791364613b8c05a10b8937451342da83edc2e67394cdfa2c0013d",
    "scripts/packaging/stage-layout.ps1": "402c76f05f3470190492e02197f14a4b44c7c1850ab604d4a8124d8b802d3468",
    "scripts/bench/run-unix.sh": "0c1283cbd31f56e9bf08533c2e7d3c6564ff081e51321eb5a8f2daf89cc9d648",
    "scripts/bench/collect.py": "cd91e158da1c017692828189260e0a8779b1fd53046b0e472d6a62f4f48e58f6",
    "scripts/bench/test_cutoff_consumers.py": "a3ba3a2238513a3343cfc6db4afb9d3bccc70f19d87f7cff4066b59667b9f12c",
    "scripts/bench/render.py": "8098a3b74ac29756d6161d9ce01db7d28dd48a8da27b77b38cca74820ee2b10b",
    "scripts/bench/cutoff_assets.py": "0970037c1b45412c63989f9de51742da001bd543cf6601fbdaf7fa12dee35a06",
    "scripts/bench/windows_cutoff_consumer.py": "2d78b13cd994dd06f7101d34366a99342c4837a19a351a5754fa74b72538bb82",
    "scripts/bench/darwin_driver.py": "6cefa94f6b8d486289f02fbaa1b12337f844cb2565399261c42a13a76b995ac5",
    "scripts/bench/qualification.py": "8d49c6459ad84265da18ab080adfcbe8535ff1b92c3bbcf5373bb41eed24fe25",
    "scripts/bench/qualify_darwin.py": "5734dddfcfdcc5d719eed03c1fd62292e2e9ec339ba9c0167c81892aba9bc7b7",
    "scripts/bench/bench_unix.py": "72b375ccaafbb3dcd9c7a8ed763505644a8380e792de9137551495448463544d",
    "scripts/bench/run-windows.ps1": "90b5394ee0b7db3ae0970b5d8cec91ad30e590b2d1c6754843ff80a700bb59ad",
    "scripts/bench/INSTRUMENTATION-MIGRATION.md": "0288e396d35a3a8c36a088264a03e8645e9417684c56fa7d6c36c5b2b4e54837",
    "scripts/bench/check-perf-cutoff.py": "556bfa7f645806376bc090de99e2a35b905585c494d6849f6c3f8bdc8cb2aac4",
    "scripts/bench/tool_identity.py": "efd1f5d576688ecf84c00cbecf7a0b3094ea9ce26d0af54011c872eb4d153124",
    "scripts/conpty/runtime.json": "024a31e8bf19b2cbde58593b95603d69b09e7efa20695e14eb3bdf17b9caf424",
    "scripts/conpty/LICENSE": "5d177f23ecfeb0ea8e050b6a5a16355e1ae9a0b286436ca8f83ed08b3795be6b",
    "scripts/conpty/runtime.ps1": "4d12c03d626fcf28238791e9b66cdebf0e71f2538199c3505d699f5f66ad39e8",
    "scripts/oracle/build-tmux37.sh": "532a160bb1ca90b9116bd8ddb4db5c6e2cf3232f640840108d4f44fa1830ade1",
    "scripts/release/channel-target-evidence.py": "c4565484288b1ae71a1ad7595f245bd59dac6e58c0eb012319a42f8fb05ccac4",
    "scripts/release/dispatch-candidate-shadow-audit.sh": "86222df6e1336cf1f413cd327d3101f5cd4c6d25cc6b874c381808450bf2a9ee",
    "scripts/release/install-linux-glibc-build-tools.sh": "6d75549e3f51727e9f09e83613b96bd653cf51f5e6298fd640d3374bf28972c9",
    "scripts/release/receipt-recovery.py": "680eeb908cf7ddbbfa19b8782d4fd165b4b9f2543ba2e84aa8a822e64b7c2269",
    "scripts/release/promotion-simulation.py": "9002fc92eccc8d9728f1ce4a2b22cac98c4341cce163cd15057e6ab9082969ac",
    "scripts/release/canonical-artifact-binding.py": "223921dc0a020d1a7329dfc92b873553ed5736ae64e96156651b470ac920a755",
    "scripts/release/snap-candidate-status.py": "5cdd9f64720a0c485bb83dc8821baf930ab8431907964e675a68af2fd06d84ec",
    "scripts/release/cargo-build-compatible.sh": "dfa1151c48ba0a4d4147211c76d2020c83fef8bc5b799361c90b7adca48a08a2",
    "scripts/release/strict_json.py": "29c54ed275724fa92b8b0ae5208fff972da2049dc2d56792826510d2aced2a3d",
    "scripts/release/validate-contracts.py": "4671b4122c90df0be717f0932d4bb9042e51501c2b32723e5b2efc8ac95aa49a",
    "scripts/release/verify-downstream-repository.py": "732aaf648d8fa4c7f30453c13f421c027a41aefc92f996ba9a9b1d503af814a3",
    "scripts/release/measure-actions-run.py": "e6ad1e76d511a5dfa709fbf04fe320b01ba062b242961482d24e79cdddb2b499",
    "scripts/release/prepare-channel-retry.py": "5c2d4f8473b5288cbdf5a3ca35788b62fa8d5755e9d2ec4ff452ff495988739c",
    "scripts/release/verify-exact-file-set.py": "958393acfcd07ed3eac847d524c74b6f1fafe2449650cffda9497429a73ba25d",
    "scripts/release/downstream_summary.py": "4b57b44fdb37936a4222ba5ba2326ae34a42208d1ec05ce0206726eeb6e9cb46",
    "scripts/release/dispatch-shadow-candidate.sh": "92a85d9b6509daa7a8643e6879a79bfdcc9f70b3f75d4d00e3333c147e8941f3",
    "scripts/release/release_tag_policy.py": "69e407c1134005b5a75a58e4fc4690c38aaa3851c1c4eee6db4849ad232727b4",
    "scripts/release/policy_audit_contract.py": "ac17814a1a4f8b6979bd43e9abf92f469119235da2c377ee7f383b4fde31b24b",
    "scripts/release/build-windows-package-binaries.ps1": "7ee2f4c87f0c5be27cd76d18a486b7dab1a8970bd214a8aca39a9e675cff282b",
    "scripts/release/candidate_artifact_resolution.py": "870b7ce138962f5a7de89b75e94f87bfcff366d63ae95d986d3d2211c7bd1a77",
    "scripts/release/canonical_contract.py": "aaf3a828b1f427759683e4c4ae809f3baf8a2bfb270b40ceefa0c2003da7eb84",
    "scripts/release/channel-policy.py": "e95acca9453e6bac2476041464344750c1e77e1237baee7f725808a08edba8c7",
    "scripts/release/downstream_payload.py": "c2d4f22966b773b0c194d0b53693615963fe4eacacf884baeebea0e3ec84e5b7",
    "scripts/release/notice_assets.py": "a5deaca87633bc8300f6cdefafec55e750ed1aa99b6c146c4a2c3c3278ee1542",
    "scripts/release/github_repository_writer.py": "951665e1137668b3487bf43fe31d0e8f42ef9e6fa5ef1a3763ed85bc72f7d3d9",
    "scripts/release/linux_repository_recovery_model.py": "ff225ac7b19bb4a49a182770dfdbf4f5629d4c633fa08bae626673cc8aee3ff4",
    "scripts/release/channel-execution.py": "b3aa2a5bf57318df1b9675b387b6dceef1a75fc47355a83a8b34b9306d8bae4d",
    "scripts/release/build-downstream-receipt-reference.py": "c3bf4213b6c3c9dcad62313492daf2018f5592cc01f5fdb774cbc157c5c0aa30",
    "scripts/release/channel_request.py": "eba0c69edae57e63a4bd4c1ec6495251ac60940f7ba0b478d658795dc9082863",
    "scripts/release/downstream_result.py": "ea826e59a98b673b9a4c0b0fb7406c09e15060e1c21a25a48c9186d10d318e06",
    "scripts/release/channel-request.py": "9c3f13d082e3ce3a0770e8ccb8abaed94640c639a1f6c302637dba01db17e2f8",
    "scripts/release/publication-receipt.py": "b250fb63d07288a489aee18445f5e3b1edf6fd4835d9f99e811f540e209c6f17",
    "scripts/release/downstream_result_reference.py": "7b7d0ad6ae59ffd7853ab1942d9f3d70fd2fa18bafc3a654f0ec3ffdf58598f9",
    "scripts/release/publication_authorization.py": "51c5ca1d828e82047e606f0fdc858e45d4fd44931650ab58a1a25fea2f1ec789",
    "scripts/release/sdk_distribution_policy.py": "fe872ae57cfb4892fc1098accbfcd2116314c7d7aecdbb6e7e1e44cd1de0b8b7",
    "scripts/release/install-gh-2.93.0.sh": "78b19a64f99aed15467c5dfa6d980f255a83c296cab1f4fb912c3da3b0c6e553",
    "scripts/release/canonical-wasm-bundle.py": "649a8ab66ef47e46dbbb91a792ebc8462aab7f56b08b03b3bdd65ac4af73e41d",
    "scripts/release/shadow_contract.py": "71ecac398ee74170a098600f00aa8de8860786fbe0788f7946a71382cb73fa7a",
    "scripts/release/signed-tag-proof.py": "748ccc7d0a609f7278163187e0f70afdc975f4ad48c78393fa9b3be40ef830ac",
    "scripts/release/publication_release_state.py": "510dd7ac70461e14dcf719d50b8c37fc2da8985f678f7ec3f9d1db15902c1d21",
    "scripts/release/local_action_policy.py": "2427ce5656916f0901eed386cfca95dd9030b39167419e48b98ded670b8c735e",
    "scripts/release/workflow_actions_expression.py": "2fc5347bd5ca533a52d4dc65520ee305bc1e117c8d8cadef28696ea291d9e548",
    "scripts/release/downstream_plan.py": "ab00b9d7de06684ba05f7487a9a743d524b939caceca622d6e7bd17a5d5214da",
    "scripts/release/canonical-build-record.py": "a4efe956424e5a7a8b89c3d8fc6a56a97d10e4b639bf652767aaa85d09829005",
    "scripts/release/collect-downstream-repository.py": "e0672ab040a0609dd27ef352e7d4b62e0b5a36639b6cc63044a2591b617cc0c9",
    "scripts/release/dispatch-release-promotion.sh": "4828fd6ef072eec19eb1ae8b84ee7e509eba40bdb37fe8c327f5e3b437730d9f",
    "scripts/release/verify-fast-run.py": "f36eb019c1aec02d1a8f5fe9992d50d86002831b317c3f208f0df05e2d9d1dbc",
    "scripts/release/github_actions.py": "436b984dee2caeeaf052eb20f897cea8db306de1a209e949b352008d8b93c3a3",
    "scripts/release/release_publish_security.py": "d868e809e0ce12a947ca1a7c8243f4c3a8b39008f315cfc9f38462d26ad414db",
    "scripts/release/package-repository-index.html": "dab24268f83d9673e5cf71962bba0615e2590978e9e5907f8409034be1474699",
    "scripts/release/owned_repository_payload.py": "659e01dd81a1e1892d067ba53a44f9ee5bba940ddade4a932426a760ae6882dd",
    "scripts/release/publish-owned-repository.py": "85fc54c86b90cc3953e55c340e06d4a79a946333b5f9261b9c75d016a1099c8e",
    "scripts/release/release_authority.py": "10bbe10547c6daa2ae43baf4c5353c7a08d0ab4e817b0057d6504e1e3cdccd01",
    "scripts/release/verify-candidate-artifacts.py": "c07f66154f4e1dd33e0fce91523f7b2c4c5b779853dc6e95b7e69e91d97158d6",
    "scripts/release/promotion-authorization.py": "9e7a7a887380fd42511545e3bf97bb2ce86c2201d5f9d0522e473ede261991c0",
    "scripts/release/promotion_contract.py": "489a499fcbeee5363920b226433713bee514889d9fdec469d5f4c47bba6a05d8",
    "scripts/release/github_release_api.py": "4c235d28e459fa2ea085f1aa7ef2d3349b3da9416d09596fd8ff98b92954dc89",
    "scripts/release/package-repository-headers": "897be8e3af844e4f6cd452a0ec0d31799bc6369f9d9805b52ad085d944fc0b13",
    "scripts/release/policy_audit_model.py": "d8384f8e0b95bbe70fafd0efdc1b106df0ddcc3a040ba99fb7da5cc316b94012",
    "scripts/release/chocolatey-package-status.py": "0baf4f3e46050efd714f444bdd3b0ff92046d3b60d0fd3b8269039030b38d055",
    "scripts/release/candidate_manifest_evidence.py": "38f1b54e0be9f959cb662e189d7084302b0e68bee2441aa77f4fc029b7ddc9ab",
    "scripts/release/verify-channel-result-attestation.py": "b1975cc8204116e1b5729f8e29c45926214af285bc3bc1cea5c890a8a5c087f9",
    "scripts/release/stage-candidate-release.py": "0ed08e988f4e7563bd89fd027fb5a9f51d088c35413cc4283dde768898cc246d",
    "scripts/release/channel-result-reference.py": "7c7250b0f8509697f915fac4c7ea3bea64f52508ee0fc426e58704cb4ffdf3ba",
    "scripts/release/dispatch-release-candidate.sh": "58dcbb2567ae43f8619fc4f19f69b077ff469e0b80a52f2b8106c52fda2798ca",
    "scripts/release/assert-release-capability.py": "fe3db041afb07600bcb574b4dbc78ac9a0437e9f39519eb3e4b867db3d7d306e",
    "scripts/release/workflow_run_input_boundary.py": "79ef3c5e3cd7ac6fefa99ad3bf2d4236be776351c157e25f4a2931ac628539af",
    "scripts/release/publish-github-release.py": "f270b1f4e4b8749d1044ce0e4a70743b95c87de01a58827d5bfd19342edf982d",
    "scripts/release/publish-crate-set.py": "c094fcae851ef144905e0ce0eecae2c3918de91e1934fcdae348f9e572c550c0",
    "scripts/release/validate-candidate-intent.py": "773bfb9b060bb056215d99b59058b3c527dd680b474aa1a977387f32bd97f137",
    "scripts/release/policy_audit_live_state.py": "926bbcfa955a0c866ade25069db5ece13915beda24d5fee3563a7c8154ba2f4a",
    "scripts/release/publish-linux-repository.py": "2894c9325ae7e79cff8a1126b250c33200f58a7d4e0d14898baafafb6ac12885",
    "scripts/release/release_evidence.py": "346d81f940837ed3b7ee4dd6f3d883649e7deabf0d22fca656189db4dd39de6c",
    "scripts/release/downstream_workflow_contract.py": "242b2c076f159df4c6f1f481312b78e39796a2ce6802a0787b58dc11525aac54",
    "scripts/release/verify-release-tag.py": "b6c15d2eb003ac228a2ad6d7a9c2f551647572764f60fffaae8718baa12cb4de",
    "scripts/release/workflow_yaml_run_scalars.py": "933cc7b8e6e59d1cd96f73fcbacf3e6ba13a6cac8e3b3312619b9a2ee6e7d8a4",
    "scripts/release/candidate-reference.py": "6eee303777d2d02e87f3e5a94746c76d4fbb078acc1771d3a8a467c79aecf6b8",
    "scripts/release/channel-summary.py": "ca92c1f31df4133b91191910697edaab7e7f922bf857e87e23e1941c4b5ce000",
    "scripts/release/sign-and-push-release-tag.sh": "8059e55d2dc3f5df24daa21ad2e5fb2c14baee84e01e85e14dadaeafb78f0551",
    "scripts/release/downstream_result_document.py": "2b59d4c7f9d4eb3946a6187dabb3acf48dbfa7614405cbfb719a181e63a5a6b8",
    "scripts/release/policy-root.py": "41fb893cea2a605d92fd2452a880088a10a1c49c79fdcadd75ccf582238d873c",
    "scripts/release/downstream_channels.py": "b2e840e34a8eef5733482c8bcc89cf5e3eacb15a4535159269c1277f7a159032",
    "scripts/release/candidate-manifest.py": "d3c1f7ad54a0f26b59814d9339f2b81daf59a64d888eadef779abd446917787f",
    "scripts/release/verify-receipt-attestation.py": "d9b942cc7682e7bf48abfb867e918fd680d9e42b18f71f5c155afdf73fce7850",
    "scripts/release/canonical-crate-set.py": "be0c08e2dfbaa86d0acb3f7f4c08e2aa2485608388915c36c1c884f781fea982",
    "scripts/release/receipt_recovery_topology.py": "153584687359adebae03e2333b5a5c46842602ac08b5c6ce203652e574d1902f",
    "scripts/release/channel-result.py": "926d2d2bc279ed3e94821067161c01aaf3ace7c6cb7d484f47740c54f80cc9ca",
    "scripts/release/verify-candidate-attestations.sh": "e6c3a0b4c7c7ef761ea0c26616f3636fd60744b0ccc7f91e26dd5675f2abcb9d",
    "scripts/release/linux-glibc-build-requirements.txt": "50983620ac1f972cfeccd613920d48113c5c254191d3b8ed357fce286199107d",
    "scripts/release/crate_package_set.py": "35a058dc0e8a865bfb3f37fe4df60761b4cb0648378321e26f36faaae85974b2",
    "scripts/release/web_share_live.py": "8794d47dd0dcd4df6142c81a183bfaa2042d628c3c5c07d41650a0e820905689",
    "scripts/release/github_repository_commit_plan.py": "52f7943a3993a5ae4f43592b9dd117a409ad6ac6148aa56b20c9935380cc3b95",
    "scripts/release/policy-audit.py": "70b490fed6613937dab1d268340fce8e8108e189f7163481fdc3378dd07f6445",
    "scripts/release/publish-chocolatey-package.ps1": "93f23245f56ac2f546128a6fd3028594e9ecc0181a58eeb8bc865d4193dec907",
    "scripts/release/downstream_contract.py": "e1fe3e908ef2e3c47faa7b17259a577c3e23b3dcdfe191243d819052e49fff40",
    "scripts/release/retry_input_validation.py": "6a3e5f06cff87654be19d4f0d4f24eebbf0f768d49b90181240ec1c083a5d737",
    "scripts/release/release-tag-message.py": "a34a23bafde8c7c0b5d3cbd267d04fcfacb7c6c93cd12dc5953f18ade78fec79",
    "scripts/release/stage-rmux-io-payload.py": "1c6954c73fb0c104ad65cb74661d8113ac2a9d2bffc1417d91620bcc202bb783",
    "scripts/release/actions-artifact.py": "aeff189468e686872171fce3f27ca69b8d07b86f4dd93545b205921c384203fc",
    "scripts/release/linux_repository_recovery.py": "97ec1a29043dba0ccc1e9288cae2762e12b0a42937caf752e786a73a1582d182",
    "scripts/release/stage-downstream-payloads.py": "de26bc116d2a19835a5e8163840b3fe7bc0d2556adcc86257d8d2988e69df099",
    "scripts/source-inventory/Cargo.toml": "1a27dda8ccf690fe5825944f9f196b088de44390ede9f5fe284818e1192a5b78",
    "scripts/source-inventory/test_inventory.py": "36a7466d5b13316be90f3d31509cb4a339caa3a6cb8938dab3ea5a78b82201e2",
    "scripts/source-inventory/Cargo.lock": "b3c949e38a361c1bcc703e3cead5fef6217ff20cb0be9f7f0ff043bec309bd01",
    "scripts/source-inventory/model.py": "74789a5c8cc21f9746f5aaeddcb41909ff7d41433c0c1272503bdafe102aee45",
    "scripts/source-inventory/README.md": "8f1685791fb0d34c62512b9426a87f28581bd213d475d8dcbaa21af45717014a",
    "scripts/source-inventory/declarations.json": "49b0186fa67593d10d67942bff4a84db3966782cbbbad14b610c291f4228fb51",
    "scripts/source-inventory/compare.py": "e5246676bfd99e2d76d1b027b22e1ce0fe866ee4dab039822185cf4b3cbe5981",
    "scripts/source-inventory/inventory.py": "1e42a70c663237f1f4d2c361a9ab5a7e3d8ff99998518e693aebb045116a08f4",
    "scripts/fixtures/native_input_windows_reused_pid.json": "377ce0152430a994447fbcf2ed6f88dcfce1475c314e2700208c1f0c2cc806f0",
    "scripts/fixtures/native_input_observed_opens.json": "b68927d7c542446a3d6662719875e8bcb9ee3aeb2b794e3f697e4038efc9e0d1",
    "scripts/fixtures/native_input_windows_missing_loads.json": "92013af3f6d5202e35e56b21ada8410087fae9480d4d139713613b2d612007b4",
    "scripts/fixtures/rust_parental_wait_neighbors.rs": "693c57c5eee180dd4c4ba80d07393c4da0a8a3359a2ab693915eafd0af45dcc5",
    "scripts/fixtures/rust_parental_wait.rs": "09cd67fe821da7de9f91dea09364571bc3fc7bf432551305d97a0c5bf1ddb415",
    "scripts/fixtures/native_input_windows_profile.json": "bb3f9e51e2adfecca810906558c7f45e8c8e053e1c930746cc8437076250d803",
    "scripts/fixtures/candidate_identity_doctest.rs": "97b7f773bd0ee72333ff7dfa41aac4fc6341a9c34b5cf329463d5e54632f221c",
    "scripts/fixtures/web_no_listener_sdk.rs": "c971615ada42d004e931bd38da94f2b4d8f73c4d31ec7dece65d2a4fee0f04d0",
    "scripts/fuzz/Cargo.toml": "33123f2c5b000ab9989e2859736e353539a6526dc4059f565d652d2f6fff4b9a",
    "scripts/fuzz/Cargo.lock": "5a382c148f2c64ca11fa80e4f0e19cb7cf4a6d678c5d137cdc52f0e03512d4e3",
    "scripts/validation/web_profile.py": "e8e4421cb3fab5185657c1b2797b794b434605cb49e17344cff89f05340538d5",
    "scripts/validation/poison.py": "d86b169dfe8a3879b4ca234b98f04b07a3fca65e2c99cf6e5afacadce355cb83",
    "scripts/validation/reference_applicability.py": "56e98962e8b8891e7140067dbbe7b9a4f7e470bec43fc503e38a7117e01702e0",
    "scripts/validation/contracts.py": "e68ca03f5668d43b1e5d59551c5d23d21a05073f4d437d194f15e91bb1c6dc92",
    "scripts/fuzz/fuzz_targets/websocket_client_frame.rs": "be5c4760fe7233029c1f440ff33bb358d616dc08f5cd4ce8394edc4a781ae105",
    "scripts/fuzz/fuzz_targets/detached_frame_decoder.rs": "8fff5fd4f8e8f2cd39251ae4c15b9e5bfc17e1e5f6a4cac6d685f4cd48b12511",
    "scripts/source-inventory/src/cfg.rs": "e3e59f373e5ca79001490f39813cd86c2129c89e37f28ab2949496ba3b100333",
    "scripts/source-inventory/src/main.rs": "e80d98578702f9817a95c3b5e8292658f917f001ed39d6bdfb61fec84c976f7b",
    "scripts/source-inventory/src/template.rs": "bbf68778ac1b155a810c5e9212a4fcf52a34699e8fff6e1063b1a99382873fc0",
    "scripts/source-inventory/budget/measure.py": "199623deeb878c9f303d8dc5faf9d20664fff725934825e9303ac9c0ea686740",
    "scripts/source-inventory/budget/prepare_run.py": "bba9f475ab7ddbb213d3f3ed232659a0678166d60344d0566e2e5b9b2ee49f43",
    "scripts/source-inventory/budget/accounting.py": "480df30412c40b083ad0c2e74a39f6c97a0f38476c100cea1f3fd916e0f284f5",
    "scripts/source-inventory/budget/population.py": "8dcbc299ce8e989ef1f67bcee8c1c422d66f641c13a99fe87c8fa50734c8be35",
    "scripts/source-inventory/budget/remote_static.py": "8413873e9d16c4ebacb2de9cd8d5b72b27ecc67d860554cfc06a009490c21fe1",
    "scripts/source-inventory/budget/input-contract.json": "9bd10c4a8f9993c8d39ac0800d2956c6d73abf4424dee31ab3fcd5a4eda178ae",
    "scripts/source-inventory/budget/metrics.rs": "ca901b513f319ba84ffb84f7711bc50dbb605ad4eb94e4f9b23cd915096ac55e",
    "scripts/source-inventory/budget/README.md": "e4b3a0e6316a8eef741aef1b20b6d89dfc0b5609c54978cb18591526e35c624f",
    "scripts/source-inventory/budget/linux_common.py": "bf24170aa7c3ccf08712b0ce6e0607a922903ba008e6702a3d2dc2318c8c53d1",
    "scripts/source-inventory/budget/common.py": "0994da32df2e7e875ac8d46bcf3d21b6db31435f14b0c67c942bd14ffe1e9199",
    "scripts/source-inventory/budget/recipes.py": "65048746019fb49fb45f27f5537261646057d32e803e3b42ecb140c31a0b1784",
    "scripts/source-inventory/budget/test_budget.py": "36d486b5741fee420a42884dd2ad35208af5724709b18b98a215be6661194630",
    "scripts/source-inventory/budget/projection.py": "459e11c91ff4ab513c91d8595d0df12a9c734a0fbcc0387fd7bed49358a194f8",
    "scripts/source-inventory/budget/ratchet.py": "a709b2adde17e955b712754266db17c57f9deba7a8044de9c6558d35f6da0afc",
    "scripts/source-inventory/budget/qualify_metrics.py": "59c9393612d904b4f35bca5ebdf2af1a9c6f41e253eed2c664b324be6d274499",
    "scripts/source-inventory/budget/maintenance-policy.json": "ac3f5801eae78c8afd2755fbc3f410871810db7587a51ac6378ce037bdde8d5a",
    "scripts/source-inventory/budget/qualify_parser.py": "6a1fb46e15a269c1044dbf9f69015919c21ea429190f7a2b3160e18d8944bc59",
    "scripts/packaging/licenses/libcrux-c5fb80f37530/LICENSE": "c517c468fc7f8d83319dd8b3743923f6891e0dfbaf7c57a874758c8f39b98564",
    "scripts/packaging/licenses/libcrux-c5fb80f37530/LICENSE-MIT": "e40d41f94826514279cc7648088180e19621f7acd281dd394a0534d535da51fd",
    "scripts/packaging/licenses/hax-d8b5b3d3b666/LICENSE": "9a50bad5a51e0ad726ea3a7f4b7b758e1b4d1784e6abefe1367f5bf01e972725",
    "scripts/packaging/licenses/libcrux-316fcd6c19c2/LICENSE": "c517c468fc7f8d83319dd8b3743923f6891e0dfbaf7c57a874758c8f39b98564",
    "scripts/packaging/licenses/libcrux-316fcd6c19c2/LICENSE-MIT": "e40d41f94826514279cc7648088180e19621f7acd281dd394a0534d535da51fd"
  }
}
'''

# Public 0.11.1 (d185296bc8cd4814b101a15c5d53bc7aa3e5f0a2), same file, 'files'.
# Store the 320 pins as a delta so the 310 unchanged hashes have a single
# source. Neither the active manifest nor its projection supplies these values.
OMITTED_0_11_1 = {
    'scripts/validate-scope.py',
    'scripts/source-inventory/budget/measure.py',
    'scripts/source-inventory/budget/prepare_run.py',
    'scripts/source-inventory/budget/accounting.py',
    'scripts/source-inventory/budget/population.py',
    'scripts/source-inventory/budget/remote_static.py',
    'scripts/source-inventory/budget/input-contract.json',
    'scripts/source-inventory/budget/metrics.rs',
    'scripts/source-inventory/budget/README.md',
    'scripts/source-inventory/budget/linux_common.py',
    'scripts/source-inventory/budget/common.py',
    'scripts/source-inventory/budget/recipes.py',
    'scripts/source-inventory/budget/test_budget.py',
    'scripts/source-inventory/budget/projection.py',
    'scripts/source-inventory/budget/ratchet.py',
    'scripts/source-inventory/budget/qualify_metrics.py',
    'scripts/source-inventory/budget/maintenance-policy.json',
    'scripts/source-inventory/budget/qualify_parser.py',
}
REPLACEMENTS_0_11_1 = {
    "scripts/native_input_collector.py": "aaaf9ae3be01e72f960380a6a79492fdf707e2934c25ecf5d8f59e813c242846",
    "scripts/installed_consumers.py": "62f8336699b19528f207b5f8dbd32102d9e3770ba1aa8bf230f0936fb85fb29f",
    "scripts/test_candidate_build_identity.py": "4af1b24238100a996ae083abb23e9ab6a688915c9ff8740a49d29ff5a4a40c7a",
    "scripts/test_rust_parental_wait.py": "9c9e46e8d387847d34eced3b2ee51611ddc5af8a0f7fd6c9627c1cb273024afd",
    "scripts/test_candidate_windows_path_boundaries.py": "68e6bb40faef199083b75c4532f985b138c306abf383b98db0920e50babe1bdd",
    "scripts/test_native_input_collector.py": "39dbdcd30668b63016c9e2eb1cbe94af22004a4431b5f5ebdea54db762c67f92",
    "scripts/test_candidate_windows_path_budget.py": "6c62e1f1a3a4242203c44900cd85a203b9c1f84bf46d2a16a3320cc8ea5d6f6d",
    "scripts/test_candidate_windows_retention.py": "09ea326b149f72b550a69dc9d7b0bb54b387b30492ac44d2d27d539fd1d0f9ab",
    "scripts/fixtures/native_input_windows_reused_pid.json": "eab7ab778b51cd7600f6728c449309b9703ed168d288f24b9f8ba092803f9489",
    "scripts/fixtures/native_input_windows_profile.json": "a6d9e99b21e34f635d728ed84482b0f15a90aa1a24a87399614d1da22f798863"
}


if __name__ == '__main__':
    unittest.main()
