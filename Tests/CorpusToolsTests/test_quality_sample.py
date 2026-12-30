from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
sys.path.insert(0, str(ROOT / 'Tests/CorpusToolsTests'))
from ime_quality import sample  # noqa: E402
from ime_quality.errors import RefusedData  # noqa: E402
from test_quality_evaluate import LABELS, item, measurement  # noqa: E402


def value():
    # 橋 is the answer, 葉し known wrong, 箸 known right; the rest not known.
    return measurement(item('1', ['橋', '葉し', 'x', 'y']), item('2', ['x', '箸', 'z']), labels=LABELS)


class SampleTests(unittest.TestCase):
    def test_only_what_is_not_known_is_drawn_each_once(self):
        rows = sample.draw(value(), 'conversion', 10, 1)
        self.assertEqual(sorted(row['surface'] for row in rows), ['x', 'y', 'z'])
        self.assertEqual(len(sample.draw(value(), 'conversion', 2, 1)), 2)
        self.assertEqual(sample.draw(value(), 'conversion', 3, 7), sample.draw(value(), 'conversion', 3, 7))
        with self.assertRaises(RefusedData):
            sample.draw(value(), 'diagnostic', 3, 1)

    def test_the_estimate_counts_places(self):
        found = sample.estimate(value(), 'conversion', {('はし', 'x'): 'invalid', ('はし', 'y'): 'valid', ('はし', 'z'): 'unsure'})
        self.assertEqual((found['places'], found['knownWrong'], found['unknown']), (7, 1, 4))
        # x is at two places, y at one; z is left out of the share.
        self.assertEqual(found['sample'], {'places': 4, 'invalid': 2, 'valid': 1, 'unsure': 1, 'candidates': 3})
        self.assertAlmostEqual(found['invalidShareOfUnknown'], 2 / 3)
        self.assertAlmostEqual(found['invalid@8']['estimate'], (1 + 2 / 3 * 4) / 7)
        self.assertLessEqual(found['invalid@8']['low'], found['invalid@8']['estimate'])
        self.assertGreaterEqual(found['invalid@8']['high'], found['invalid@8']['estimate'])

    def test_nothing_judged_is_not_a_rate(self):
        found = sample.estimate(value(), 'conversion', {})
        self.assertIsNone(found['invalid@8']['estimate'])
        self.assertIn('not known', sample.describe(found))

    def test_the_file_goes_both_ways_and_refuses_other_labels(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / 's.tsv'
            sample.write(sample.draw(value(), 'conversion', 3, 1), path)
            self.assertEqual(sample.read(path), {})
            with self.assertRaises(FileExistsError):
                sample.write([], path)
            path.write_text(path.read_text().replace('\t\t\n', '\tinvalid\t\n', 1))
            self.assertEqual(list(sample.read(path).values()), ['invalid'])
            path.write_text(path.read_text().replace('\tinvalid\t', '\tbad\t'))
            with self.assertRaises(RefusedData):
                sample.read(path)

    def test_no_part_that_makes_exclusions_reads_it(self):
        for name in ('build_filter', 'export', 'importers', 'review'):
            text = (ROOT / f'Tools/IMEQuality/ime_quality/{name}.py').read_text()
            self.assertNotIn('evaluation-labels', text, name)
            self.assertNotIn('import sample', text, name)


if __name__ == '__main__':
    unittest.main()
