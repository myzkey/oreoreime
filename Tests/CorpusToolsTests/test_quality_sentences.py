from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import sentences  # noqa: E402
from ime_quality.errors import RefusedData  # noqa: E402


def row(identity, written, variant, guard='any', status='approved'):
    return {'id': identity, 'written': written, 'variant': variant, 'guard': guard, 'basis': 'test', 'status': status}


class SpellingTests(unittest.TestCase):
    def test_both_ways_and_together(self):
        rows = [row('a', '下さい', 'ください'), row('b', '私達', '私たち')]
        self.assertEqual(sentences.spellings('私達に下さい', rows), {'私達に下さい', '私たちに下さい', '私達にください', '私たちにください'})
        self.assertEqual(sentences.spellings('私たちにください', rows), {'私達に下さい', '私たちに下さい', '私達にください', '私たちにください'})

    def test_a_guard_keeps_a_word_inside_another(self):
        rows = [row('a', '分から', 'わから', 'not-after-kanji')]
        self.assertEqual(sentences.spellings('自分から言う', rows), {'自分から言う'})
        self.assertIn('よくわからない', sentences.spellings('よく分からない', rows))

    def test_nothing_without_rows(self):
        self.assertEqual(sentences.spellings('私達', []), {'私達'})


class TableTests(unittest.TestCase):
    def test_the_table_of_this_repository_is_right(self):
        rows = sentences.variants()
        self.assertTrue(rows)
        # Only a person approves a way of writing.
        self.assertEqual({item['status'] for item in rows} - set(sentences.STATUSES), set())

    def test_a_wrong_table_is_refused(self):
        head = '\t'.join(sentences.COLUMNS) + '\n'
        for body in ('a\t下さい\tください\tany\tx\tmaybe\n', 'a\t下さい\t下さい\tany\tx\tproposed\n',
                     'a\t下さい\tください\tany\tx\tproposed\na\t事\tこと\tany\tx\tproposed\n', 'a\t下さい\tください\tsomewhere\tx\tproposed\n'):
            with self.subTest(body=body), tempfile.TemporaryDirectory() as folder:
                path = Path(folder) / 'v.tsv'
                path.write_text(head + body)
                with self.assertRaises(RefusedData):
                    sentences.variants(path)

    def test_a_set_has_a_reading_and_a_spelling_each(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / 'set.json'
            path.write_text('[["ほし", "星"], {"reading": "あ", "surface": "亜", "family": "f", "category": null}]')
            self.assertEqual(sentences.read_set(path), [('ほし', '星'), ('あ', '亜')])
            for wrong in ('[]', '{}', '[["ほし"]]', '[{"reading": "ほし"}]', 'x'):
                path.write_text(wrong)
                with self.subTest(wrong), self.assertRaises(RefusedData):
                    sentences.read_set(path)


if __name__ == '__main__':
    unittest.main()
