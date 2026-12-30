from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import explain  # noqa: E402
from ime_quality.errors import RefusedData  # noqa: E402


def seen(mode, stage, *surfaces):
    return {'mode': mode, 'stage': stage, 'candidates': [{'surface': surface} for surface in surfaces]}


MADE = {'made': True, 'madeWithEveryHomophone': True, 'homophones': None, 'searched': True, 'rank': 3,
        'pieces': [{'reading': 'そしき', 'surface': '祖式', 'dictionary': True, 'homophone': 3, 'lexical': 20.0}]}


class PlaceTests(unittest.TestCase):
    def where(self, made, *observations):
        return {mode: item['place'] for mode, item in explain.place(made, list(observations), '祖式').items()}

    def test_each_place_where_it_is_lost(self):
        decoder = seen('diagnostic', 'decoder', '組織', '祖式')
        self.assertEqual(self.where(MADE, decoder, seen('conversion', 'ranked', '組織', '祖式'), seen('conversion', 'presented', '組織', '祖式')), {'conversion': 'shown'})
        self.assertEqual(self.where(MADE, decoder, seen('conversion', 'ranked', '組織', '祖式'), seen('conversion', 'presented', '組織')), {'conversion': 'app'})
        self.assertEqual(self.where(MADE, decoder, seen('conversion', 'ranked', '組織'), seen('conversion', 'presented', '組織')), {'conversion': 'ranking'})
        lost = {**MADE, 'rank': None}
        self.assertEqual(self.where(lost, seen('diagnostic', 'decoder', '組織'), seen('conversion', 'presented', '組織')), {'conversion': 'search'})
        self.assertEqual(self.where({**lost, 'made': False, 'madeWithEveryHomophone': False, 'pieces': None}, seen('conversion', 'presented', '組織')), {'conversion': 'not-made'})
        self.assertEqual(self.where({**lost, 'searched': False}, seen('conversion', 'presented', '組織')), {'conversion': 'not-searched'})

    def test_what_is_shown_counts_whatever_the_search_says(self):
        # Shown though the search did not have it: added by the app, as dates are.
        made = {**MADE, 'made': False, 'madeWithEveryHomophone': False, 'rank': None}
        found = explain.place(made, [seen('suggestion', 'presented', '組織', '祖式')], '祖式')
        self.assertEqual(found, {'suggestion': {'place': 'shown', 'rank': 2, 'ranked': None, 'searched': None, 'of': 2}})

    def test_failed_stages_are_not_taken_for_absence(self):
        failed = {**seen('conversion', 'presented'), 'error': 'timeout'}
        self.assertEqual(explain.place(MADE, [failed], '祖式'), {})

    def test_the_description_says_how_it_is_made(self):
        found = {'reading': 'そしき', 'surface': '祖式', 'made': MADE, 'modes': explain.place(MADE, [seen('conversion', 'presented', '組織', '祖式')], '祖式')}
        text = explain.describe(found)
        self.assertIn('祖式 (そしき, 3.)', text)
        self.assertIn('conversion 2. of 2', text)
        more = {**MADE, 'made': False, 'homophones': 30}
        self.assertIn('only with more than 30 homophones', explain.describe({**found, 'made': more}))

    def test_nothing_to_explain_is_refused(self):
        for reading, surface in (('', '祖式'), ('そしき', ' '), ('そしき', '祖' * 513)):
            with self.assertRaises(RefusedData):
                explain.explain(reading, surface, engine=Path('/nonexistent'))


if __name__ == '__main__':
    unittest.main()
