import copy
import importlib.util
from pathlib import Path
import unittest

path = Path(__file__).resolve().parents[2] / 'Scripts/compare-benchmarks.py'
spec = importlib.util.spec_from_file_location('compare_benchmarks', path)
compare = importlib.util.module_from_spec(spec)
spec.loader.exec_module(compare)


def report(p50=20, p95=30, samples=50, peak=400, failures=0):
    return {'conditions': {'machine': 'm', 'memoryBytes': 1, 'build': 'release', 'engine': 'configured', 'configuration': 'c', 'commit': 'x'},
            'scenarios': [{'id': 'miss', 'milliseconds': {'samples': samples, 'p50': p50, 'p95': p95, 'p99': p95, 'max': p95, 'failures': failures, 'timeouts': 0}}],
            'memory': [{'id': 'long', 'processes': [{'name': 'ranker', 'footprintBytes': peak << 20, 'peakFootprintBytes': peak << 20}]}]}


class CompareTests(unittest.TestCase):
    def test_noise_is_not_a_regression(self):
        self.assertEqual(compare.regressions(report(), report(p50=22, p95=36, peak=420)), [])
        self.assertEqual(compare.regressions(report(p50=0.1, p95=0.2), report(p50=0.4, p95=0.9)), [])

    def test_slower_and_larger_are_found(self):
        self.assertEqual(len(compare.regressions(report(), report(p50=30, p95=50, peak=600))), 4)
        self.assertEqual(compare.regressions(report(samples=5), report(samples=5, p95=90)), [])

    def test_a_missing_scenario_is_found(self):
        after = report()
        after['scenarios'] = []
        self.assertEqual(compare.regressions(report(), after), ['miss: no longer measured'])

    def test_other_conditions_are_not_compared(self):
        after = copy.deepcopy(report())
        after['conditions']['machine'] = 'n'
        self.assertEqual(compare.differences(report(), after), ['machine'])
        after = report()
        after['conditions']['commit'] = 'y'
        self.assertEqual(compare.differences(report(), after), [])

    def test_budgets(self):
        budgets = {'milliseconds': {'miss': {'p95': 40, 'samples': 20}}, 'peakFootprintMegabytes': {'long/ranker': 500}}
        self.assertEqual(compare.over_budget(report(), budgets), [])
        self.assertEqual(len(compare.over_budget(report(p95=41, peak=501), budgets)), 2)
        self.assertEqual(len(compare.over_budget(report(samples=3), budgets)), 1)
        self.assertEqual(len(compare.over_budget(report(failures=1), budgets)), 1)
        self.assertEqual(len(compare.over_budget(report(), {'milliseconds': {'other': {'p95': 1}}})), 1)


if __name__ == '__main__':
    unittest.main()
