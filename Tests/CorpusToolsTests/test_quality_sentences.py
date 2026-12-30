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


class ScoreTests(unittest.TestCase):
    def test_exact_approved_and_proposed_are_apart(self):
        rows = [row('a', '下さい', 'ください'), row('b', '分かる', 'わかる', status='proposed'), row('c', '鞄', 'かばん', status='rejected')]
        items = [('いいよ', '良いよ'), ('ください', '下さい'), ('わかる', '分かる'), ('かばん', '鞄'), ('なし', '無し')]
        shown = [['良いよ'], ['ください', '下さい'], ['わかる'], ['かばん'], None]
        result = sentences.score(items, shown, rows)
        self.assertEqual(result['failed'], 1)
        self.assertEqual(result['variants'], {'proposed': 1, 'approved': 1, 'rejected': 1})
        self.assertEqual([result[way]['top1']['count'] for way in ('exact', 'approved', 'proposed')], [1, 2, 3])
        self.assertEqual(result['exact']['recall@8']['count'], 2)
        self.assertEqual(result['proposedRowsThatChangedTop1'], {'a': 1, 'b': 1})
        self.assertEqual([miss['wanted'] for miss in result['misses']], ['分かる', '鞄', '無し'])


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

    def test_left_out_as_the_models_decide(self):
        sys.path.insert(0, str(ROOT / 'Packages/CorpusIME/Python'))
        import add_sentences
        for text in ('喋りすぎだと思う。', 'ああ君がやったんだね', '今日は晴れ！', 'こんにちは'):
            self.assertEqual(sentences.is_left_out(text), add_sentences.is_left_out(text))


if __name__ == '__main__':
    unittest.main()
