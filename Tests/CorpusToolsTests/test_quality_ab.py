import copy
import json
import os
from pathlib import Path
import stat
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import ab, fingerprints  # noqa: E402
from ime_quality.errors import RefusedData  # noqa: E402

RULES = ab.adoption()
EXPECTED = {item['reading']: item['expect'] for item in json.loads((ROOT / RULES['ci']['fixture']).read_text())['readings']}

# A search program made up for the tests: it knows the fixture's answers, and
# OREOREIME_TEST_V2 says how v2 goes wrong.
SEARCH = '''import json, os, sys
v2 = sys.argv[sys.argv.index('--engine') + 1] == 'v2' if '--engine' in sys.argv else False
expected = json.loads(os.environ['OREOREIME_TEST_EXPECTED'])
how = os.environ.get('OREOREIME_TEST_V2', '')
for number, line in enumerate(sys.stdin):
    reading = json.loads(line)['reading']
    surfaces = [expected[reading], reading]
    answer = {'surfaces': surfaces, 'phrases': [[] for _ in surfaces]}
    if v2:
        if how == 'worse' and number == 0:
            answer['surfaces'] = answer['surfaces'][::-1]
        if how == 'dies' and number == 3:
            sys.exit(1)
        answer |= {'engine': 'v1', 'adapter': 1, 'fallback': 'timeout'} if how == 'fallback' else {'engine': 'v2', 'adapter': 1}
    print('OREOREIME:' + json.dumps(answer, ensure_ascii=False), flush=True)
'''


class AdoptionTests(unittest.TestCase):
    def test_the_file_of_this_repository(self):
        self.assertEqual(RULES['default'], 'v1')
        self.assertEqual(RULES['improvement']['set'], 'holdout')
        self.assertEqual(RULES['benchmark']['side'], 'holdout')
        self.assertIn('security', RULES['contracts'])

    def test_wrong_conditions_are_refused(self):
        changes = [lambda r: r.update(version=2), lambda r: r['contracts'].append('anything'), lambda r: r['improvement'].update(set='development'),
                   lambda r: r['benchmark'].update(no_worse=[]), lambda r: r['sentences'].pop('holdout'), lambda r: r.pop('latency'),
                   lambda r: r['ci'].update(fixture='Tests/Fixtures/no-such-file.json'), lambda r: r.update(default='v3')]
        for number, change in enumerate(changes):
            with self.subTest(number), tempfile.TemporaryDirectory() as folder:
                rules = copy.deepcopy(RULES)
                change(rules)
                path = Path(folder) / 'rules.json'
                path.write_text(json.dumps(rules))
                with self.assertRaises(RefusedData):
                    ab.adoption(path)

    def test_what_was_not_measured_does_not_pass(self):
        found = ab._no_worse('x', None, {'top1': 1}, ['top1'], ['empty'])
        self.assertEqual({c['status'] for c in found}, {'not-run'})
        found = ab._no_worse('x', {'top1': 2, 'empty': 0}, {'top1': 1, 'empty': 1}, ['top1'], ['empty'])
        self.assertEqual([c['status'] for c in found], ['failed', 'failed'])


class CountingTests(unittest.TestCase):
    def test_a_failure_counts_as_wrong(self):
        items = [{'reading': 'a', 'expect': 'A', 'category': 'x'}, {'reading': 'b', 'expect': 'B', 'category': 'y'}, {'reading': 'c', 'expect': None, 'category': 'y'}]
        found = ab.tally(items, [['A', *'12345678'], None, []], [1.0, None, 3.0])
        self.assertEqual(found['groups']['all'], {'inputs': 3, 'expected': 2, 'failed': 1, 'empty': 1, 'short': 0, 'top1': 1, 'recall@8': 1, 'recall@100': 1})
        self.assertEqual(found['groups']['y']['failed'], 1)
        self.assertEqual(found['milliseconds']['requests'], 2)

    def test_held_out_changes_are_only_counted(self):
        items = [{'reading': 'a', 'split': 'holdout'}, {'reading': 'b', 'split': 'development'}, {'reading': 'c', 'split': 'development'}]
        found = ab.changed(items, [['A'], ['B'], ['C']], [['X'], ['Y'], ['C']], held=lambda item: item['split'] == 'holdout')
        self.assertEqual((found['count'], found['heldOut']), (2, 1))
        self.assertEqual([row['reading'] for row in found['listed']], ['b'])


class FixedTests(unittest.TestCase):
    def fixed(self, how=''):
        with tempfile.TemporaryDirectory() as folder:
            program = Path(folder) / 'search'
            program.write_text(f'#!{sys.executable}\n{SEARCH}')
            program.chmod(program.stat().st_mode | stat.S_IXUSR)
            environment = {'OREOREIME_TEST_EXPECTED': json.dumps(EXPECTED), 'OREOREIME_TEST_V2': how}
            with mock.patch.dict(os.environ, environment):
                return ab.fixed(program, rules=RULES)

    def failed(self, result):
        return {c['name'] for c in result['conditions'] if c['status'] != 'passed'}

    def test_alike_passes_and_shows_no_change(self):
        result = self.fixed()
        self.assertTrue(result['passed'], self.failed(result))
        self.assertEqual(result['changed']['count'], 0)
        self.assertEqual(result['answeredBy'], {'v2': len(EXPECTED)})

    def test_worse_fails_and_is_listed(self):
        result = self.fixed('worse')
        self.assertFalse(result['passed'])
        self.assertIn('fixed: top1', self.failed(result))
        self.assertEqual(result['changed']['count'], 1)

    def test_v1_standing_in_for_v2_is_not_a_comparison(self):
        result = self.fixed('fallback')
        self.assertFalse(result['passed'])
        self.assertTrue({'fixed: fallbacks', 'fixed: v2 answered for itself'} <= self.failed(result))

    def test_no_answer_is_no_pass(self):
        result = self.fixed('dies')
        self.assertFalse(result['passed'])
        self.assertIn('fixed: every reading answered by both', self.failed(result))


class LargeTests(unittest.TestCase):
    def runtime(self, folder, profile):
        (folder / 'profile.json').write_text(json.dumps(profile))
        runtime = folder / 'EngineRuntime.json'
        runtime.write_text(json.dumps({'executable': 'python', 'arguments': ['worker.py', '--worker', 'search', '--configuration', str(folder / 'profile.json')]}))
        return runtime

    def test_the_two_differ_in_the_engine_only(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            made = ab.prepare(self.runtime(folder, {'base_arguments': ['--dictionary', 'd'], 'model': 'm'}), folder / 'out')
            profiles = {engine: json.loads(Path(json.loads(path.read_text())['arguments'][-1]).read_text()) for engine, path in made.items()}
            self.assertEqual(profiles['v1'], {'base_arguments': ['--dictionary', 'd'], 'model': 'm', 'engine': 'v1'})
            self.assertEqual(profiles['v2'], {**profiles['v1'], 'engine': 'v2'})
            with self.assertRaises(RefusedData):
                ab.prepare(self.runtime(folder, {'base_arguments': [], 'engine': 'v2'}), folder / 'again')

    def test_what_was_skipped_keeps_v1(self):
        prints = ({'engine': 'e', 'model': 'm', 'dictionary': 'd', 'profile': 'p'}, {'engine': {}, 'model': {}, 'dictionary': {}, 'profile': {'engine': 'v1'}})
        sentences = [['きょうはあめ', '今日は雨'], ['ほし', '星']]
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            (folder / 'sets').mkdir()
            for name in ('development', 'holdout'):
                (folder / 'sets' / f'{name}.json').write_text(json.dumps(sentences, ensure_ascii=False))
            same = lambda path, runtime, say: ([tuple(row) for row in sentences], [['今日は雨'], ['星']], [5.0, 6.0])
            with mock.patch.object(fingerprints, 'engine', return_value=prints), mock.patch.object(fingerprints, 'commit', return_value='0' * 40), \
                    mock.patch.object(ab, '_benchmark', side_effect=RefusedData('no engine')), mock.patch.object(ab, '_sentence_lists', side_effect=same):
                result = ab.run(folder / 'out', runtime=self.runtime(folder, {'base_arguments': []}), sentence_folder=folder / 'sets', diagnose_count=0,
                                engine_benchmark=False, contracts=False, say=lambda _: None)
            self.assertTrue((folder / 'out/report.json').is_file() and (folder / 'out/manifest.json').is_file())
        statuses = {c['name']: c['status'] for c in result['conditions']}
        self.assertEqual(statuses['sentences holdout approved: top1'], 'passed')
        self.assertEqual(statuses['benchmark-v1 holdout: top1'], 'not-run')
        self.assertEqual(statuses['contract tests: security'], 'not-run')
        self.assertFalse(result['regressionFree'])
        self.assertFalse(result['improved'])
        self.assertEqual(result['decision'], 'keep v1 as default')
        self.assertEqual(result['sentences']['holdout']['changed'], {'count': 0, 'listed': [], 'heldOut': 0})


if __name__ == '__main__':
    unittest.main()
