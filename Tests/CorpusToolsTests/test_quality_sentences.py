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


class Word:
    def __init__(self, reading):
        self.feature = ['*'] * 20 + [reading]


def tagger(readings):
    """Reads each sentence as the table says, in one word."""
    return lambda text: [Word(readings[text])]


class FreshSetTests(unittest.TestCase):
    def write(self, folder, lines, used):
        import bz2
        import json
        archive = folder / 'tatoeba.tsv.bz2'
        with bz2.open(archive, 'wt', encoding='utf-8') as stream:
            for number, text in lines:
                stream.write(f'{number}\tjpn\t{text}\tsomeone\t\\N\t\\N\n')
        files = []
        for name, items in used.items():
            path = folder / f'{name}.json'
            path.write_text(json.dumps(items, ensure_ascii=False))
            files.append(path)
        return archive, files

    def left_out(self, base, count):
        """Made-up sentences that the models leave out, by the rule of add_sentences.py."""
        found, number = [], 0
        while len(found) < count:
            text = f'{base}{number}'
            if sentences.is_left_out(text):
                found.append(text)
            number += 1
        return found

    def test_only_left_out_readings_no_set_has(self):
        import json
        texts = self.left_out('木', 5)
        kept = self.left_out('猫', 1)[0]
        readings = {texts[0]: 'き', texts[1]: 'か' * 20, texts[2]: 'あ' * 20, texts[3]: 'い' * 10, texts[4]: 'う' * 30, kept: 'え' * 18}
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            # あ… is a reading a used set has; い… is as long as the sets themselves take; う… is too long.
            archive, used = self.write(folder, [(n, t) for n, t in enumerate([*texts, kept], 1)], {'development': [['あ' * 20, '別の文']]})
            found = sentences.make_fresh_set(archive, folder / 'out', tagger(readings), used, count=5, seed=1)
            items = json.loads((folder / 'out/fresh-holdout.json').read_text())
            self.assertEqual(sorted(r for r, _ in items), sorted(['き', 'か' * 20, 'え' * 18]))
            self.assertEqual((found['short'], found['long']), (1, 2))
            manifest = json.loads((folder / 'out/fresh-holdout.manifest.json').read_text())
            self.assertEqual(manifest['excluded'][0]['file'], 'development.json')
            self.assertEqual(sorted(manifest['tatoeba_ids']), [1, 2, 6])
            self.assertEqual(manifest['sha256'], found['sha256'])
            # Made once: it is not made again over itself.
            with self.assertRaises(RefusedData):
                sentences.make_fresh_set(archive, folder / 'out', tagger(readings), used, count=5, seed=1)

    def test_a_sentence_a_set_has_is_left_out_with_any_reading(self):
        import json
        text = self.left_out('犬', 1)[0]
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            archive, used = self.write(folder, [(1, text)], {'training': [['べつのよみ', text]]})
            sentences.make_fresh_set(archive, folder / 'out', tagger({text: 'け' * 20}), used, count=5, seed=1)
            self.assertEqual(json.loads((folder / 'out/fresh-holdout.json').read_text()), [])

    def test_the_next_fresh_set_leaves_out_the_first_and_may_take_longer_readings(self):
        import json
        texts = self.left_out('鳥', 3)
        readings = {texts[0]: 'さ' * 20, texts[1]: 'し' * 30, texts[2]: 'す' * 60}
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            archive, used = self.write(folder, [(n, t) for n, t in enumerate(texts, 1)], {'development': [['べつ', '別の文']]})
            sentences.make_fresh_set(archive, folder / 'out', tagger(readings), used, count=5, seed=1)
            first = folder / 'out/fresh-holdout.json'
            self.assertEqual([r for r, _ in json.loads(first.read_text())], ['さ' * 20])
            found = sentences.make_fresh_set(archive, folder / 'out', tagger(readings), [*used, first], count=5, seed=1, name='fresh-holdout-2', longest=40)
            items = json.loads((folder / 'out/fresh-holdout-2.json').read_text())
            # Not the reading of the first set, and not longer than asked.
            self.assertEqual([r for r, _ in items], ['し' * 30])
            manifest = json.loads((folder / 'out/fresh-holdout-2.manifest.json').read_text())
            self.assertEqual([e['file'] for e in manifest['excluded']], ['development.json', 'fresh-holdout.json'])
            self.assertEqual((manifest['rule']['fresh_longest'], found['sentences']), (40, 1))
            for bad in [{'name': 'next'}, {'name': '../x-holdout'}, {'longest': 16}, {'longest': 1000}]:
                with self.assertRaises(RefusedData, msg=bad):
                    sentences.make_fresh_set(archive, folder / 'out', tagger(readings), used, count=5, seed=1, **{'name': 'fresh-holdout-3', **bad})


if __name__ == '__main__':
    unittest.main()
