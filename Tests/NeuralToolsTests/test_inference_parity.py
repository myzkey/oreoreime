"""The Rust character model (`src/inference`) against `Python/scorer.py` (MLX).

The tolerance is stated before measuring, in docs/rust-inference.md: for each
text |rust - mlx| <= 1e-3 + 1e-4 * |mlx|, and two texts whose MLX costs differ
by more than twice their tolerances keep their order.

The fixture is a tiny made-up model with random weights, so that it can be
committed: `python3 Tests/NeuralToolsTests/test_inference_parity.py --write`
makes it anew (with MLX on the CPU). Set OREOREIME_PARITY_MODEL to a trained
model directory to compare on it too, with made-up texts only.
"""
import hashlib
import json
import os
from pathlib import Path
import random
import subprocess
import sys
import unittest

try:
    import mlx.core as mx
except ImportError:
    mx = None

ROOT = Path(__file__).resolve().parents[2]
FIXTURE = ROOT / 'Tests/Fixtures/inference'
CONFIG = dict(vocabulary=40, width=16, layers=2, heads=2, hidden=24)
# 'あ' twice (the last wins), and an entry of two characters that never matches.
CHARACTERS = [None] * 4 + list('あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむ') + ['あ', 'xy', '。']


def tolerance(reference):
    return 1e-3 + 1e-4 * abs(reference)


def texts():
    """Made-up texts: empty, unseen characters, chunk edges, duplicates."""
    rng = random.Random(84)
    known = [c for c in CHARACTERS if c and len(c) == 1]
    found = ['', 'あ', 'xy', '☃', '𠮷', 'あいう', 'あいう', 'か' * 127, 'き' * 128, 'くけこ' * 90]
    found += [''.join(rng.choice(known + ['☃']) for _ in range(rng.randint(1, 40))) for _ in range(40)]
    return found


def scorer_module():
    sys.path.insert(0, str(ROOT / 'Packages/CorpusIME/Python'))
    import scorer
    return scorer


def write():
    """The fixture model and what MLX scores for it."""
    sys.path.insert(0, str(ROOT / 'Packages/CorpusIME/Python'))
    from model import CharacterTransformer
    mx.set_default_device(mx.cpu)
    mx.random.seed(84)
    directory = FIXTURE / 'tiny'
    directory.mkdir(parents=True, exist_ok=True)
    model = CharacterTransformer(**CONFIG)
    # Larger than the initial weights, so that costs differ clearly between texts.
    model.update(__import__('mlx.utils', fromlist=['tree_map']).tree_map(lambda p: p * 2, model.parameters()))
    model.save_weights(str(directory / 'best.safetensors'))
    (directory / 'config.json').write_text(json.dumps(CONFIG) + '\n')
    (directory / 'characters.json').write_text(json.dumps(CHARACTERS, ensure_ascii=False) + '\n')
    artifacts = {name: {'sha256': hashlib.sha256((directory / name).read_bytes()).hexdigest(),
                        'bytes': (directory / name).stat().st_size}
                 for name in ['best.safetensors', 'characters.json', 'config.json']}
    manifest = {'status': 'complete', 'pretrained_weights_used': False, 'external_engine_assets_used': False,
                'note': 'Random weights for tests; trained on nothing.', 'artifacts': artifacts}
    (directory / 'manifest.json').write_text(json.dumps(manifest, indent=1) + '\n')
    scores = scorer_module().Scorer(directory).scores(texts())
    expected = {'texts': texts(), 'scores': scores, 'reference': f'scorer.py, MLX {mx.__version__}, CPU',
                'tolerance': '1e-3 + 1e-4 * |reference|'}
    (FIXTURE / 'tiny-expected.json').write_text(json.dumps(expected, ensure_ascii=False, indent=1) + '\n')


def binary():
    configured = os.environ.get('OREOREIME_CORPUS_BINARY')
    if configured:
        return Path(configured)
    for build in ['release', 'debug']:
        path = ROOT / 'Packages/CorpusIME/target' / build / 'oreoreime-corpus'
        if path.exists():
            return path
    return None


def rust_scores(model, values):
    result = subprocess.run([str(binary()), 'score-texts', '--model', str(model)],
                            input=json.dumps(values, ensure_ascii=False) + '\n',
                            capture_output=True, text=True, timeout=600)
    if result.returncode:
        raise AssertionError(result.stderr)
    return json.loads(result.stdout)


class ParityMixin:
    def assert_parity(self, got, reference):
        self.assertEqual(len(got), len(reference))
        for one, other in zip(got, reference):
            self.assertLessEqual(abs(one - other), tolerance(other), (one, other))
        for i, a in enumerate(reference):
            for j in range(i + 1, len(reference)):
                b = reference[j]
                if abs(a - b) > 2 * (tolerance(a) + tolerance(b)):
                    self.assertEqual(got[i] < got[j], a < b)


class FixtureTests(unittest.TestCase):
    def test_fixture_is_complete_and_source_only(self):
        manifest = json.loads((FIXTURE / 'tiny/manifest.json').read_text())
        self.assertEqual(manifest['status'], 'complete')
        for name, entry in manifest['artifacts'].items():
            self.assertEqual(hashlib.sha256((FIXTURE / 'tiny' / name).read_bytes()).hexdigest(), entry['sha256'])
        expected = json.loads((FIXTURE / 'tiny-expected.json').read_text())
        self.assertEqual(expected['texts'], texts())


@unittest.skipIf(mx is None, 'MLX is an optional local research dependency')
class MlxReferenceTests(ParityMixin, unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        mx.set_default_device(mx.cpu)

    def test_saved_scores_are_what_mlx_computes(self):
        expected = json.loads((FIXTURE / 'tiny-expected.json').read_text())
        scores = scorer_module().Scorer(FIXTURE / 'tiny').scores(expected['texts'])
        for one, other in zip(scores, expected['scores']):
            self.assertAlmostEqual(one, other, delta=1e-4 * max(1, abs(other)))

    @unittest.skipIf(binary() is None, 'Build oreoreime-corpus first')
    def test_rust_matches_mlx_on_the_fixture_and_shuffled_texts(self):
        values = texts()
        values += [''.join(random.Random(i).sample(v, len(v))) for i, v in enumerate(values)]
        reference = scorer_module().Scorer(FIXTURE / 'tiny').scores(values)
        self.assert_parity(rust_scores(FIXTURE / 'tiny', values), reference)

    @unittest.skipUnless(os.environ.get('OREOREIME_PARITY_MODEL') and binary(), 'No trained model given')
    def test_rust_matches_mlx_on_a_trained_model(self):
        model = Path(os.environ['OREOREIME_PARITY_MODEL'])
        known = [c for c in json.loads((model / 'characters.json').read_text()) if c][:2000]
        rng = random.Random(7)
        values = ['', '☃', '𠮷', 'あ' * 127, 'い' * 128, '東京都' * 90]
        values += [''.join(rng.choice(known + ['☃']) for _ in range(rng.randint(1, 30))) for _ in range(300)]
        reference = scorer_module().Scorer(model).scores(values)
        self.assert_parity(rust_scores(model, values), reference)


if __name__ == '__main__':
    if sys.argv[1:] == ['--write']:
        write()
    else:
        unittest.main()
