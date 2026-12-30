import importlib.util
from pathlib import Path
import sys
import unittest

try:
    import mlx.core  # noqa: F401  worker.py imports the scorer.
except ImportError:
    mlx = None

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Packages/CorpusIME/Python'))


def load_stages():
    # By its file: the folder of the tool has modules of the same names as the engine's.
    spec = importlib.util.spec_from_file_location('diagnosis_stages', ROOT / 'Tools/IMEQuality/ime_quality/stages.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class Scorer:
    """A neural cost that likes the second spelling, so that it moves up."""

    def scores(self, texts, check=lambda: None):
        return [0.0 if text == '感じを書く' else 10.0 for text in texts]


class Doubts:
    """A validity check that doubts the first after the first."""

    def reorder(self, result, reading):
        return [result[0], *result[2:3], result[1], *result[3:]]


def alternative(surface, lexical):
    return {'surface': surface, 'features': [lexical, 0, 0, 0, 0, 1, 0, 0, 0], 'score': lexical, 'phrases': []}


@unittest.skipIf(mlx is None, 'needs mlx, as in build/data/wiki-tools')
class StageTests(unittest.TestCase):
    def stages(self, explanation):
        stages = load_stages()
        import worker
        found = object.__new__(stages.Stages)
        found.worker, found.scorer, found.orthography, found.tagger = worker, Scorer(), None, None
        found.doubts = Doubts()
        found.short = found.long = [1, 0, 0, 0, 0, 0, 0, 0, 0, 1]
        found.config = {'short_length': 8, 'neural_limit': None, 'orthography_temperature': 1}
        payload = {'alternatives': [alternative('漢字を書く', 1), alternative('感じを書く', 2), alternative('幹事を書く', 3)],
                   'surfaces': [], 'explanation': explanation, 'everydaySpelling': None}
        found.ask = lambda request: payload if request.get('explain') else self.fail('asked again')
        return found

    def test_each_step_of_the_worker_is_told_apart(self):
        explanation = {'reference': {'reached': True, 'features': [2, 0, 0, 0, 0, 1, 0, 0, 0], 'path': []}}
        found = self.stages(explanation).run('かんじをかく', '感じを書く', 1000)
        lists = found['stages']
        self.assertEqual(lists['search'][:2], ['漢字を書く', '感じを書く'])
        self.assertEqual(lists['features'][:2], ['漢字を書く', '感じを書く'])
        # The neural cost puts it first; the validity check cannot move the first.
        self.assertEqual(lists['neural'][0], '感じを書く')
        self.assertEqual(lists['validity'][0], '感じを書く')
        self.assertEqual(lists['validity'][1:3], ['幹事を書く', '漢字を書く'])
        self.assertEqual(lists['worker'], lists['validity'])
        ranker = found['ranker']['感じを書く']
        self.assertEqual((ranker['score'], ranker['neural'], ranker['contributions']['lexical']), (2.0, 0.0, 2.0))
        self.assertEqual(found['origins']['感じを書く'], 'search')

    def test_what_the_search_did_not_keep_is_still_costed(self):
        explanation = {'reference': {'reached': True, 'features': [5, 0, 0, 0, 0, 1, 0, 0, 0], 'path': []}}
        found = self.stages(explanation).run('かんじをかく', '感じを描く', 1000)
        self.assertTrue(found['ranker']['感じを描く']['notFound'])
        self.assertEqual(found['ranker']['感じを描く']['score'], 15.0)


if __name__ == '__main__':
    unittest.main()
