import copy
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import evaluate, generate, importers, keys  # noqa: E402
from ime_quality.errors import RefusedData, UnsafePath  # noqa: E402
from ime_quality.probe import BINARY, Probe  # noqa: E402
from ime_quality.store import Store  # noqa: E402
from ime_quality.validate import problems  # noqa: E402

SMOKE = ROOT / 'Tests/Fixtures/quality-inputs-smoke.manifest.json'


class InputTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.records, cls.manifest = generate.generate(1000, 42, True)

    def test_the_same_options_give_the_same_input(self):
        # After a change on purpose: raise VERSION, and write this file again.
        self.assertEqual(self.manifest, json.loads(SMOKE.read_text()))
        self.assertEqual(generate.generate(1000, 42, True)[0], self.records)
        self.assertNotEqual(generate.generate(1000, 43, True)[1]['inputs_sha256'], self.manifest['inputs_sha256'])

    def test_the_fixed_dataset_is_what_it_was(self):
        records, described = evaluate.dataset('benchmark-v1')
        self.assertEqual((len(records), described['name']), (1000, 'benchmark-v1'))
        with self.assertRaisesRegex(RefusedData, 'no such dataset'):
            evaluate.dataset('other')
        with mock.patch.object(generate, 'generate', return_value=(records, {'inputs_sha256': 'other'})), self.assertRaisesRegex(RefusedData, 'new name'):
            evaluate.dataset('benchmark-v1')

    def test_every_kind_is_there(self):
        self.assertEqual(set(self.manifest['categories']), set(generate.SHARES))
        self.assertEqual((sum(self.manifest['categories'].values()), len({record['id'] for record in self.records})), (1000, 1000))
        for split in ('development', 'holdout'):
            self.assertGreater(self.manifest['splits'][split], 100)

    def test_a_beginning_is_neither_right_nor_wrong(self):
        by_id = {record['id']: record for record in self.records}
        beginnings = [record for record in self.records if record['prefix_of']]
        self.assertEqual(len(beginnings), 300)
        for record in beginnings:
            whole = by_id[record['prefix_of']]
            self.assertEqual(record['accepted'], [])
            self.assertTrue(whole['typed_keys'].startswith(record['typed_keys']) and whole['reading'].startswith(record['reading']))
            self.assertTrue(record['typed_keys'].endswith(record['unfinished']))
            self.assertEqual((record['family'], record['split']), (whole['family'], whole['split']))
        self.assertTrue(any(record['unfinished'] for record in beginnings))
        self.assertTrue(all(record['accepted'] for record in self.records if not record['prefix_of'] and record['category'] != 'fixture'))

    def test_answers_that_are_held_back_are_no_answers(self):
        records, _ = generate.generate(3000, 1, False)
        given = {(record['reading'], surface) for record in records for surface in record['accepted']}
        open_answers = [item for item in json.loads((ROOT / generate.FIXTURES[1]).read_text()) if item['category'] == 'deferred-do-not-delete']
        self.assertEqual(len(open_answers), self.manifest['held_back_answers'])
        accepted = {(item['reading'], surface) for name in generate.FIXTURES for item in json.loads((ROOT / name).read_text()) if item not in open_answers for surface in item['accepted']}
        for item in open_answers:
            for surface in item['accepted']:
                if (item['reading'], surface) not in accepted:
                    self.assertNotIn((item['reading'], surface), given)

    def test_words_stay_on_their_side_in_every_set(self):
        sides = {}
        for seed, count, prefixes in ((42, 1000, True), (7, 2000, False), (8, 500, True)):
            records, _ = generate.generate(count, seed, prefixes)
            self.assertEqual(generate.leaks(records), [])
            for record in records:
                self.assertEqual(sides.setdefault(record['family'], record['split']), record['split'])
                if record['source'] == 'fixtures':
                    self.assertEqual(record['split'], 'train')

    def test_leaks_are_found(self):
        held = next(record for record in self.records if record['split'] == 'holdout' and record['category'] == 'sentence' and not record['prefix_of'])
        child = next(record for record in self.records if record['prefix_of'] and record['split'] == 'holdout')
        word = max((root.split('/')[1] for root in held['roots']), key=len)
        blank = {**held, 'id': 'x', 'split': 'train', 'roots': [], 'family': 'new', 'accepted': [], 'reading': 'まったくべつ'}
        for change in ({'reading': held['reading']}, {'reading': held['reading'].replace('ょ', 'よ') + 'ー'}, {'accepted': held['accepted']}, {'family': held['family']},
                       {'roots': held['roots']}, {'reading': 'その' + word + 'も'}, {'prefix_of': child['prefix_of']}, {'prefix_of': 'gone'}, {'id': held['id']}):
            with self.subTest(change):
                self.assertTrue(generate.leaks([*self.records, {**blank, **change}]))
        self.assertEqual(generate.leaks([*self.records, blank]), [])

    def test_more_than_the_vocabulary_gives_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            small = Path(folder) / 'vocabulary.tsv'
            small.write_text('kind\ttype\treading\tsurfaces\tforms\ngeneral\tthing\tかばん\t鞄\t\n')
            with mock.patch.object(generate, 'VOCABULARY', small), self.assertRaisesRegex(RefusedData, 'only'):
                generate.generate(2000, 42, False)
        for count, seed in ((0, 1), (1_000_001, 1), (10, -1), (True, 1)):
            with self.assertRaises(RefusedData):
                generate.generate(count, seed, False)

    def test_keys(self):
        for reading, typed in (('きって', 'kitte'), ('こんな', "kon'na"), ('かんい', "kan'i"), ('まっちゃ', 'maccha'), ('ふぁいる', 'fairu'), ('でーた', 'de-ta'), ('あっ', 'axtu'), ('3じ', '3zi')):
            self.assertEqual(keys.joined(keys.units(reading)), (reading, typed))
        self.assertIsNone(keys.units('漢字'))
        self.assertEqual(keys.beginnings(keys.units('きって')), [('き', 'ki', ''), ('き', 'kit', 't'), ('き', 'kitt', 'tt')])

    @unittest.skipUnless(BINARY.is_file(), 'the probe is not built')
    def test_the_app_reads_the_keys_as_expected(self):
        with tempfile.NamedTemporaryFile() as engine, Probe(engine=Path(engine.name)) as probe:
            for record in self.records:
                if record['typed_keys'] is not None:
                    answer = probe.ask(record['id'], keys=record['typed_keys'], modes=[])
                    self.assertEqual((answer['reading'], answer['unfinished']), (record['reading'], record['unfinished']), record['typed_keys'])


class ImportTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name).resolve() / 'i.jsonl'
        self.store = Store.in_memory()
        self.addCleanup(self.store.close)

    def write(self, *options):
        importers.write_inputs(self.path, *generate.generate(*options))

    def test_input_is_brought_in_once(self):
        self.write(200, 5, True)
        self.assertEqual([importers.import_inputs(self.store, self.path)['added'] for _ in range(2)], [200, 0])
        importers.import_repository(self.store)
        self.assertEqual([item for item in problems(self.store) if item.severity == 'error'], [])
        self.assertEqual(self.store.db.execute('SELECT count(*) FROM inputs JOIN inputs AS whole ON whole.id=inputs.prefix_of WHERE inputs.split=whole.split').fetchone()[0], 60)
        # Another set may share some of it.
        self.path = self.path.with_name('other.jsonl')
        self.write(400, 5, True)
        self.assertLess(importers.import_inputs(self.store, self.path)['added'], 400)
        self.assertEqual(self.store.counts()['sources'], 5)

    def test_nothing_else_gets_in(self):
        self.write(50, 5, False)
        data, manifest = self.path.read_bytes(), importers.manifest_of(self.path)
        original = json.loads(manifest.read_text())
        self.path.write_bytes(data + data.splitlines(keepends=True)[0].replace(b'synthetic-', b'typed-'))
        with self.assertRaisesRegex(RefusedData, 'generate it again'):
            importers.import_inputs(self.store, self.path)
        self.path.write_bytes(data)
        for change in ({'license': 'other'}, {'count': 49}, {'seed': 'x'}, {'generator': 9}):
            manifest.write_text(json.dumps({**copy.deepcopy(original), **change}))
            with self.assertRaises(RefusedData, msg=change):
                importers.import_inputs(self.store, self.path)
        manifest.unlink()
        with self.assertRaises(RefusedData):
            importers.import_inputs(self.store, self.path)
        self.assertEqual(self.store.counts()['inputs'], 0)

    def test_a_file_is_not_overwritten(self):
        self.write(20, 5, False)
        with self.assertRaises(UnsafePath):
            self.write(20, 5, False)

    def test_a_damaged_vocabulary_is_refused(self):
        head = 'kind\ttype\treading\tsurfaces\tforms\n'
        for rows in ('general\tthing\tカバン\t鞄\t\n', 'general\tthing\tかばん\t鞄|\t\n', 'general\tthing\tかばん\t鞄\t\n' * 2):
            with self.assertRaises(RefusedData, msg=rows):
                generate.vocabulary((head + rows).encode())


if __name__ == '__main__':
    unittest.main()
