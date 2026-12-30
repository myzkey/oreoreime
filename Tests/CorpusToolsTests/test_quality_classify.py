import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import classify  # noqa: E402
from ime_quality.classify import Known, Rules  # noqa: E402
from ime_quality.lexicon import Lexicon, configured  # noqa: E402
from ime_quality.errors import QualityError  # noqa: E402
from ime_quality.importers import import_repository  # noqa: E402
from ime_quality.model import FINGERPRINTS, NEGATIVE  # noqa: E402
from ime_quality.store import Store  # noqa: E402
from ime_quality.validate import problems  # noqa: E402

# Reading, spelling, cost, and 0 for the usual spelling.
WORDS = [('でーた', 'データ', 2.8, 0), ('でー', 'デー', 3.1, 0.2), ('た', '多', 14, 6.3), ('た', '他', 11, 4.5), ('さーばー', 'サーバー', 2.1, 0), ('さーばー', 'server', 5.8, 6.1), ('さーば', 'サーバ', 4.5, 0),
         ('さー', 'サー', 7.3, 1), ('ば', '馬', 16, 3.9), ('ば', '場', 14.5, 4.2), ('えんじん', 'エンジン', 3.9, 0), ('えんじん', '円陣', 14.3, 4.3), ('えんじん', '猿人', 14.3, 5.3), ('えん', 'エン', 9, 3), ('じん', '人', 9, 0),
         ('かーてん', 'カーテン', 2.6, 0), ('かー', 'カー', 5, 0), ('てん', '点', 8, 0), ('ぱんや', 'パンヤ', 4.4, 0), ('ぱん', 'パン', 2, 0), ('や', '屋', 9, 2), ('こんびに', 'コンビニ', 2, 0), ('こんび', 'コンビ', 4, 0), ('に', 'に', 8.6, 0),
         ('に', '2', 4.7, 3), ('ち', '血', 13, 2.6), ('にち', '日', 6, 0), ('がつ', '月', 6, 0), ('せみなー', 'セミナー', 2, 0), ('なー', 'なー', 12, 1), ('すきー', 'スキー', 2, 0), ('すき', '好き', 8, 0), ('めがね', 'メガネ', 8.9, 0.6), ('め', '目', 9, 0),
         ('が', 'が', 8, 0), ('ね', 'ね', 8, 0), ('でばっぐ', 'デバッグ', 3, 0), ('で', 'で', 8, 0), ('で', '出', 14, 4), ('ばっぐ', 'バッグ', 3, 0), ('みせ', '店', 8, 0), ('はこ', '箱', 9, 0), ('はこ', '函', 14, 5), ('はこ', '運', 14, 9), ('を', 'を', 8, 0),
         ('みる', '見る', 9, 0), ('みる', '観る', 11, 4), ('ひっこし', '引っ越し', 9, 0), ('ひっこし', '引越', 9, 2), ('しらべ', '調べ', 9, 0), ('まれ', '稀有', 24, 3), ('ふぃるたー', 'フィルター', 3, 0), ('だす', '出す', 9, 0),
         ('うぇぶさいと', 'ウェブサイト', 3, 0), ('うぇぶ', 'Web', 5, 3), ('さいと', 'サイト', 3, 0)]
PRINTS = {name: name for name in FINGERPRINTS}


class RuleTests(unittest.TestCase):
    def setUp(self):
        self.known = Known()
        self.lexicon = Lexicon.of(WORDS)
        self.addCleanup(self.lexicon.close)

    def judged(self, reading, surface, *origins):
        return Rules(self.lexicon, self.known).judge(reading, surface, origins or ('search',))

    def expect(self, label, reason, *pairs):
        for reading, surface in pairs:
            with self.subTest(f'{reading} → {surface}'):
                self.assertEqual(self.judged(reading, surface)[:2], (label, reason))

    def test_borrowed_words_cut_up(self):
        self.expect('invalid', 'split-loanword', ('でーた', 'デー多'), ('さーばー', 'サー馬ー'), ('さーばー', 'サー場ー'), ('でーたをみる', 'デー多を見る'))
        self.expect('low_quality', 'split-loanword-into-words', ('かーてん', 'カー点'))
        self.assertEqual(self.judged('でーた', 'デー多')[2], {'word': 'データ', 'written': 'デー多', 'pieces': 'デー|多'})

    def test_what_is_right_is_left_alone(self):
        self.expect('valid', 'loanword', ('さーばー', 'サーバー'), ('さーば', 'サーバ'), ('えんじん', 'エンジン'))
        self.expect('context_dependent', 'same-reading', ('えんじん', '円陣'), ('えんじん', '猿人'))
        self.expect('valid', 'dictionary-word', ('ひっこし', '引越'), ('ひっこし', '引っ越し'))
        self.expect('valid_variant', 'dictionary-spelling', ('さーばー', 'server'))
        self.expect('valid_variant', 'as-typed', ('さーばー', 'さーばー'), ('ひっこし', 'ひっこし'))
        self.expect('unknown', 'composed', ('ぱんや', 'パン屋'), ('こんびに', 'コンビに'), ('すきー', '好きー'), ('めがね', '目がね'), ('うぇぶさいと', 'Webサイト'), ('みせでばっぐをみる', '店でバッグを見る'))

    def test_a_number_that_changes(self):
        self.expect('invalid', 'number-changed', ('1がつ10にち', '1月102血'), ('1がつ10にち', '1月102ち'))
        self.expect('unknown', 'composed', ('1がつ10にち', '1月10日'), ('1がつ10にち', '1月10に血'))

    def test_mixed_kana_is_poor_but_not_wrong(self):
        self.expect('low_quality', 'mixed-kana', ('せみなー', 'セミなー'))

    def test_too_little_is_known(self):
        self.expect('unknown', 'not-in-dictionary', ('ぴよぴよ', '雛雛'))
        self.expect('unknown', 'rare-word', ('まれ', '稀有'))
        self.expect('unknown', 'composed', ('はこをみる', '函を観る'))

    def test_what_other_parts_of_the_app_made_is_never_refused(self):
        for origin in ('calculation', 'date', 'address', 'emoji', 'kaomoji', 'symbol', 'correction'):
            label, reason, _ = self.judged('でーた', 'デー多', 'search', origin)
            self.assertEqual((label, reason), ('context_dependent', f'made-by-{origin}'))
        self.assertEqual(self.judged('かんい', "kan'i", 'typed')[0], 'unknown')

    def test_another_word_in_the_place_of_a_right_one(self):
        self.known.accepted['はこをみる', '箱を見る'] = 'x'
        self.expect('context_dependent', 'other-word-in-place', ('はこをみる', '函を観る'))
        self.assertEqual(self.judged('はこをみる', '函を観る')[2]['instead'], [['箱', '函'], ['見る', '観る']])

    def test_what_was_said_before_comes_first(self):
        self.known.accepted['はこ', '運'] = 'fixture'
        self.known.variants['かーてん', 'カー点'] = 'variant'
        self.known.held['でーた', 'デー多'] = 'held'
        self.known.lists['ふぃるたー', 'filter'] = 'loanword'
        self.known.exclusions.append(('でーた', 'デー他', 'contains', 'rule'))
        self.expect('valid', 'accepted', ('はこ', '運'))
        self.expect('unknown', 'held', ('でーた', 'デー多'))
        self.expect('valid', 'listed', ('ふぃるたー', 'filter'))
        self.expect('invalid', 'excluded', ('でーた', 'デー他'), ('でーたをみる', 'デー他を見る'))

    def test_contradictions_go_to_people(self):
        self.known.accepted['でーた', 'デー他'] = 'fixture'
        self.known.variants['さーばー', 'サー馬ー'] = 'variant'
        self.known.exclusions.append(('でーた', 'デー他', 'contains', 'rule'))
        self.expect('unknown', 'conflict', ('でーた', 'デー他'), ('さーばー', 'サー馬ー'))

    def test_the_cheapest_cover_is_found(self):
        pieces = self.lexicon.align('さーばーをだす', 'サーバーを出す')
        self.assertEqual([(piece.surface, piece.start, piece.known) for piece in pieces], [('サーバー', 0, True), ('を', 4, True), ('出す', 5, True)])
        self.assertIsNone(self.lexicon.align('でーた', '庭'))


class StoreTests(unittest.TestCase):
    def setUp(self):
        self.store, self.lexicon = Store.in_memory(), Lexicon.of(WORDS)
        self.addCleanup(self.store.close)
        self.addCleanup(self.lexicon.close)
        source, _ = self.store.add_source('made up', '0' * 64, kind='synthetic', license='MIT', origin='test', publishable=True)
        self.store.add_inputs(source, [{'id': name, 'reading': reading, 'category': 'c', 'family': name, 'split': split} for name, reading, split in
                                       (('i1', 'でーた', 'train'), ('i2', 'さーばー', 'development'), ('i3', 'かーてん', 'holdout'))])
        self.store.add_record(source, 'i3', 0, kind='accepted', category='c', reading='かーてん', surface='カーテン', original='{}')
        self.source = source
        self.run = 'r'
        self.collect('r', {'i1': ('でーた', ['データ', 'デー多']), 'i2': ('さーばー', ['サーバー', 'サー馬ー', 'さーばー']), 'i3': ('かーてん', ['カーテン', 'カー点'])})

    def collect(self, run, answers):
        self.store.start_run(run, PRINTS)
        for identity, (reading, surfaces) in answers.items():
            self.store.add_retrieval(run, identity, 'presented', 'conversion', 30, candidates=[{'reading': reading, 'surface': surface, 'origin': 'search'} for surface in surfaces])

    def classify(self, run='r'):
        return classify.classify(self.store, run, self.lexicon, 'lexicon')

    def labels(self):
        return {(row['key_reading'], row['key_surface']): row['label'] for row in self.store.db.execute('SELECT * FROM current_proposals')}

    def test_again_gives_the_same(self):
        first = self.classify()
        rows = [tuple(row) for row in self.store.db.execute('SELECT * FROM proposals ORDER BY id')]
        self.assertEqual((first['added'], first['held_out']), (5, 2))
        self.assertEqual({name: self.classify()[name] for name in ('added', 'known')}, {'added': 0, 'known': 5})
        self.assertEqual([tuple(row) for row in self.store.db.execute('SELECT * FROM proposals ORDER BY id')], rows)
        self.assertEqual([item for item in problems(self.store) if item.severity == 'error'], [])

    def test_what_is_held_out_is_neither_labelled_nor_used(self):
        self.classify()
        self.assertFalse([key for key in self.labels() if key[0] == 'かーてん'])
        self.assertNotIn(('かーてん', 'カーテン'), Known.load(self.store, classify.held_out(self.store)).accepted)

    def test_letters_after_a_held_out_reading_are_held_out_too(self):
        self.store.add_inputs(self.source, [{'id': 'i4', 'reading': 'かーて', 'unfinished': 'n', 'category': 'c', 'family': 'i3', 'split': 'holdout'},
                                            {'id': 'i5', 'reading': 'か', 'unfinished': 'tt', 'category': 'c', 'family': 'i3', 'split': 'holdout'}])
        self.collect('t', {'i4': ('かーてn', ['カーテn']), 'i5': ('かっt', ['カッt'])})
        self.assertEqual((self.classify('t')['held_out'], self.labels(), classify.queue(self.store, 't')), (2, {}, []))
        self.assertEqual([item for item in problems(self.store) if item.severity == 'error'], [])
        self.store.add_retrieval('t', 'i4', 'ranked', 'conversion', 30, candidates=[{'reading': 'べつ', 'surface': '別', 'origin': 'search'}])
        self.assertEqual([item.code for item in problems(self.store) if item.severity == 'error'], ['reading'])

    def test_decisions_of_people_stay(self):
        self.store.add_review('1', 'でーた', 'デー多', 'approved', 'context_dependent', reviewer='someone', reason='a day')
        result = self.classify()
        self.assertEqual((result['reviewed'], self.store.approved('でーた', 'デー多')), (1, 'context_dependent'))
        self.assertNotIn(('でーた', 'デー多'), self.labels())
        self.assertNotIn('デー多', [row['surface'] for row in classify.queue(self.store, 'r')])

    def test_it_only_proposes(self):
        before = self.store.counts()
        excluded = (ROOT / 'Data/default-candidate-exclusions.tsv').read_bytes()
        self.classify()
        self.assertEqual({name: count for name, count in self.store.counts().items() if before[name] != count}, {'proposals': 5})
        self.assertEqual((ROOT / 'Data/default-candidate-exclusions.tsv').read_bytes(), excluded)

    def test_new_facts_add_a_proposal_and_keep_the_old_one(self):
        self.classify()
        source, _ = self.store.add_source('more', '1' * 64, kind='synthetic', license='MIT', origin='test', publishable=True)
        self.store.add_record(source, 'x', 0, kind='accepted', category='c', reading='でーた', surface='デー多', original='{}')
        self.classify()
        rows = [tuple(row) for row in self.store.db.execute("SELECT label,reason FROM proposals WHERE key_surface='デー多' ORDER BY rowid")]
        self.assertEqual(rows, [('invalid', 'split-loanword'), ('unknown', 'conflict')])
        self.assertEqual(self.labels()['でーた', 'デー多'], 'unknown')
        self.assertEqual(classify.queue(self.store, 'r')[0]['reason'], 'conflict')

    def test_the_order_to_look_at_them(self):
        self.collect('s', {'i1': ('でーた', ['データ'] * 0 + ['データ', 'デー多']), 'i2': ('さーばー', ['サー馬ー'])})
        self.classify('s')
        rows = classify.queue(self.store, 's')
        self.assertEqual([row['surface'] for row in rows], ['サー馬ー', 'デー多', 'データ'])
        self.assertEqual([row['surface'] for row in classify.queue(self.store, 's', label='valid')], ['データ'])
        self.assertEqual(json.loads(rows[1]['evidence'])['word'], 'データ')


class RealDictionaryTests(unittest.TestCase):
    """The engine's own dictionary, where it is built."""
    @classmethod
    def setUpClass(cls):
        try:
            cls.lexicon = Lexicon.open(configured())
        except QualityError:
            raise unittest.SkipTest('the engine is not built')
        cls.addClassCleanup(cls.lexicon.close)
        cls.store = Store.in_memory()
        cls.addClassCleanup(cls.store.close)
        import_repository(cls.store)
        cls.known = Known.load(cls.store)

    def test_nothing_known_to_be_right_is_refused(self):
        rules = Rules(self.lexicon, Known())
        right = [*self.known.accepted, *self.known.variants, *(key for key, name in self.known.lists.items() if name != 'emoji')]
        self.assertGreater(len(right), 10_000)
        self.assertEqual([(key, verdict) for key in right if (verdict := rules.judge(*key))[0] in NEGATIVE], [])

    def test_most_of_what_was_excluded_by_hand_is_found(self):
        rules = Rules(self.lexicon, Known())
        excluded = [rule for rule in self.known.exclusions if rule[2] == 'exact']
        found = [rule for rule in excluded if rules.judge(*rule[:2])[0] in NEGATIVE]
        self.assertGreater(len(found) / len(excluded), 0.9)


if __name__ == '__main__':
    unittest.main()
