import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SOURCE = Path(__file__).resolve().parents[2] / 'Packages/CorpusIME/Python/benchmark.py'
SPEC = importlib.util.spec_from_file_location('corpus_benchmark', SOURCE)
benchmark = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(benchmark)


def row(candidates, accepted=('正',), search='same'):
    return {'id': 'a', 'reading': 'せい', 'accepted': list(accepted), 'candidates': candidates, 'search_sha256': search}


class BenchmarkParityTests(unittest.TestCase):
    def test_exact_mode_detects_feature_changes_with_identical_candidates(self):
        suites = {'q': benchmark.compare_rows([row(['正'])], [row(['正'], search='other')])}
        self.assertTrue(benchmark.parity_failures(suites, exact=True))
        self.assertFalse(benchmark.parity_failures(suites, exact=False))

    def test_top10_loss_fails_and_top100_loss_needs_an_explicit_allowance(self):
        fillers = [str(i) for i in range(20)]
        lost_top10 = {'q': benchmark.compare_rows([row(['x', '正'])], [row(['x', *fillers, '正'])])}
        self.assertTrue(benchmark.parity_failures(lost_top10, exact=False, top100_drop=9))
        lost_top100 = {'q': benchmark.compare_rows([row(['x', *fillers, '正'])], [row(['x', *fillers])])}
        self.assertEqual(lost_top100['q']['losses_top100'], ['a'])
        self.assertTrue(benchmark.parity_failures(lost_top100, exact=False))
        self.assertFalse(benchmark.parity_failures(lost_top100, exact=False, top100_drop=1))

    def test_first_candidate_changes_are_reported(self):
        result = benchmark.compare_rows([row(['正', '生'])], [row(['生', '正'])])
        self.assertEqual(result['changed_top1'], [{'id': 'a', 'before': '正', 'after': '生'}])
        self.assertTrue(benchmark.parity_failures({'q': result}, exact=False))

    def test_different_requests_are_rejected(self):
        with self.assertRaisesRegex(ValueError, 'different requests'):
            benchmark.compare_rows([row(['正'])], [row(['正'], accepted=('生',))])

    def test_keystrokes_are_ordered_prefixes(self):
        self.assertEqual(benchmark.keystroke_prefixes(['あい', 'う', 'えお', 'か'], 2),
                         [('あい', 1), ('あい', 2), ('えお', 1), ('えお', 2)])

    def test_shards_cover_every_item_once(self):
        items = list(range(11))
        self.assertEqual(sorted(sum([benchmark.shard(items, f'{i}/3') for i in range(3)], [])), items)
        with self.assertRaises(ValueError):
            benchmark.shard(items, '3/3')

    def test_different_shard_counts_load_in_the_same_order(self):
        rows = [{**row(['正']), 'id': str(i), 'ms': {'total': 1.0}} for i in range(5)]
        with tempfile.TemporaryDirectory() as directory:
            def save(count):
                paths = []
                for i in range(count):
                    path = Path(directory) / f'{count}-{i}.json'
                    path.write_text(json.dumps({'worker_sha256': 'w', 'configuration_sha256': 'c', 'corpora_sha256': {},
                                                'suites': {'q': {'rows': benchmark.shard(rows, f'{i}/{count}')}}}))
                    paths.append(path)
                return benchmark.load_profiles(paths)['suites']['q']['rows']
            self.assertEqual(save(2), save(3))


if __name__ == '__main__':
    unittest.main()
