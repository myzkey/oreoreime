from datetime import date
import importlib.util
import json
from pathlib import Path
import shutil
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('supply_chain', ROOT / 'Scripts/supply-chain.py')
chain = importlib.util.module_from_spec(spec)
spec.loader.exec_module(chain)
TODAY = date(2026, 12, 30)
WORKFLOW = 'permissions:\n  contents: read\njobs:\n  a:\n    steps:\n      - uses: actions/checkout@' + 'a' * 40 + ' # v4\n        with:\n          persist-credentials: false\n'


class SupplyChainTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for name in [chain.CARGO, chain.TOOLS, chain.PYTHON, chain.SWIFT, chain.SOURCES, chain.ASSETS, chain.EXCEPTIONS, 'Licenses/rust/manifest.json', 'Data/engine-profile.json']:
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, self.root / name)

    def replace(self, name, old, new):
        path = self.root / name
        self.assertIn(old, path.read_text())
        path.write_text(path.read_text().replace(old, new, 1))

    def allow(self, **item):
        (self.root / chain.EXCEPTIONS).write_text(json.dumps([{'id': 'CVE-1', 'reason': 'not reached', 'until': '2027-01-31'} | item]))

    def test_the_repository_is_pinned(self):
        self.assertEqual(chain.check(ROOT), [])
        self.assertEqual(chain.check(self.root, TODAY), [])

    def test_missing_pins_are_found(self):
        for name, old, new in [(chain.CARGO, 'checksum = "', 'checksum = "x'), (chain.PYTHON, 'numpy==', 'numpy>='), (chain.PYTHON, '--hash=sha256:', '--hash=md5:'),
                               (chain.SWIFT, '"revision" : "', '"revision" : "main'), (chain.SOURCES, '"url": "https:', '"url": "http:'), (chain.SOURCES, '"sha256": "', '"sha256": "x'),
                               (chain.ASSETS, '"sha256": "', '"sha256": "x')]:
            with self.subTest(name=name, new=new):
                before = (self.root / name).read_text()
                self.replace(name, old, new)
                self.assertEqual(len(chain.check(self.root, TODAY)), 1)
                (self.root / name).write_text(before)

    def test_only_what_is_merged_may_publish_the_site(self):
        site = 'on:\n  push:\n    branches: [main]\n' + WORKFLOW.replace('    steps:', '    permissions:\n      pages: write\n      id-token: write\n    steps:')
        self.assertEqual(chain.workflow(site), [])
        for old, new in [('pages: write', 'contents: write'), ('pages: write', 'packages: write'), ('[main]', "['**']"), ('    branches: [main]\n', ''),
                         ('on:\n', 'on:\n  pull_request:\n'), ('pages: write', '"contents": "write"')]:
            with self.subTest(new=new):
                self.assertTrue(chain.workflow(site.replace(old, new)))

    def test_workflows_may_only_read(self):
        self.assertEqual(chain.workflow(WORKFLOW), [])
        for old, new in [('@' + 'a' * 40, '@v4'), ('contents: read', 'contents: write'), ('permissions:\n  contents: read\n', ''), ('permissions:', 'on: pull_request_target\npermissions:'),
                         ('jobs:', 'env:\n  KEY: ${{ secrets.KEY }}\njobs:'), ('          persist-credentials: false\n', ''), ('    steps:', '    permissions:\n      id-token: write\n    steps:')]:
            with self.subTest(new=new):
                self.assertTrue(chain.workflow(WORKFLOW.replace(old, new)))

    def test_exceptions_end(self):
        for item, wrong in [({}, False), ({'until': '2026-12-29'}, True), ({'until': '2027-06-30'}, True), ({'reason': ''}, True)]:
            with self.subTest(item=item):
                self.allow(**item)
                self.assertEqual(bool(chain.check(self.root, TODAY)), wrong)

    def answers(self, **detail):
        def ask(url, body=None):
            if body is None:
                self.assertTrue(url.endswith('/GHSA-1'))
                return {'aliases': ['CVE-1'], 'summary': 'made up', 'database_specific': {'severity': 'HIGH'}} | detail
            # Nothing but public names and versions leaves this computer.
            for query in body['queries']:
                self.assertEqual({'package', 'version'}, set(query))
            return {'results': [{'vulns': [{'id': 'GHSA-1'}]} if q['package']['name'] == 'numpy' else {} for q in body['queries']]}
        return ask

    def test_known_vulnerabilities_are_reported_unless_accepted(self):
        found = chain.audit(self.root, self.answers(), TODAY)
        self.assertEqual(len(found), 1)
        self.assertIn('HIGH', found[0])
        self.assertEqual(chain.audit(self.root, self.answers(withdrawn='2026-01-01'), TODAY), [])
        self.allow()
        self.assertEqual(chain.audit(self.root, self.answers(), TODAY), [])
        self.allow(until='2026-12-29')
        self.assertEqual(len(chain.audit(self.root, self.answers(), TODAY)), 2)
        self.allow(id='CVE-2')
        self.assertEqual(len(chain.audit(self.root, self.answers(), TODAY)), 2)
        with self.assertRaises(ValueError):
            chain.audit(self.root, lambda url, body=None: {'results': []}, TODAY)

    def test_changed_dictionaries_and_models_are_found(self):
        profile = json.loads((self.root / 'Data/engine-profile.json').read_text())
        for name in [profile['dictionary'], profile['model'], profile['orthography_model']]:
            (self.root / name).mkdir(parents=True)
            (self.root / name / 'data.bin').write_bytes(b'one')
        for value in profile['base_arguments']:
            if value.endswith('.bin'):
                (self.root / value).parent.mkdir(parents=True, exist_ok=True)
                (self.root / value).write_bytes(b'one')
        model = self.root / profile['model']
        (model / 'step-000100.safetensors').write_bytes(b'kept from training')
        self.assertEqual(chain.assets(self.root, record=True), [])
        self.assertEqual(chain.assets(self.root), [])
        self.assertNotIn('step-', (self.root / chain.ASSETS).read_text())
        (model / 'data.bin').write_bytes(b'two')
        (model / 'more.bin').write_bytes(b'new')
        (self.root / profile['dictionary'] / 'data.bin').unlink()
        self.assertEqual(sorted(p.rsplit(': ', 1)[1] for p in chain.assets(self.root)), ['changed', 'missing', 'not in the lock file'])

    def test_the_list_of_a_build_names_everything(self):
        found = chain.sbom(ROOT, lattice=True)
        names = {c['name'] for c in found['components']}
        self.assertTrue({'serde_json', 'github.com/sparkle-project/Sparkle', 'unidic-cwj-202512'} <= names)
        self.assertNotIn('mlx', names)
        self.assertEqual(len({c['bom-ref'] for c in found['components']}), len(found['components']))
        self.assertNotIn(str(Path.home()), json.dumps(found))


if __name__ == '__main__':
    unittest.main()
