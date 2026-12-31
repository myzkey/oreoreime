from pathlib import Path
import sys
import unittest

try:
    import numpy as np
except ImportError:
    np = None

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Packages/CorpusIME/Python'))


def sentence(candidates, right, w0=1.0):
    return {'reading': 'あ', 'sentence': 'x', 'w0': w0, 'right': right,
            'candidates': [[cost, surface, [list(w) for w in words]] for cost, surface, words in candidates]}


@unittest.skipIf(np is None, 'needs numpy, as in build/data/wiki-tools')
class LocalCostTests(unittest.TestCase):
    def pools(self, sentences):
        import train_local_costs
        vocabulary = {}
        return train_local_costs.Pools(sentences, vocabulary, grow=True), vocabulary

    def test_a_spelling_that_loses_again_and_again_gets_cheaper_and_is_capped(self):
        import train_local_costs
        kana, kanji = ('ください', 'ください', 5), ('ください', '下さい', 5)
        found = [sentence([(10.0, '下さい', [kanji]), (10.5, 'ください', [kana])], [1], w0=0.5) for _ in range(3)]
        pools, vocabulary = self.pools(found)
        size = len(vocabulary)
        self.assertEqual(pools.first(np.zeros(size)), 0)
        support = pools.support(size)
        self.assertEqual(support.tolist(), [3, 3])
        costs = train_local_costs.fit(pools, size, support >= 2, 1.0, 0.0, 0.0, 0.8, 300, 0.05)
        self.assertEqual(pools.first(costs), 3)
        self.assertLessEqual(np.abs(costs).max(), 0.8 + 1e-12)
        # The lexical weight of the ranking scales what a correction does.
        added = np.tile(costs[[vocabulary[kanji], vocabulary[kana]]], 3)
        self.assertTrue(np.allclose(pools.scores(costs), pools.base + 0.5 * added))

    def test_too_little_support_or_no_answer_learns_nothing(self):
        import train_local_costs
        a, b = ('あ', '亜', 1), ('あ', '阿', 1)
        pools, vocabulary = self.pools([sentence([(1.0, '亜', [a]), (2.0, '阿', [b])], [1]),
                                        sentence([(1.0, '亜', [a]), (2.0, '阿', [b])], [])])
        self.assertEqual(pools.count, 1)
        size = len(vocabulary)
        costs = train_local_costs.fit(pools, size, pools.support(size) >= 2, 1.0, 0.0, 0.0, 3.0, 50, 0.05)
        self.assertFalse(costs.any())

    def test_words_that_are_on_every_candidate_do_not_move(self):
        import train_local_costs
        shared, a, b = ('は', 'は', 2), ('あ', '亜', 1), ('あ', '阿', 1)
        pools, vocabulary = self.pools([sentence([(1.0, '亜は', [a, shared]), (1.2, '阿は', [b, shared])], [1])] * 2)
        size = len(vocabulary)
        costs = train_local_costs.fit(pools, size, pools.support(size) >= 1, 1.0, 0.0, 0.0, 3.0, 100, 0.05)
        self.assertEqual(costs[vocabulary[shared]], 0)
        self.assertGreater(costs[vocabulary[a]], 0)
        self.assertLess(costs[vocabulary[b]], 0)


if __name__ == '__main__':
    unittest.main()
