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
from ime_quality import ab, conditions, fingerprints, sample  # noqa: E402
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
        self.assertEqual(set(RULES['hard']['contracts']), set(conditions.CONTRACTS))
        # Used up before these conditions were written, or not made yet: nothing may be judged by it.
        self.assertTrue({'holdout.json', 'fresh-holdout.json', 'fresh-holdout-2.json'}.isdisjoint(RULES[name]['file'] for name in ('development', 'regression', 'release')))

    def test_the_sizes_are_those_the_margins_need(self):
        needed, least = conditions.planned(RULES), RULES['release']['minimum']
        self.assertEqual({**least, 'judged': RULES['purpose']['inputs']}, needed)

    def test_wrong_conditions_are_refused(self):
        changes = [lambda r: r.update(version=1), lambda r: r['hard']['contracts'].append('anything'), lambda r: r['hard']['contracts'].remove('security'),
                   lambda r: r['release']['minimum'].update(sentences=100), lambda r: r['release'].update(sha256='x'), lambda r: r['release'].update(file='development.json'),
                   lambda r: r['non_inferiority']['recall@8'].update(margin=.2), lambda r: r['non_inferiority']['recall@8'].update(margin=0), lambda r: r['non_inferiority'].pop('recall@100'),
                   lambda r: r['safety'].pop('prefix_stability'), lambda r: r['purpose'].pop('invalid@1'), lambda r: r['purpose']['invalid@8'].update(margin=.01),
                   lambda r: r['purpose'].update(judged_share=.1), lambda r: r['superiority'].clear(), lambda r: r['purpose'].pop('audit'), lambda r: r['purpose']['audit'].update(per_label=10),
                   lambda r: r['purpose']['audit'].update(agreement=.5), lambda r: r.pop('guardrail'), lambda r: r['release']['minimum'].update(per_category=100), lambda r: r.pop('latency'), lambda r: r['ci'].update(no_worse=['top1']),
                   lambda r: r['ci'].update(fixture='Tests/Fixtures/no-such-file.json'), lambda r: r.update(default='v3'), lambda r: r.update(confidence=.5)]
        for number, change in enumerate(changes):
            with self.subTest(number), tempfile.TemporaryDirectory() as folder:
                rules = copy.deepcopy(RULES)
                change(rules)
                path = Path(folder) / 'rules.json'
                path.write_text(json.dumps(rules))
                with self.assertRaises(RefusedData):
                    ab.adoption(path)

    def test_what_was_not_measured_does_not_pass(self):
        found = conditions.no_worse('x', None, {'top1': 1}, ['top1'], ['empty'])
        self.assertEqual({c['status'] for c in found}, {'not-run'})
        found = conditions.no_worse('x', {'top1': 2, 'empty': 0}, {'top1': 1, 'empty': 1}, ['top1'], ['empty'])
        self.assertEqual([c['status'] for c in found], ['failed', 'failed'])
        self.assertFalse(conditions.decide(found, RULES)['passed'])
        self.assertFalse(conditions.decide([], RULES)['passed'])


class JudgingTests(unittest.TestCase):
    def found(self, only_v1, only_v2, count=20000, families=None):
        v1 = [i < only_v1 for i in range(count)]
        v2 = [only_v1 <= i < only_v1 + only_v2 for i in range(count)]
        return conditions.shares(v1, v2, families or [str(i) for i in range(count)], RULES)

    def status(self, found, **more):
        return conditions.judge('x', found, RULES, 'test', **more)['status']

    def test_better_is_more_than_one_more(self):
        self.assertEqual(self.status(self.found(100, 101)), 'failed')
        self.assertEqual(self.status(self.found(100, 200)), 'passed')
        self.assertEqual(self.status(self.found(200, 100)), 'failed')

    def test_not_worse_is_by_the_whole_interval(self):
        self.assertEqual(self.status(self.found(100, 95), margin=.005), 'passed')
        self.assertEqual(self.status(self.found(200, 120), margin=.005), 'failed')
        # The same shares of fewer inputs: 0.25 points fewer, and it could be 1.
        self.assertEqual(self.status(self.found(10, 5, 2000), margin=.005), 'failed')

    def test_of_wrong_ones_fewer_is_better(self):
        self.assertEqual(self.status(self.found(200, 100), fewer=True), 'passed')
        self.assertEqual(self.status(self.found(100, 200), fewer=True, margin=.005), 'failed')

    def test_too_little_is_not_judged(self):
        self.assertEqual(self.status(None), 'not-run')
        self.assertEqual(self.status(self.found(0, 50, 1000), need=1001), 'not-run')
        self.assertEqual(self.status(self.found(0, 50, 1000, [str(i % 10) for i in range(1000)])), 'not-run')
        self.assertEqual(self.status(self.found(0, 50, 1000, [None] * 1000)), 'not-run')

    def test_one_family_does_not_make_it_better(self):
        alone, together = self.found(0, 12, 1000), self.found(0, 12, 1000, ['one'] * 12 + [str(i) for i in range(988)])
        self.assertEqual((self.status(alone), self.status(together)), ('passed', 'failed'))


    def test_a_category_is_stopped_when_worse_and_not_for_want_of_proof(self):
        guard = lambda *counts, **more: conditions.guard('x', self.found(*counts, 600), RULES, margin=.03, **{'need': 600, **more})['status']
        self.assertEqual(guard(21, 21), 'passed')
        # A drop of 1.7 points, by which it is neither shown to be worse nor shown not to be.
        self.assertEqual(guard(40, 30), 'passed')
        self.assertEqual(self.status(self.found(40, 30, 600), margin=.03), 'failed')
        # The whole interval below zero, though the drop is under the margin.
        self.assertEqual(guard(12, 0), 'failed')
        # Over the margin, though the interval reaches zero.
        self.assertEqual(guard(60, 41), 'failed')
        self.assertIsNotNone(conditions.limits(self.found(60, 41, 600)))
        self.assertGreater(conditions.limits(self.found(60, 41, 600))[1], 0)
        self.assertEqual(guard(0, 50, need=601), 'not-run')
        self.assertEqual(conditions.guard('x', None, RULES, margin=.03, need=1)['status'], 'not-run')


class AuditTests(unittest.TestCase):
    def setUp(self):
        self.pages = [{'reading': f'r{i:03}', 'family': str(i), 'category': 'word', 'right': ['R'], 'v1': ['R', 'same', 'x'], 'v2': ['R', 'same', 'a']} for i in range(400)]
        self.labels = {(f'r{i:03}', surface): label for i in range(400) for surface, label in (('x', 'invalid'), ('a', 'valid'), ('same', 'valid'))}

    def answers(self, wrong_of=(), missing=0):
        rows, _ = conditions.draw_audit(self.pages, self.labels, RULES)
        found = {(row['reading'], row['surface']): self.labels[row['reading'], row['surface']] for row in rows}
        for label, count in wrong_of:
            for key in [key for key, value in found.items() if value == label][:count]:
                found[key] = 'unsure' if label == 'invalid' else 'invalid'
        return dict(list(found.items())[missing:])

    def status(self, answers):
        return conditions.audited(conditions.audit(self.pages, self.labels, answers, RULES), RULES, '')['status']

    def test_both_labels_are_drawn_and_not_said(self):
        rows, taken = conditions.draw_audit(self.pages, self.labels, RULES)
        self.assertEqual(taken, {'invalid': 150, 'valid': 150})
        self.assertEqual({(row['label'], row['note']) for row in rows}, {('', '')})
        # Only what one engine shows and the other does not makes a difference.
        self.assertEqual({row['surface'] for row in rows}, {'x', 'a'})
        self.assertNotEqual([row['surface'] for row in rows], sorted(row['surface'] for row in rows))
        self.assertEqual((rows, taken), conditions.draw_audit(self.pages, self.labels, RULES))
        other = self.labels | {('r000', 'same'): 'unsure'}
        self.assertNotEqual(rows, conditions.draw_audit(self.pages, other, RULES)[0])

    def test_agreement_is_asked_of_each_label(self):
        self.assertEqual(self.status(self.answers()), 'passed')
        # 130 of 150 give a lower end of 80.3%, 129 one of 79.5%.
        self.assertEqual(self.status(self.answers([('invalid', 20), ('valid', 20)])), 'passed')
        self.assertEqual(self.status(self.answers([('invalid', 21)])), 'failed')
        self.assertEqual(self.status(self.answers([('valid', 21)])), 'failed')

    def test_an_audit_that_is_not_done_is_none(self):
        self.assertEqual(self.status(self.answers(missing=1)), 'not-run')
        with self.assertRaises(RefusedData):
            conditions.audit(self.pages, self.labels, self.answers() | {('r000', 'same'): 'valid'}, RULES)
        # A model that calls everything right has nothing to show for it.
        self.labels = dict.fromkeys(self.labels, 'valid')
        self.assertEqual(self.status(self.answers()), 'not-run')

    def test_without_it_nothing_is_judged(self):
        found = conditions.invalid(self.pages, self.labels, RULES)
        for checked in (None, conditions.audit(self.pages, self.labels, self.answers([('valid', 50)]), RULES)):
            statuses = [one['status'] for one in conditions.purpose(found, RULES, 'no audit', checked)]
            self.assertEqual(set(statuses[1:]), {'not-run'})
            self.assertNotEqual(statuses[0], 'passed')


class InvalidTests(unittest.TestCase):
    def setUp(self):
        self.rules = copy.deepcopy(RULES)
        self.rules['purpose']['inputs'] = 100

    def invalid(self, v1, v2, labels, count=100):
        pages = [{'reading': f'r{i:03}', 'family': str(i), 'category': 'word', 'right': ['R'], 'v1': v1, 'v2': v2} for i in range(count)]
        known = {(page['reading'], surface): label for page in pages for surface, label in labels.items()}
        return conditions.invalid(pages, known, self.rules)

    def test_a_shorter_list_is_not_a_better_one(self):
        found = self.invalid(['R', 'x', 'y'], ['R'], {'x': 'invalid', 'y': 'invalid'})
        self.assertEqual(found['invalid@8']['difference'], 0)
        self.assertEqual(found['invalid_hit@8']['difference'], 0)
        self.assertEqual(found['leftFirstPage'], {'right': 0, 'invalid': 200})

    def test_a_longer_list_is_not_free(self):
        found = self.invalid(['R'], ['R', 'x', 'y'], {'x': 'invalid', 'y': 'invalid'})
        self.assertEqual(found['invalid@8']['difference'], 0)
        self.assertEqual(found['invalid_shown@8']['difference'], 2 / 8)

    def test_a_right_one_in_the_place_of_a_wrong_one(self):
        found = self.invalid(['R', 'x'], ['R', 'a'], {'x': 'invalid', 'a': 'valid'})
        self.assertEqual(found['invalid@8']['difference'], -1 / 2)
        self.assertEqual(found['invalid_hit@8']['difference'], -1)
        self.assertEqual(found['level'], {'v1': .5, 'v2': 0})
        self.assertEqual(found['judgedShare'], {'v1': 1, 'v2': 1, 'first': 1})

    def test_what_nobody_judged_speaks_against_v2(self):
        for label in ({}, {'x': 'unsure', 'a': 'unsure'}):
            found = self.invalid(['x', 'R'], ['a', 'R'], label)
            self.assertEqual(found['invalid@8']['difference'], 1 / 2)
            self.assertEqual((found['invalid@1']['onlyV1'], found['invalid@1']['onlyV2']), (0, 100))
            self.assertEqual(found['judgedShare'], {'v1': .5, 'v2': .5, 'first': 0})
            self.assertEqual({c['status'] for c in conditions._purpose(found, self.rules, '')}, {'failed', 'not-run'})

    def test_the_sample_is_the_same_and_does_not_say_whose_it_is(self):
        pages = [{'reading': f'r{i}', 'family': str(i), 'category': 'word', 'right': ['R'], 'v1': ['R', 'x'], 'v2': ['R', 'a'] if i % 50 else ['b', 'R']} for i in range(300)]
        chosen, rows = conditions.draw(pages, self.rules)
        self.assertEqual((chosen, rows), conditions.draw(pages, self.rules))
        self.assertEqual(len(chosen), 100)
        self.assertTrue(all(set(row) == set(sample.COLUMNS) for row in rows))
        self.assertTrue(all((row['label'] == 'valid') == (row['surface'] == 'R') for row in rows))
        # Every first that differs is judged, drawn or not.
        self.assertEqual(sum(row['surface'] == 'b' for row in rows), 6)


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

    def compare(self, folder, sets, answers, rules=RULES, **more):
        """run() with an engine that is made up: answers(engine, reading)."""
        prints = ({'engine': 'e', 'model': 'm', 'dictionary': 'd', 'profile': 'p'}, {'engine': {}, 'model': {}, 'dictionary': {}, 'profile': {'engine': 'v1'}})
        (folder / 'sets').mkdir()
        rules = copy.deepcopy(rules)
        for name, rows in sets.items():
            path = folder / 'sets' / name
            path.write_text(json.dumps(rows, ensure_ascii=False))
            for part in ('regression', 'release'):
                if rules[part]['file'] == name:
                    rules[part]['sha256'] = conditions.sha256(path)
        (folder / 'rules.json').write_text(json.dumps(rules))
        release = rules['release']['sha256']
        ledger = folder / 'uses.json'
        if not ledger.exists():
            sets = {release: {'name': 'release-holdout.json', 'role': 'release', 'inputs': 1, 'made': '2026-12-31', 'moved': None}} if release else {}
            ledger.write_text(json.dumps({'version': 1, 'about': '', 'sets': sets, 'uses': []}))

        def lists(readings, runtime, say, name):
            engine = 'v2' if 'engine-v2' in str(runtime) else 'v1'
            return [{'conversion': (seen := answers(engine, reading)), 'automatic': seen, 'kept': seen, 'milliseconds': 5.0} for reading in readings]
        with mock.patch.object(fingerprints, 'engine', return_value=prints), mock.patch.object(fingerprints, 'commit', return_value='0' * 40), \
                mock.patch.object(conditions, 'ADOPTION', folder / 'rules.json'), mock.patch.object(ab, '_benchmark', side_effect=RefusedData('no engine')), \
                mock.patch.object(ab, '_sentence_lists', side_effect=lists), mock.patch.object(ab, 'LEDGER', ledger):
            result = ab.run(folder / 'out', runtime=self.runtime(folder, {'base_arguments': []}), sentence_folder=folder / 'sets', diagnose_count=0,
                            engine_benchmark=False, contracts=False, say=lambda _: None, **{'release': True, **more})
        return result, {c['name']: c['status'] for c in result['conditions']}

    def test_what_was_skipped_keeps_v1(self):
        sentences = [['きょうはあめ', '今日は雨'], ['ほし', '星']]
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            # A holdout of before is there, and is not opened.
            result, statuses = self.compare(folder, {'development.json': sentences, 'holdout.json': sentences}, lambda engine, reading: ['今日は雨'], change='ranking')
            self.assertTrue((folder / 'out/report.json').is_file() and (folder / 'out/manifest.json').is_file())
            self.assertFalse(any('holdout' in name for name in result['manifest']['data']))
        self.assertEqual(set(result['sentences']), {'development'})
        self.assertEqual({name for name, status in statuses.items() if status == 'passed'},
                         {'judged by the conditions of the repository', 'development: same candidates, in another order at most', 'latency sentences development: v2 not slower than v1'})
        self.assertNotIn('failed', statuses.values())
        for name in ('release: top1 better', 'release: word top1 guardrail', 'purpose: invalid@8', 'purpose: right_removed', 'safety: prefix_stability', 'safety: fallbacks', 'regression: top1',
                     'contract tests: security', 'benchmark-v1: errors'):
            self.assertEqual(statuses[name], 'not-run', name)
        self.assertFalse(result['passed'])
        self.assertEqual(result['decision'], 'keep v1 as default')
        top1 = result['sentences']['development']['pairs']['approved']['top1']
        self.assertEqual((top1['both'], top1['onlyV1'], top1['onlyV2'], top1['neither'], top1['bootstrap']), (1, 0, 0, 1, None))

    def test_a_ranking_that_loses_a_candidate_fails(self):
        rows = [['あ', '亜'], ['い', '胃']]
        for change, wanted in (('ranking', 'failed'), (None, None)):
            with tempfile.TemporaryDirectory() as folder:
                _, statuses = self.compare(Path(folder), {'development.json': rows}, lambda engine, reading: ['亜', '胃'] if engine == 'v1' else ['胃'], change=change)
            self.assertEqual(statuses.get('development: same candidates, in another order at most'), wanted)
            if change is None:
                self.assertEqual(statuses['same candidates, in another order at most'], 'not-run')

    def test_from_the_sets_to_the_judged_sample(self):
        rules = copy.deepcopy(RULES)
        categories = rules['release']['categories']
        rows = [{'reading': f'よみ{i}', 'surface': '正', 'family': f'f{i}', 'category': categories[i % len(categories)]} for i in range(1200)]
        rules['release']['minimum'] = {'sentences': 1200, 'per_category': 150}
        rules['purpose']['inputs'] = 200
        others = ['一', '二', '三', '四', '五', '六', '七']

        def answers(engine, reading):
            # v2 puts one in ten right, and a good candidate where v1 has a wrong one.
            late = reading.endswith('0') and engine == 'v1'
            return [*(['他', '正'] if late else ['正', '他']), *others[:5], '誤' if engine == 'v1' else '可']
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(conditions, 'planned', return_value={'sentences': 1, 'per_category': 1, 'judged': 1}):
            folder = Path(folder)
            result, statuses = self.compare(folder, {'release-holdout.json': rows, 'regression.json': rows[:5]}, answers, rules, change='search')
            for name in ('release: top1 better', 'release: long top1 guardrail', 'purpose: right_removed', 'safety: full_page', 'regression: top1', 'release: failed'):
                self.assertEqual(statuses[name], 'passed', name)
            # 1200 alike leave 0.3 points open: too many for this margin.
            self.assertEqual((statuses['release: recall@100 not worse'], statuses['release: listed not worse']), ('failed', 'failed'))
            self.assertEqual(statuses['purpose: invalid@8'], 'not-run')
            self.assertEqual(result['sentences']['release']['changed']['listed'], [])
            self.assertNotIn('よみ', (folder / 'out/report.json').read_text())
            text = (folder / 'out/report.txt').read_text()
            self.assertIn('only v1 0  only v2 120', text)
            labels = folder / 'labels.tsv'
            drawn = sample.read(folder / 'out/invalid-sample.tsv')
            self.assertEqual(set(drawn.values()), {'valid'})
            filled = [line.split('\t') for line in (folder / 'out/invalid-sample.tsv').read_text().splitlines()]
            fill = lambda path, rows, label: path.write_text('\n'.join('\t'.join(row if n == 0 or row[2] else [row[0], row[1], label(row[1]), '']) for n, row in enumerate(rows)) + '\n')
            says = lambda surface: 'invalid' if surface == '誤' else 'valid'
            fill(labels, filled, says)
            of = lambda report: {c['name']: c['status'] for c in report['conditions'] if c['name'].startswith('purpose: ')}
            judged = {f'purpose: {name}' for name in ('audit by a person', 'judged share', 'invalid@8', 'invalid_shown@8', 'invalid@1', 'invalid_hit@8')}
            with mock.patch.object(conditions, 'ADOPTION', folder / 'rules.json'):
                with self.assertRaises(RefusedData):
                    ab.judged(folder / 'out', labels, ' ')
                with self.assertRaises(RefusedData):  # Not drawn yet.
                    ab.judged(folder / 'out', labels, 'a model', labels)
                first = ab.judged(folder / 'out', labels, 'a model')
                self.assertEqual({of(first)[name] for name in judged}, {'not-run'})
                # Whoever audits must not know how it stands.
                self.assertNotIn('invalid', first)
                with self.assertRaises(RefusedData):
                    ab.judged(folder / 'out', labels, 'a model')
                made = next((folder / 'out').glob('audit-*.tsv'))
                self.assertNotIn('valid', made.read_text())
                rows_of = [line.split('\t') for line in made.read_text().splitlines()]
                self.assertEqual(len(rows_of), 301)
                audit = folder / 'audited.tsv'
                self.assertEqual(of(ab.judged(folder / 'out', labels, 'a model', made))['purpose: audit by a person'], 'not-run')
                fill(audit, rows_of, lambda surface: 'valid')
                failed = ab.judged(folder / 'out', labels, 'a model', audit)
                self.assertEqual((of(failed)['purpose: audit by a person'], of(failed)['purpose: invalid@8']), ('failed', 'not-run'))
                self.assertNotIn('invalid', failed)
                fill(audit, rows_of, says)
                final = ab.judged(folder / 'out', labels, 'a model', audit)
                self.assertEqual({of(final)[name] for name in judged}, {'passed'})
                # Still not adopted: stability, fallbacks, times and contracts are open.
                self.assertFalse(final['passed'])
                self.assertIn('invalid@8 of what was judged', ab.describe(final))
                self.assertIn('labels by a model', ab.describe(final))
                with self.assertRaises(RefusedData):  # Another model than the audit was drawn for.
                    ab.judged(folder / 'out', labels, 'another model', audit)
                changed = folder / 'changed.tsv'
                changed.write_text(labels.read_text().replace('\tinvalid\t', '\tvalid\t', 1))
                with self.assertRaises(RefusedData):  # Labels changed after the audit.
                    ab.judged(folder / 'out', changed, 'a model', audit)
                (folder / 'out/release-pages.json').write_text('{}')
                with self.assertRaises(RefusedData):
                    ab.judged(folder / 'out', labels, 'a model', audit)

    def test_what_can_be_reached_is_what_the_engine_keeps(self):
        seen = [{'conversion': ['他'], 'automatic': None, 'kept': ['他', '星'], 'milliseconds': 1.0}]
        with mock.patch.object(ab, '_sentence_lists', return_value=seen):
            found, _ = ab._measure([{'reading': 'ほし', 'surface': '星', 'family': None, 'category': None}], dict.fromkeys(('v1', 'v2')), [], RULES, 'development', lambda _: None)
        self.assertEqual([found['pairs']['exact'][metric]['both'] for metric in ('top1', 'recall@8', 'listed', 'recall@100')], [0, 0, 0, 1])
        self.assertEqual(found['rightWhileTyping']['neither'], 1)

    def test_a_set_that_decides_says_its_families(self):
        with tempfile.TemporaryDirectory() as folder:
            result, statuses = self.compare(Path(folder), {'release-holdout.json': [['ほし', '星']]}, lambda engine, reading: ['星'], change='ranking')
        self.assertEqual(statuses['release: top1 better'], 'not-run')
        self.assertNotIn('release', result['sentences'])

    def test_a_release_holdout_is_opened_only_when_asked_for(self):
        rows = {'release-holdout.json': [{'reading': 'ほし', 'surface': '星', 'family': 'f', 'category': 'word'}]}
        with tempfile.TemporaryDirectory() as folder:
            result, statuses = self.compare(Path(folder), rows, lambda engine, reading: ['星'], change='ranking', release=False)
            self.assertNotIn('release', result['sentences'])
            self.assertEqual(statuses['release: top1 better'], 'not-run')
            self.assertFalse(any('release' in name for name in result['manifest']['data']))
            self.assertEqual(json.loads((Path(folder) / 'uses.json').read_text())['uses'], [])

    def test_a_release_holdout_is_opened_once_and_that_is_written_down(self):
        rows = {'release-holdout.json': [{'reading': 'ほし', 'surface': '星', 'family': 'f', 'category': 'word'}]}
        with tempfile.TemporaryDirectory() as first, tempfile.TemporaryDirectory() as second, tempfile.TemporaryDirectory() as third:
            result, _ = self.compare(Path(first), rows, lambda engine, reading: ['星'], change='ranking')
            self.assertIn('release', result['sentences'])
            written = (Path(first) / 'uses.json').read_text()
            use, = json.loads(written)['uses']
            self.assertEqual((use['status'], use['commit'], use['by']), ('finished', '0' * 40, 'ime-quality ab'))
            self.assertEqual(written, json.dumps(json.loads(written), ensure_ascii=False, indent=1, sort_keys=True) + '\n')
            # Spent: it stays closed, and the ledger as it is.
            (Path(second) / 'uses.json').write_text(written)
            result, statuses = self.compare(Path(second), rows, lambda engine, reading: ['星'], change='ranking')
            self.assertNotIn('release', result['sentences'])
            self.assertEqual(statuses['release: top1 better'], 'not-run')
            self.assertEqual((Path(second) / 'uses.json').read_text(), written)
            # One that the ledger does not know is not opened either.
            (Path(third) / 'uses.json').write_text(json.dumps({'version': 1, 'about': '', 'sets': {}, 'uses': []}))
            result, _ = self.compare(Path(third), rows, lambda engine, reading: ['星'], change='ranking')
            self.assertNotIn('release', result['sentences'])

    def test_other_conditions_than_those_of_the_repository_decide_nothing(self):
        with tempfile.TemporaryDirectory() as folder:
            other = Path(folder) / 'other.json'
            other.write_text(json.dumps(RULES, indent=3))
            _, statuses = self.compare(Path(folder), {'development.json': [['ほし', '星']]}, lambda engine, reading: ['星'], change='ranking', rules_file=other)
        self.assertEqual(statuses['judged by the conditions of the repository'], 'failed')

    def test_time_and_memory_are_apart(self):
        budgets = {'budgets': 'b', 'set': 's'}
        found = ab._budgets({'measured': True, 'withinBudgets': False, 'problems': ['SLOWER memory-typed/search: peak 181 MB is over 130 MB']}, budgets)
        self.assertEqual([c['status'] for c in found], ['passed', 'failed'])
        self.assertEqual([c['status'] for c in ab._budgets(None, budgets)], ['not-run', 'not-run'])
        self.assertEqual([c['status'] for c in ab._budgets({'measured': True, 'withinBudgets': False, 'problems': []}, budgets)], ['failed', 'failed'])


if __name__ == '__main__':
    unittest.main()
