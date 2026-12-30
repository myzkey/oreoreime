from pathlib import Path
import sys
import unittest

try:
    import mlx.core  # noqa: F401  The trainer imports the scorer.
    import numpy as np
except ImportError:
    np = None

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Packages/CorpusIME/Python'))


@unittest.skipIf(np is None, 'needs mlx and numpy, as in build/data/wiki-tools')
class FitTests(unittest.TestCase):
    def test_the_answer_gets_cheaper_and_the_size_is_kept(self):
        import train_ranking
        start = np.ones(10)
        # The answer (second) costs more at first: it has more of the last feature.
        values = np.zeros((2, 10))
        values[0, 0], values[1, 9] = 1.0, 2.0
        found = [(values, [1], ['a', 'b'])]
        self.assertEqual(train_ranking.first(start, found), 0)
        learned = train_ranking.fit(found, start, 0.0, 1, steps=200)
        self.assertAlmostEqual(float(np.linalg.norm(learned)), float(np.linalg.norm(start)))
        self.assertEqual(train_ranking.first(learned, found), 1)

    def test_without_an_answer_nothing_moves(self):
        import train_ranking
        start = np.arange(1.0, 11.0)
        learned = train_ranking.fit([(np.ones((2, 10)), [], ['a', 'b'])], start, 0.1, 1, steps=10)
        self.assertTrue(np.allclose(learned, start))


if __name__ == '__main__':
    unittest.main()
