import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest

try:
    import numpy as np
except ImportError:
    np = None

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Packages/CorpusIME/Python'))
if np is not None:
    import train_validity  # noqa: E402
    import validity  # noqa: E402
NEEDS = unittest.skipIf(np is None, 'needs numpy, as in build/data/wiki-tools')


def doubting(*doubted, threshold=0.9, window=20, automatic=0.9, scores=None):
    """A validity that doubts the given surfaces, without models."""
    found = validity.Validity.__new__(validity.Validity)
    found.threshold, found.window, found.automatic = threshold, window, automatic
    found.tagger = found.words = None
    validity.describe = lambda *args: {}
    scores = scores or {}
    found.doubt = lambda reading, surface, rank, first, described=None: scores.get(surface, 1.0 if surface in doubted else 0.0)
    return found


@NEEDS
class ReorderTests(unittest.TestCase):
    def setUp(self):
        self.describe = validity.describe

    def tearDown(self):
        validity.describe = self.describe

    def test_doubted_ones_go_after_the_others_and_nothing_is_lost(self):
        result = ['美術館', '美術観', '美術間', 'びじゅつかん', '美術官']
        self.assertEqual(doubting('美術観', '美術官').reorder(result, 'びじゅつかん'), ['美術館', '美術間', 'びじゅつかん', '美術観', '美術官'])

    def test_the_first_the_reading_and_letters_never_move(self):
        result = ['一書', 'いっしょ', 'issho', '🤝', '一緒']
        self.assertEqual(doubting('一書', 'いっしょ', 'issho', '🤝').reorder(result, 'いっしょ'), result)

    def test_only_the_window_is_looked_at(self):
        result = ['a', *[f'語{i}' for i in range(30)]]
        moved = doubting('語25', '語3', window=10).reorder(result, 'ご')
        self.assertEqual(moved[:10], ['a', '語0', '語1', '語2', '語4', '語5', '語6', '語7', '語8', '語3'])
        self.assertEqual(moved[10:], result[10:])
        self.assertEqual(doubting('x').reorder(['y', 'x'], 'え'), ['y', 'x'])


@NEEDS
class TypingTests(unittest.TestCase):
    """What the list shown while typing leaves out, which conversion still shows."""

    def setUp(self):
        self.describe = validity.describe

    def tearDown(self):
        validity.describe = self.describe

    def test_a_lower_threshold_only_marks_and_moves_nothing_more(self):
        result = ['美術館', '美術観', '美術間', '美術官', 'びじゅつかん']
        found = doubting(automatic=0.6, scores={'美術観': 0.95, '美術間': 0.7, '美術官': 0.3})
        doubts = found.judge(result, 'びじゅつかん')
        self.assertEqual(found.reorder(result, 'びじゅつかん', doubts), ['美術館', '美術間', '美術官', 'びじゅつかん', '美術観'])
        shown = found.reorder(result, 'びじゅつかん', doubts)
        self.assertEqual([shown[i] for i in found.doubted(shown, doubts)], ['美術間', '美術観'])

    def test_the_first_the_reading_in_kana_and_letters_are_never_marked(self):
        result = ['一書', 'いっしょ', 'イッショ', 'issho', '🤝', '一緒']
        found = doubting(*result, automatic=0.5)
        doubts = found.judge(result, 'いっしょ')
        self.assertEqual(set(doubts), {'一緒'})
        self.assertEqual(found.doubted(['一緒', *result], doubts), [6])

    def test_only_the_window_is_marked(self):
        result = ['a', *[f'語{i}' for i in range(30)]]
        found = doubting(*result, window=10, automatic=0.5)
        self.assertEqual(found.doubted(result, found.judge(result, 'ご')), list(range(1, 10)))

    def test_the_weights_reject_a_typing_threshold_above_the_other(self):
        found = validity.Validity.__new__(validity.Validity)
        with self.assertRaises(ValueError):
            validity.Validity.__init__(found, {'weights': str(ROOT / 'Data/candidate-validity.json'), 'threshold': 0.9, 'window': 20,
                                               'automatic_threshold': 0.95, 'morphology': '', 'lexicon': ''})

    def test_the_profile_marks_less_surely_than_it_moves(self):
        settings = json.loads((ROOT / 'Data/engine-profile.json').read_text())['validity']
        self.assertLessEqual(0.5, settings['automatic_threshold'])
        self.assertLess(settings['automatic_threshold'], settings['threshold'])


@NEEDS
class PartsTests(unittest.TestCase):
    def test_words_and_pairs_are_found(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            (folder / 'vocabulary.json').write_text(json.dumps(['', '美術', '館', '観']))
            pairs = np.array([(1 << 32 | 2, 5)], [('k', '<u8'), ('c', '<u4')])
            (folder / 'wordlm.bin').write_bytes(b'OREWORD5' + struct.pack('<II', 4, 1) + np.array([0, 9, 3, 1], '<u4').tobytes() + pairs.tobytes())
            validity.make_lexicon(folder / 'vocabulary.json', folder / 'wordlm.bin', folder / 'lexicon.npz')
            words = validity.Words(folder / 'lexicon.npz')
            self.assertEqual([words.known(s) for s in ('美術', '観', '無い')], [1, 3, 0])
            self.assertTrue(words.pair(1, 2))
            self.assertFalse(words.pair(1, 3))
            self.assertAlmostEqual(words.log(1), np.log1p(9))

    def test_fit_finds_the_side_and_never_divides_by_nothing(self):
        values = np.array([[0.0, 1.0], [1.0, 1.0], [2.0, 1.0], [3.0, 1.0]])
        weights, bias, mean, scale = train_validity.fit(values, np.array([0.0, 0.0, 1.0, 1.0]))
        self.assertGreater(weights[0], 0)
        self.assertEqual(scale[1], 1.0)
        self.assertTrue(np.all(np.isfinite(weights)))

    def test_the_weights_of_this_repository_fit_the_features(self):
        weights = json.loads((ROOT / 'Data/candidate-validity.json').read_text())
        self.assertEqual(tuple(weights['names']), validity.NAMES)
        self.assertEqual(len(weights['weights']), len(validity.NAMES))
        self.assertTrue(all(value > 0 for value in weights['scale']))
        self.assertIn('language model', weights['trained']['source'])


if __name__ == '__main__':
    unittest.main()
