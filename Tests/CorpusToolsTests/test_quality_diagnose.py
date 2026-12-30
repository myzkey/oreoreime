from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import diagnose  # noqa: E402
from ime_quality.errors import RefusedData  # noqa: E402

ROWS = [{'id': 'variant-001', 'written': '下さい', 'variant': 'ください', 'guard': 'any', 'basis': 'test', 'status': 'proposed'},
        {'id': 'variant-002', 'written': '分かる', 'variant': 'わかる', 'guard': 'any', 'basis': 'test', 'status': 'approved'}]
NAMES = ('lexical', 'connection', 'spelling', 'characters', 'words', 'tokens', 'kanji', 'unknownKana', 'content', 'neural')


def piece(reading, surface, start, end, origin='dictionary', joins=None):
    return {'reading': reading, 'surface': surface, 'start': start, 'end': end, 'origin': origin, 'pos': None, **({'joins': joins} if joins else {})}


def costs(**values):
    return {name: values.get(name, 0.0) for name in NAMES}


# What the search says of でーた → デー多 (a known fragment), held to it.
FRAGMENT = [piece('でー', 'デー', 0, 2, joins='データ'), piece('た', '多', 2, 3)]
DATA = [piece('でーた', 'データ', 0, 3)]


def search(**changes):
    found = {'made': True, 'madeWithEveryHomophone': True, 'stopped': None, 'readingsOfSurface': [],
             'pool': {'size': 8, 'beforeRules': 104, 'full': False, 'cutoff': 204.0, 'index': None, 'ended': False,
                      'keptByWholeWords': None, 'keptByLoneKatakana': None},
             'reference': {'reached': True, 'score': 106.0, 'path': FRAGMENT, 'contributions': costs(lexical=28)},
             'first': {'reached': True, 'surface': 'データ', 'score': 29.0, 'path': DATA, 'contributions': costs(lexical=4)},
             'limits': {'beam': 512, 'heldBeam': 8192, 'pool': 512, 'nodes': 1000000, 'budgetMilliseconds': 20000}}
    for key, value in changes.items():
        if isinstance(value, dict) and isinstance(found.get(key), dict):
            found[key] = {**found[key], **value}
        else:
            found[key] = value
    return found


def lists(*surfaces, **changed):
    names = ('search', 'features', 'neural', 'orthography', 'consensus', 'validity', 'worker')
    return {name: list(changed.get(name, surfaces)) for name in names}


def case(expect, found_search, staged, shown=None, ranked=None, reading='でーた', **extra):
    app = None if shown is None else {'shown': list(shown), 'origins': {}, 'ranked': ranked}
    return {'reading': reading, 'expect': expect, 'search': found_search, 'stages': staged, 'app': app, **extra}


class ClassifyTests(unittest.TestCase):
    def where(self, found):
        d = diagnose.classify(found, ROWS)
        return d['stage'], d['cause']

    def test_a_normal_control_is_shown_first(self):
        found = case('データ', search(reference={'path': DATA, 'score': 29.0}, pool={'index': 1}), lists('データ', 'でーた'), shown=['データ', 'でーた'])
        self.assertEqual(self.where(found), ('shown', 'none'))
        # An approved way of writing it counts as right.
        found = case('分かる', search(), lists('わかる'), shown=['わかる'], reading='わかる')
        self.assertEqual(self.where(found), ('shown', 'none'))

    def test_a_known_fragment_is_taken_away_by_a_rule_of_the_search(self):
        found = case('デー多', search(pool={'ended': True, 'keptByWholeWords': False, 'keptByLoneKatakana': False}), lists('データ', 'でーた'), shown=['データ'])
        d = diagnose.classify(found, ROWS)
        self.assertEqual((d['stage'], d['cause'], d['rule']), ('search-rule', 'fragment-composition', 'whole borrowed words'))

    def test_what_the_dictionary_cannot_make(self):
        missing = case('出ー多', search(made=False, madeWithEveryHomophone=False, reference=None), lists('データ'), shown=['データ'])
        self.assertEqual(self.where(missing), ('lattice', 'missing-entry'))
        other = case('出ー多', search(made=False, madeWithEveryHomophone=False, reference=None, readingsOfSurface=['でーおお']), lists('データ'), shown=['データ'])
        self.assertEqual(self.where(other), ('lattice', 'reading-mismatch'))
        fewer = case('デー多', search(made=False), lists('データ'), shown=['データ'])
        self.assertEqual(self.where(fewer), ('lattice', 'homophone-limit'))

    def test_the_beam_is_told_from_a_worse_score(self):
        self.assertEqual(self.where(case('デー多', search(), lists('データ'), shown=['データ'])), ('beam', 'beam'))
        worse = case('デー多', search(pool={'full': True, 'cutoff': 90.0}), lists('データ'), shown=['データ'])
        self.assertEqual(self.where(worse), ('search-score', 'score'))
        # What is shown instead is itself made of fragments.
        fragment = case('データ', search(pool={'full': True, 'cutoff': 20.0}, reference={'path': DATA, 'score': 29.0},
                                     first={'surface': 'デー多', 'path': FRAGMENT}), lists('デー多'), shown=['デー多'])
        self.assertEqual(self.where(fragment), ('search-score', 'fragment-composition'))

    def test_limits_are_not_taken_for_a_cause(self):
        stopped = case('デー多', search(stopped='time', pool=None, reference=None, first=None), {}, shown=['データ'])
        self.assertEqual(self.where(stopped), ('unknown', 'limit-reached'))
        held = case('デー多', search(reference={'reached': None, 'limit': 'nodes'}), lists('データ'), shown=['データ'])
        d = diagnose.classify(held, ROWS)
        self.assertEqual((d['stage'], d['cause'], d['limit']), ('unknown', 'limit-reached', 'nodes'))

    def test_the_step_that_moved_it_down_is_named(self):
        moved = case('感じを書く', search(reference={'path': None}, pool={'index': 2}), lists('感じを書く', '漢字を書く', validity=['漢字を書く', '感じを書く'], worker=['漢字を書く', '感じを書く']),
                     shown=['漢字を書く', '感じを書く'], ranked=['漢字を書く', '感じを書く'], reading='かんじをかく')
        d = diagnose.classify(moved, ROWS)
        self.assertEqual((d['stage'], d['against']), ('validity', '漢字を書く'))
        # When the steps do not add up to what the worker answers, the ranking is not split.
        unlike = {**moved, 'app': {**moved['app'], 'ranked': ['感じを書く', '漢字を書く']}}
        d = diagnose.classify(unlike, ROWS)
        self.assertEqual((d['stage'], d['reproduced']), ('ranking', False))
        below = case('感じを書く', search(pool={'index': 2}), lists('漢字を書く', '感じを書く'), shown=['漢字を書く', '感じを書く'], reading='かんじをかく')
        self.assertEqual(self.where(below)[0], 'features')

    def test_the_cause_of_a_score(self):
        wanted = [piece('かんじ', '感じ', 0, 3), piece('を', 'を', 3, 4), piece('かく', '書く', 4, 6)]
        other = [piece('かんじ', '漢字', 0, 3), piece('を', 'を', 3, 4), piece('かく', '書く', 4, 6)]
        kana = [piece('かんじ', 'かんじ', 0, 3), piece('を', 'を', 3, 4), piece('かく', '書く', 4, 6)]
        cut = [piece('かん', '缶', 0, 2), piece('じを', '字を', 2, 4), piece('かく', '書く', 4, 6)]

        def cause(competitor, path):
            found = case('感じを書く', search(reference={'path': wanted, 'contributions': costs(connection=5)}, pool={'index': 2},
                                         first={'surface': competitor, 'path': path, 'contributions': costs()}),
                         lists(competitor, '感じを書く'), shown=[competitor, '感じを書く'], reading='かんじをかく',
                         ranker={'感じを書く': {'contributions': costs(connection=5), 'score': 5}, competitor: {'contributions': costs(), 'score': 0}})
            return diagnose.classify(found, ROWS)['cause']
        self.assertEqual(cause('漢字を書く', other), 'homophone-context')
        self.assertEqual(cause('かんじを書く', kana), 'spelling-variant')
        self.assertEqual(cause('缶字を書く', cut), 'segmentation-connection')

    def test_a_proposed_variant_shown_first_is_a_spelling_variant(self):
        found = case('来て下さい', search(pool={'index': 2}), lists('来てください', '来て下さい'), shown=['来てください', '来て下さい'], reading='きてください')
        self.assertEqual(self.where(found)[1], 'spelling-variant')

    def test_what_the_app_takes_away(self):
        found = case('データ', search(pool={'index': 1}), lists('データ'), shown=['でーた', 'データ'])
        self.assertEqual(self.where(found), ('app', 'display-policy'))


class ShapeTests(unittest.TestCase):
    def test_shapes(self):
        self.assertEqual(diagnose.shape(FRAGMENT), 'fragment')
        self.assertEqual(diagnose.shape([piece('さー', 'サー', 0, 2, joins='サーバー'), piece('ば', '馬', 2, 3), piece('ー', 'ー', 3, 4, 'kana')]), 'fragment')
        # A whole word of katakana next to a kanji is not cut off anything.
        self.assertEqual(diagnose.shape([piece('やぁ', 'ヤァ', 0, 2), piece('わたし', '私', 2, 5), piece('は', 'は', 5, 6), piece('まいく', 'マイク', 6, 9)]), 'dictionary-words')
        self.assertEqual(diagnose.shape(DATA), 'one-word')
        self.assertEqual(diagnose.shape([piece('しg', 'しg', 0, 2, 'as-typed'), piece('を', 'を', 2, 3)]), 'not-dictionary')
        self.assertIsNone(diagnose.shape(None))


class FakeSession:
    """What stages.py and the probe would answer, without either."""

    def __init__(self):
        self.asked = []

    def stages(self, reading, expect, budget):
        self.asked.append((reading, expect, budget))
        if reading == 'こわれ':
            return {'error': 'RuntimeError: the search ended'}
        made = expect == 'データ'
        found = search(reference={'path': DATA, 'score': 29.0}, pool={'index': 1}) if made else search(pool={'ended': True, 'keptByWholeWords': False, 'keptByLoneKatakana': False})
        return {'search': found, 'stages': lists('データ', 'でーた'), 'origins': {'データ': 'search'}, 'limits': {'neural': 128},
                'ranker': {'データ': {'score': 28.0, 'contributions': costs(lexical=4)}, 'デー多': {'score': 98.0, 'contributions': costs(lexical=28)}}}

    def app(self, reading, number):
        return {'shown': ['データ', 'でーた'], 'origins': {'データ': 'search'}, 'ranked': ['データ', 'でーた']}


class DiagnoseTests(unittest.TestCase):
    def test_one_reading_is_described(self):
        found = diagnose.diagnose('でーた', 'デー多', session=FakeSession(), rows=ROWS)
        self.assertEqual((found['diagnosis']['stage'], found['wrong']['surface'], found['wrong']['shape']), ('search-rule', 'データ', 'one-word'))
        text = diagnose.describe(found)
        for part in ('lost at: search-rule', 'cause:   fragment-composition', 'デー (でー, dictionary)', 'first:   データ [search]', 'more for lexical +24.0', 'heldBeam 8192', 'neural 128'):
            self.assertIn(part, text)

    def test_a_set_is_counted_by_cause(self):
        session = FakeSession()
        result = diagnose.batch([('でーた', 'データ'), ('でーた', 'デー多'), ('こわれ', 'x')], session=session, rows=ROWS, budget=5000)
        self.assertEqual((result['count'], result['failed'], result['stages'], result['causes']),
                         (3, 1, {'shown': 1, 'search-rule': 1}, {'none': 1, 'fragment-composition': 1}))
        self.assertEqual(result['wrongShapes'], {'one-word': 1})
        self.assertEqual({budget for _, _, budget in session.asked}, {5000})
        text = diagnose.describe_batch(result)
        self.assertIn('3 readings; 1 failed', text)
        self.assertIn('fragment-composition', text)

    def test_nothing_but_a_made_up_reading_and_a_spelling_is_taken(self):
        for reading, expect, budget in (('', 'データ', 1000), ('でーた', ' ', 1000), ('でーた', 'データ', 50), ('でーた', 'データ', 20001), ('あ' * 257, 'データ', 1000)):
            with self.assertRaises(RefusedData):
                diagnose.diagnose(reading, expect, session=FakeSession(), rows=ROWS, budget=budget)


if __name__ == '__main__':
    unittest.main()
