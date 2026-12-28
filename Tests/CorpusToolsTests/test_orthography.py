import importlib.util
from pathlib import Path
import random
import unittest
import sys
from collections import OrderedDict
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Packages/CorpusIME/Python'))
spec = importlib.util.spec_from_file_location('orthography', ROOT / 'Packages/CorpusIME/Python/orthography.py')
orth = importlib.util.module_from_spec(spec)
spec.loader.exec_module(orth)


class OrthographyTests(unittest.TestCase):
    def test_best_candidate_is_preserved_and_identity_is_exact(self):
        rng = random.Random(20261228)
        for _ in range(50):
            items = [(f'candidate-{i}', rng.uniform(-100, 100)) for i in range(40)]
            keys = [i % 7 for i in range(40)]
            expected = sorted(items, key=lambda r: (r[1], r[0]))
            self.assertEqual(orth.compress(items, keys, 1), expected)
            for temperature in [.93, .5, .1]:
                result = orth.compress(items, keys, temperature)
                self.assertEqual(result[0][0], expected[0][0])
                self.assertEqual({r[0] for r in result}, {r[0] for r in items})

    def test_source_lemma_groups_spelling_without_merging_homophones(self):
        def node(surface, lemma):
            f = ['*'] * 29
            f[0], f[6], f[7], f[20] = '名詞', 'レイ', lemma, 'レイ'
            return SimpleNamespace(surface=surface, feature=f)
        model = orth.Orthography.__new__(orth.Orthography)
        model.mode = 'lemma'
        model.cache = OrderedDict()
        model.tagger = lambda s: [node(s, '例' if s in ['例', 'れい'] else '礼')]
        self.assertEqual(model.key('例'), model.key('れい'))
        self.assertNotEqual(model.key('例'), model.key('礼'))

    def test_invalid_temperature_and_missing_keys_are_rejected(self):
        for temperature in [0, -1, 2, float('nan')]:
            with self.assertRaises(ValueError):
                orth.compress([('例', 1)], ['x'], temperature)
        with self.assertRaises(ValueError):
            orth.compress([('例', 1)], [], .93)



if __name__ == '__main__':
    unittest.main()
