"""Counts of everyday sentences, added to the word models."""
import importlib.util
from pathlib import Path
import struct
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('add_sentences', ROOT / 'Packages/CorpusIME/Python/add_sentences.py')
tool = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tool)


def words_of(sentence):
    kinds = {'昨日': '名詞', 'は': '助詞', '寝': '動詞'}
    return [(word, kinds.get(word, '記号')) for word in sentence.split()]


class AddSentencesTests(unittest.TestCase):
    ids = {'': 0, '昨日': 1, 'は': 2, '寝': 3}

    def test_content_words_are_paired_across_particles(self):
        single, pairs = tool.count(['昨日 は 寝', '昨日 〆 寝'], self.ids, words_of)
        self.assertEqual(single[0], {1: 2, 2: 1, 3: 2})
        self.assertEqual(pairs[0], {1 << 32 | 2: 1, 2 << 32 | 3: 1})
        self.assertEqual(pairs[1], {1 << 32 | 3: 2})

    def test_counts_are_added_and_pairs_stay_in_order(self):
        model = struct.pack('<8sII3I', b'OREWORD5', 3, 1, 0, 5, 6) + struct.pack('<QI', 2 << 32 | 1, 4)
        result = tool.merged(model, {1: 1, 9: 1}, {1 << 32 | 2: 3, 2 << 32 | 1: 1, 1 << 32 | 9: 7})
        self.assertEqual(struct.unpack_from('<8sII3I', result), (b'OREWORD5', 3, 2, 0, 6, 6))
        self.assertEqual(list(struct.iter_unpack('<QI', result[28:])), [(1 << 32 | 2, 3), (2 << 32 | 1, 5)])
        with self.assertRaises(ValueError):
            tool.merged(model[:-1], {}, {})

    def test_the_same_sentences_are_always_left_out(self):
        self.assertEqual(tool.is_left_out('昨日は寝た。'), tool.is_left_out('昨日は寝た！'))
        left_out = sum(tool.is_left_out(f'{n}番目の文') for n in range(4000))
        self.assertTrue(120 < left_out < 280, left_out)

    def test_character_model_is_written_as_figures_and_full_stops_are_dropped(self):
        tables, unknown = tool.character_model(['ねこ１。', 'ねこ1'], minimum=1)
        self.assertNotIn(ord('１'), tables[0])
        self.assertNotIn(ord('。'), tables[0])
        self.assertLess(tables[0][ord('ね')], unknown)
        self.assertIn(ord('ね') << 21 | ord('こ'), tables[1])

    def test_mixed_models_keep_what_either_knows(self):
        base = tool.character_model(['いぬがいる'], minimum=1)
        own = tool.character_model(['ねこがいる'], minimum=1)
        model = tool.read_model(tool.mixed(base, own, share=0.25))
        key = ord('ね') << 21 | ord('こ')
        self.assertLess(tool.cost(model, key, 1), tool.cost(base, key, 1))
        self.assertGreater(tool.cost(model, key, 1), tool.cost(own, key, 1))
        same = tool.read_model(tool.mixed(base, own, share=0))
        dog = ord('い') << 21 | ord('ぬ')
        self.assertAlmostEqual(tool.cost(same, dog, 1), tool.cost(base, dog, 1), places=5)
        with self.assertRaises(ValueError):
            tool.read_model(tool.mixed(base, own)[:-1])


if __name__ == '__main__':
    unittest.main()
