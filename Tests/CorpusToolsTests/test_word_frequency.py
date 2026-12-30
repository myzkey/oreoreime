"""How often the words of the dictionary are found on the web, as the engine reads it."""
import importlib.util
from pathlib import Path
import struct
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('word_frequency', ROOT / 'Scripts/generate-word-frequency.py')
frequency = importlib.util.module_from_spec(spec)
spec.loader.exec_module(frequency)


class WordFrequencyTests(unittest.TestCase):
    def test_counts_are_stored_as_logarithms_by_word(self):
        lines = ['昨日\t7101227\n', '胡粉\t1898\n', '知らない\t5\n', 'か\u3099\t9\n', '\t3\n']
        data = frequency.encoded(['', '昨日', '胡粉', 'が', '無い'], lines)
        self.assertEqual(struct.unpack_from('<8sII', data), (b'OREFREQ1', 5, 0))
        self.assertEqual(list(data[16:]), [0, 158, 75, 23, 0])


if __name__ == '__main__':
    unittest.main()
