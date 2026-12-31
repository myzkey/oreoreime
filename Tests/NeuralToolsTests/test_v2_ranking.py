import json
from pathlib import Path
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
    import v2_ranking  # noqa: E402
    import validity  # noqa: E402
NEEDS = unittest.skipIf(np is None, 'needs numpy, as in build/data/wiki-tools')


def model_file(folder, weights=None, validity_linear=None, **settings):
    size = len(v2_ranking.NAMES)
    value = {'format': v2_ranking.FORMAT, 'names': list(v2_ranking.NAMES), 'typed': list(v2_ranking.TYPED),
             'mean': [0.0] * size, 'scale': [1.0] * size, 'kind': 'linear', 'shared': None,
             'preference': {'linear': weights or [0.0] * size},
             'validity': {'linear': validity_linear or [0.0] * size, 'bias': 0.0, 'calibration': {'scale': 1.0, 'shift': 0.0}},
             'settings': {'pool': 3, 'window': 20, 'threshold': 0.9, 'automatic_threshold': 0.85, 'context': True, **settings}}
    path = Path(folder) / 'model.json'
    path.write_text(json.dumps(value))
    return path


def alternative(surface, lexical, typed=None):
    return {'surface': surface, 'features': [lexical, 0, 0, 0, 0, 0, 0, 0, 0], 'typed': typed or [0.0] * len(v2_ranking.TYPED)}


class Scorer:
    """Costs that the left context lowers for one spelling."""

    def __init__(self, liked):
        self.liked, self.asked = liked, []

    def scores(self, texts, check=lambda: None):
        self.asked.append(list(texts))
        return [0.0 if self.liked in text else 1.0 for text in texts]


def stage(path, scorer=None, budget=1000):
    found = v2_ranking.Stage.__new__(v2_ranking.Stage)
    found.model, found.budget = v2_ranking.Model(path), budget
    extractor = v2_ranking.Extractor.__new__(v2_ranking.Extractor)
    extractor.tagger = extractor.words = None
    extractor.scorer = scorer
    found.extractor = extractor
    return found


@NEEDS
class StageTests(unittest.TestCase):
    def setUp(self):
        self.describe = validity.describe
        validity.describe = lambda tagger, words, reading, surface: {name: float(len(surface)) for name in v2_ranking.MORPH}
        self.folder = tempfile.TemporaryDirectory()

    def tearDown(self):
        validity.describe = self.describe
        self.folder.cleanup()

    def names(self, *wanted):
        return [1.0 if name in wanted else 0.0 for name in v2_ranking.NAMES]

    def order(self, totals, alternatives):
        return [alternatives[i]['surface'] for i in sorted(range(len(totals)), key=lambda i: (totals[i], alternatives[i]['surface']))]

    def test_without_a_correction_the_present_order_stays(self):
        alternatives = [alternative(s, c) for s, c in [('雨', 1), ('飴', 2), ('あめ', 3), ('アメ', 4), ('天', 5)]]
        totals, judge = stage(model_file(self.folder.name)).run(alternatives, [0.0] * 5, [1] * 10, 'あめ')
        self.assertEqual(self.order(totals, alternatives), ['雨', '飴', 'あめ', 'アメ', '天'])
        self.assertEqual(set(judge(['雨', '飴', '天'])), {'飴', '天'})

    def test_preference_moves_only_the_pool_and_the_rest_follows_it(self):
        # Kana pieces are preferred here: only the pool of three may move.
        typed = lambda pieces: [0.0, 0.0, pieces, *[0.0] * 8]  # noqa: E731
        alternatives = [alternative('雨', 1), alternative('飴', 2), alternative('あめ', 3, typed(2)), alternative('a', 4, typed(9)), alternative('b', 5)]
        path = model_file(self.folder.name, weights=[-10.0 if n == 'kanaPieces' else 0.0 for n in v2_ranking.NAMES])
        totals, _ = stage(path).run(alternatives, [0.0] * 5, [1] * 10, 'あめ')
        self.assertEqual(self.order(totals, alternatives), ['あめ', '雨', '飴', 'a', 'b'])

    def test_the_left_context_is_used_only_when_given(self):
        alternatives = [alternative('記者', 1), alternative('汽車', 1.5), alternative('きしゃ', 9)]
        path = model_file(self.folder.name, weights=self.names('d_context'))
        scorer = Scorer('汽車')
        found = stage(path, scorer)
        totals, _ = found.run(alternatives, [1.0] * 3, [1] * 10, 'きしゃ')
        self.assertEqual(self.order(totals, alternatives)[0], '記者')
        self.assertEqual(scorer.asked, [])
        totals, _ = found.run(alternatives, [1.0] * 3, [1] * 10, 'きしゃ', context='えきに')
        self.assertEqual(self.order(totals, alternatives)[0], '汽車')
        self.assertEqual(scorer.asked[0][-1], 'えきに')

    def test_validity_is_a_separate_output(self):
        alternatives = [alternative('美術館', 1), alternative('美術観', 2), alternative('びじゅつかん', 3)]
        path = model_file(self.folder.name, validity_linear=self.names('d_lexical'))
        _, judge = stage(path).run(alternatives, [0.0] * 3, [1] * 10, 'びじゅつかん')
        doubts = judge(['美術館', '美術観', 'びじゅつかん'])
        # The first and the reading are never judged; the order of preference is not changed by it.
        self.assertEqual(list(doubts), ['美術観'])
        self.assertAlmostEqual(doubts['美術観'], 1 / (1 + np.exp(-1)))
        rules = v2_ranking.Doubts(v2_ranking.Model(path))
        self.assertEqual(rules.doubted(['美術館', '美術観'], {'美術観': 0.86, '美術館': 1.0}), [1])
        self.assertEqual(rules.reorder(['美術館', '美術観', 'x', 'y'], {'美術観': 0.95}), ['美術館', 'x', 'y', '美術観'])

    def test_each_output_can_be_left_out(self):
        alternatives = [alternative(s, c) for s, c in [('雨', 1), ('飴', 2), ('天', 3)]]
        path = model_file(self.folder.name, weights=self.names('d_lexical'), validity=False)
        totals, judge = stage(path).run(alternatives, [0.0] * 3, [1] * 10, 'あめ')
        self.assertIsNone(judge)
        path = model_file(self.folder.name, weights=[-5.0 if n == 'd_lexical' else 0.0 for n in v2_ranking.NAMES], preference=False)
        totals, judge = stage(path).run(alternatives, [0.0] * 3, [1] * 10, 'あめ')
        self.assertEqual(self.order(totals, alternatives), ['雨', '飴', '天'])
        self.assertIsNotNone(judge)

    def test_the_correction_can_be_weakened_by_length_scale_and_cap(self):
        alternatives = [alternative('雨', 1), alternative('飴', 2), alternative('天', 3)]
        weights = [-5.0 if n == 'd_lexical' else 0.0 for n in v2_ranking.NAMES]
        # 飴 gets -5 against 雨 and 天 -10: the order turns round.
        totals, _ = stage(model_file(self.folder.name, weights=weights)).run(alternatives, [0.0] * 3, [1] * 10, 'あめ')
        self.assertEqual(self.order(totals, alternatives), ['天', '飴', '雨'])
        self.assertEqual(totals[0], 1)
        # Too short for the correction: the present order.
        found = stage(model_file(self.folder.name, weights=weights, preference_min_length=3))
        self.assertEqual(self.order(found.run(alternatives, [0.0] * 3, [1] * 10, 'あめ')[0], alternatives), ['雨', '飴', '天'])
        model = found.model
        self.assertEqual([model.strength('あ' * n) for n in (2, 3, 9)], [0.0, 1.0, 1.0])
        model = v2_ranking.Model(model_file(self.folder.name, weights=weights, preference_min_length=2, preference_ramp=8))
        self.assertEqual([model.strength('あ' * n) for n in (1, 2, 6, 10, 20)], [0.0, 1 / 9, 5 / 9, 1.0, 1.0])
        # A tenth of it: 雨 stays first.
        totals, _ = stage(model_file(self.folder.name, weights=weights, preference_scale=0.1)).run(alternatives, [0.0] * 3, [1] * 10, 'あめ')
        self.assertEqual(self.order(totals, alternatives), ['雨', '飴', '天'])
        # At most 1.5 from the first: 飴, 1 behind, passes 雨; 天, 2 behind, does not.
        totals, _ = stage(model_file(self.folder.name, weights=weights, preference_cap=1.5)).run(alternatives, [0.0] * 3, [1] * 10, 'あめ')
        self.assertEqual(totals, [1, 0.5, 1.5])
        self.assertEqual(self.order(totals, alternatives), ['飴', '雨', '天'])

    def test_running_out_of_time_or_being_given_up_stops_the_stage(self):
        alternatives = [alternative(s, c) for s, c in [('雨', 1), ('飴', 2), ('天', 3)]]
        path = model_file(self.folder.name)
        with self.assertRaises(v2_ranking.Timeout):
            stage(path, budget=1).run(alternatives, [0.0] * 3, [1] * 10, 'あめ', check=lambda: __import__('time').sleep(0.002))

        class GivenUp(Exception):
            pass

        def check():
            raise GivenUp
        with self.assertRaises(GivenUp):
            stage(path).run(alternatives, [0.0] * 3, [1] * 10, 'あめ', check=check)

    def test_cache_keys_name_the_model_the_mode_and_the_context_used(self):
        found = stage(model_file(self.folder.name))
        key = found.key('あめ', 'automatic', None)
        self.assertNotEqual(key, found.key('あめ', 'manual', None))
        self.assertNotEqual(key, found.key('あめ', 'automatic', 'そらから'))
        self.assertIn(found.model.id, key)
        other = stage(model_file(self.folder.name, context=False))
        self.assertNotEqual(other.model.id, found.model.id)
        # A model without context ignores it, and so does its key.
        self.assertEqual(other.key('あめ', 'automatic', 'そらから'), other.key('あめ', 'automatic', None))

    def test_models_are_checked(self):
        path = model_file(self.folder.name)
        value = json.loads(path.read_text())
        for change in [{'format': 'x'}, {'names': value['names'][:-1]}, {'mean': [float('nan')] * len(v2_ranking.NAMES)},
                       {'scale': [0.0] * len(v2_ranking.NAMES)}, {'settings': {**value['settings'], 'pool': 1}},
                       {'settings': {**value['settings'], 'automatic_threshold': 0.95}},
                       {'settings': {**value['settings'], 'preference_min_length': -1}}, {'settings': {**value['settings'], 'preference_ramp': 1.5}},
                       {'settings': {**value['settings'], 'preference_scale': 0}}, {'settings': {**value['settings'], 'preference_cap': -1}}]:
            path.write_text(json.dumps({**value, **change}))
            with self.assertRaises(ValueError, msg=change):
                v2_ranking.Model(path)


@NEEDS
class ContextTests(unittest.TestCase):
    def test_protected_and_private_input_has_no_context(self):
        self.assertIsNone(v2_ranking.usable_context('きのうは', protected=True))
        self.assertIsNone(v2_ranking.usable_context('きのうは', private=True))
        self.assertEqual(v2_ranking.usable_context('きのうは'), 'きのうは')

    def test_only_the_current_line_near_the_caret(self):
        self.assertEqual(v2_ranking.usable_context('まえ\nいまの'), 'いまの')
        self.assertIsNone(v2_ranking.usable_context('まえ\n  '))
        self.assertIsNone(v2_ranking.usable_context(None))
        long = 'あ' * 100 + 'おわり'
        self.assertEqual(len(v2_ranking.usable_context(long)), v2_ranking.LONGEST_CONTEXT)
        self.assertTrue(v2_ranking.usable_context(long).endswith('おわり'))


@NEEDS
class WorkerTests(unittest.TestCase):
    def test_totals_given_by_the_stage_stand_for_the_weighted_sum(self):
        import worker
        alternatives = [alternative('雨', 1), alternative('飴', 2)]
        self.assertEqual(worker.ranked(alternatives, [0, 0], [1] * 10, 'あめ')[:2], ['雨', '飴'])
        self.assertEqual(worker.ranked(alternatives, [0, 0], [1] * 10, 'あめ', totals=[5, 1])[:2], ['飴', '雨'])

    def lists(self, seed):
        """One made-up answer of the search, arranged without the stage and with
        a preference for some of the best 32: spellings share lemmas, and there may be symbols and emoji."""
        import random
        import worker
        rng = random.Random(seed)
        size = rng.choice([5, 29, 31, 40, 120, 200])
        texts = [f'{chr(0x4e00 + i % 11)}{chr(0x5000 + i)}' for i in range(size)]
        reading = 'あいうえ'
        if rng.random() < 0.5:
            texts[rng.randrange(size)] = reading
        alternatives = [alternative(s, rng.uniform(0, 40)) for s in texts]
        payload = {'alternatives': alternatives}
        if rng.random() < 0.4:
            payload |= {'symbolCandidates': [chr(0x2190 + i) for i in range(rng.randrange(1, 40))], 'symbolWordPriority': rng.choice([0, 1, 3])}
        if rng.random() < 0.4:
            payload['emojiCandidates'] = [[place, chr(0x1f600 + place)] for place in (1, 4)]

        class Orthography:
            def key(self, surface):
                return (('noun', surface[0]),)
        config = {'orthography_temperature': 0.5, 'consensus': {'strength': 4, 'temperature': 2, 'metric': 'lemma', 'same_pos': True}}
        given = payload, [0.0] * size, [1] * 10, reading, config, Orthography()
        weights = [rng.uniform(-3, 3) if n in ('d_lexical', 'logrank', 'm_len') else 0.0 for n in v2_ranking.NAMES]
        with tempfile.TemporaryDirectory() as folder:
            found = stage(model_file(folder, weights=weights, validity_linear=[rng.uniform(-1, 1)] * len(v2_ranking.NAMES), pool=32, preference_cap=8))
            describe, validity.describe = validity.describe, lambda *_: {name: 1.0 for name in v2_ranking.MORPH}
            try:
                totals, judge = found.run(alternatives, [0.0] * size, [1] * 10, reading)
                preferred = worker.arranged(*given, None, totals, judge, v2_ranking.Doubts(found.model))[0]
            finally:
                validity.describe = describe
        return preferred, worker.arranged(*given)[0]

    def test_ranking_alone_changes_the_order_and_never_which_candidates_there_are(self):
        moved = lost = 0
        for seed in range(300):
            preferred, present = self.lists(seed)
            kept = v2_ranking.keep(preferred, present)
            self.assertEqual(len(kept), len(set(kept)))
            # At every number of candidates the app asks for.
            for limit in (v2_ranking.SHOWN, 45, 60, 100):
                self.assertEqual(set(kept[:limit]), set(present[:limit]), (seed, limit))
            moved += kept != present
            lost += set(preferred[:v2_ranking.SHOWN]) != set(present[:v2_ranking.SHOWN])
        # The lists are of the kind that needs it: the order changes, and without keep candidates are lost.
        self.assertGreater(moved, 100)
        self.assertGreater(lost, 30)

    def test_the_order_of_the_stage_stays_among_what_is_shown(self):
        self.assertEqual(v2_ranking.keep(['c', 'x', 'a', 'b'], ['a', 'b', 'c', 'd', 'x'], shown=3), ['c', 'a', 'b', 'd', 'x'])
        # One that the later steps cut away is still there.
        self.assertEqual(v2_ranking.keep(['b', 'x'], ['a', 'b', 'x'], shown=2), ['b', 'a', 'x'])

    def test_what_is_shown_is_what_the_app_asks_for_first(self):
        import re
        source = (ROOT / 'Packages/IMECore/Sources/Application/Conversion.swift').read_text()
        self.assertEqual([int(n) for n in re.search(r'for limit in \[([\d, ]+)\]', source)[1].split(',')][0], v2_ranking.SHOWN)


if __name__ == '__main__':
    unittest.main()
