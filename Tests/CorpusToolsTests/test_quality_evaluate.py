import contextlib
import copy
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import cli, evaluate, report  # noqa: E402
from ime_quality.errors import RefusedData, UnsafePath  # noqa: E402
from ime_quality.model import FINGERPRINTS, digest  # noqa: E402
from ime_quality.store import Store  # noqa: E402

LABELS = {'right': [['はし', '箸'], ['はし', '端']], 'wrong': [['はし', '葉し']], 'contains': [['だめ', '駄〆']], 'other': [['はし', 'ハシ', 'context_dependent']]}


def item(identity, words, *, answers=('橋',), reading='はし', split='train', category='general', ranked=None, stage='presented', milliseconds=1.0, beginning=False):
    """`words` is what is shown when converting; None is an error."""
    known = list(dict.fromkeys([*(words or []), *(ranked or [])]))
    lists = {f'conversion/{stage}': None if words is None else [known.index(word) for word in words]}
    if ranked is not None:
        lists['conversion/ranked'] = [known.index(word) for word in ranked]
    return {'id': identity, 'reading': reading, 'category': category, 'split': split, 'beginning': beginning, 'answers': list(answers), 'failed': words is None,
            'words': [list(word) if isinstance(word, tuple) else word for word in known], 'lists': lists, 'milliseconds': milliseconds}


def measurement(*items, labels=LABELS, **run):
    value = {'version': evaluate.VERSION, 'dataset': {'name': 'small', 'inputs_sha256': '0' * 64}, 'fingerprints': {name: name for name in FINGERPRINTS}, 'labels': labels, 'inputs': list(items),
             'run': {'id': 'run-1', 'status': 'finished', 'created': 'now', 'options': {'limit': 100}, 'jobs': 1, 'environment': {'system': 'made up'}, **run}}
    return {**value, 'id': digest(value)}


def shown(value, side='open', group='all'):
    return evaluate.metrics(value)[side]['places']['conversion/shown'][group]


class MetricTests(unittest.TestCase):
    def test_every_rate_says_what_it_is_a_part_of(self):
        many = [f'x{index}' for index in range(6)]
        value = measurement(item('1', ['橋', '葉し', *many]), item('2', ['葉し', '箸', '橋']), item('3', [*many, 'a', 'b', '橋']), item('4', ['ハシ'], answers=()))
        rates = shown(value)
        part = lambda name: (rates[name]['part'], rates[name]['of'])
        self.assertEqual(part('top1'), (1, 3))
        self.assertEqual(part('recall@8'), (2, 3))
        self.assertEqual(part('recall@100'), (3, 3))
        # 1: right. 2: wrong. 3: not known. 4: known to depend on the context.
        self.assertEqual((*part('invalid@1'), rates['invalid@1']['unknown']), (1, 3, 1))
        self.assertEqual((*part('invalid@8'), rates['invalid@8']['unknown']), (2, 6, 14))
        self.assertEqual(part('invalid_hit@8'), (2, 4))
        self.assertEqual(part('coverage@8'), (6, 20))
        # Beyond the panel, the right one at 9 is known as well.
        self.assertEqual((*part('invalid@100'), rates['invalid@100']['unknown']), (2, 7, 14))
        self.assertEqual(part('invalid_hit@100'), (2, 4))
        self.assertEqual(part('coverage@100'), (7, 21))
        self.assertEqual(part('short'), (2, 4))
        self.assertAlmostEqual(rates['coverage@8']['rate'], .3)

    def test_of_nothing_there_is_no_rate(self):
        rates = shown(measurement(item('1', [], answers=())))
        for name in ('top1', 'recall@8', 'invalid@1', 'invalid@8', 'invalid_hit@8', 'coverage@8', 'invalid@100', 'invalid_hit@100', 'coverage@100'):
            self.assertEqual((rates[name]['of'], rates[name]['rate']), (0, None), name)
        self.assertEqual(rates['empty'], {'part': 1, 'of': 1, 'rate': 1.0})
        self.assertNotIn('false_rejection', rates)
        nothing = evaluate.metrics(measurement(item('1', ['橋'], milliseconds=None)))
        self.assertEqual(nothing['holdout'], {'inputs': 0, 'failed': 0, 'places': {}, 'milliseconds': {'requests': 0, 'p50': None, 'p95': None, 'max': None}})
        self.assertEqual(nothing['open']['milliseconds']['p50'], None)

    def test_neither_errors_nor_empty_lists_hide_a_miss(self):
        rates = shown(measurement(item('1', ['橋']), item('2', []), item('3', None)))
        self.assertEqual(rates['top1'], {'part': 1, 'of': 3, 'rate': 1 / 3})
        self.assertEqual((rates['errors']['part'], rates['errors']['of']), (1, 3))
        self.assertEqual((rates['empty']['part'], rates['empty']['of']), (1, 2))

    def test_right_ones_that_the_app_takes_away(self):
        self.assertEqual(shown(measurement(item('1', ['橋', 'x'], ranked=['橋', '箸', '葉し', 'x'])))['false_rejection'], {'part': 1, 'of': 2, 'rate': .5})

    def test_corrections_replace_what_was_presented(self):
        one = item('1', ['x', '橋'])
        one['words'].append(['はしい', '橋'])
        one['lists']['conversion/corrected'] = [2, 0]
        places = evaluate.metrics(measurement(one))['open']['places']
        self.assertEqual([places[f'conversion/{stage}']['all']['top1']['part'] for stage in ('presented', 'corrected', 'shown')], [0, 1, 1])

    def test_groups_and_held_out_words_are_apart(self):
        value = measurement(item('1', ['橋'], category='name'), item('2', ['x'], beginning=True, answers=()), item('3', ['x'], split='holdout'))
        measured = evaluate.metrics(value)
        self.assertEqual((measured['open']['inputs'], measured['holdout']['inputs']), (2, 1))
        self.assertEqual({group: rates['requests'] for group, rates in measured['open']['places']['conversion/shown'].items()}, {'all': 2, 'beginnings': 1, 'general': 1, 'name': 1})
        self.assertEqual(shown(value, 'holdout')['top1']['part'], 0)

    def test_labels_for_parts_of_words(self):
        judge = evaluate.Judge(LABELS)
        self.assertEqual(judge(item('1', [], reading='だめ', answers=()), '駄〆'), 'wrong')
        self.assertIsNone(judge(item('1', [], answers=()), '駄〆'))

    def test_percentiles(self):
        values = [float(value) for value in range(1, 21)]
        self.assertEqual([evaluate.percentile(values, part) for part in (.5, .95, 1)], [10, 19, 20])
        self.assertEqual([evaluate.percentile([], .5), evaluate.percentile([3.0], .5)], [None, 3])


class CompareTests(unittest.TestCase):
    def compared(self, before, after, **options):
        return evaluate.compare(measurement(*before), measurement(*after, **options))

    def test_an_improvement(self):
        result = self.compared([item('1', ['葉し', 'x', '橋'])], [item('1', ['橋', 'x', 'new'])])
        self.assertTrue(result['passed'], result['regressions'])
        found = {name: [(row['surface'], row['before'], row['after']) for row in rows] for name, rows in result['differences'].items() if rows}
        self.assertEqual(found, {'wrong_gone': [('葉し', 1, None)], 'right_higher': [('橋', 3, 1)], 'unknown_new': [('new', None, 3)]})

    def test_what_moves_up_into_the_place_of_a_wrong_one(self):
        rest = [f'x{index}' for index in range(7)]
        result = self.compared([item('1', ['葉し', *rest, '橋'])], [item('1', [*rest, '橋'])])
        self.assertEqual([(row['surface'], row['before'], row['after']) for row in result['differences']['moved_up']], [('橋', 9, 8)])

    def test_regressions(self):
        many = [f'x{index}' for index in range(8)]
        for name, before, after, reason in (('wrong', ['橋'], ['橋', '葉し'], 'known to be wrong'), ('gone', ['橋', '箸'], ['橋'], 'are gone'), ('lower', ['橋', 'x'], ['x', '橋'], 'come first'),
                                            ('page', ['x', '橋'], [*many, '橋'], 'left the first page'), ('empty', ['x'], [], 'no candidates any more'), ('error', ['x'], None, 'errors')):
            with self.subTest(name):
                result = self.compared([item('1', before)], [item('1', after)])
                self.assertFalse(result['passed'])
                self.assertTrue(any(reason in text for text in result['regressions']), result['regressions'])
        same = [item('1', ['橋', '葉し'])]
        self.assertTrue(self.compared(same, same)['passed'])

    def test_both_are_judged_by_the_labels_of_now(self):
        old = measurement(item('1', ['橋', 'x']))
        new = measurement(item('1', ['橋', 'x']), labels={**LABELS, 'wrong': [['はし', 'x']]})
        result = evaluate.compare(old, new)
        self.assertTrue(result['passed'])
        self.assertTrue(result['conditions']['labels_changed'])
        self.assertEqual(result['baseline']['metrics'], result['measured']['metrics'])

    def test_other_conditions_are_said_or_refused(self):
        one = item('1', ['橋'])
        for other in (measurement(one, options={'limit': 10}), measurement(one, item('2', ['橋'])), {**measurement(one), 'dataset': {'name': 'other'}}):
            with self.assertRaisesRegex(RefusedData, 'not comparable'):
                evaluate.compare(measurement(one), other)
        new = measurement(one, environment={'system': 'other'}, jobs=2)
        new['fingerprints'] = {**new['fingerprints'], 'engine': 'newer'}
        self.assertEqual(evaluate.compare(measurement(one), new)['conditions'], {'changed': ['engine'], 'impossible': [], 'times_differ_by': ['environment', 'jobs'], 'labels_changed': False})
        unknown = measurement(one, environment=None)
        self.assertEqual(evaluate.compare(unknown, unknown)['conditions']['times_differ_by'], ['environment'])

    def test_held_out_words_are_counted_and_not_shown(self):
        result = self.compared([item('1', ['橋'], split='holdout')], [item('1', ['秘密', '橋'], split='holdout')])
        self.assertFalse(result['passed'])
        self.assertEqual((result['held_out']['right_lower'], result['differences']['right_lower']), (1, []))
        self.assertNotIn('秘密', json.dumps(result, ensure_ascii=False) + '\n'.join(report.comparison(result)))


class FileTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()
        for patched in (mock.patch.object(evaluate, 'BASELINES', self.folder / 'baselines'), mock.patch.dict(os.environ)):
            patched.start()
            self.addCleanup(patched.stop)
        os.environ.pop('CI', None)

    def run_cli(self, *arguments):
        out, wrong = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(wrong):
            code = cli.main([str(argument) for argument in arguments])
        return code, out.getvalue(), wrong.getvalue()

    def saved(self, name, value):
        return evaluate.save(value, self.folder / name)

    def test_a_file_is_read_as_it_was_written_or_not_at_all(self):
        value = measurement(item('1', ['橋']))
        path = self.saved('a.json.gz', value)
        self.assertEqual(evaluate.load(path), value)
        with self.assertRaises(UnsafePath):
            evaluate.save(value, path)
        changed = copy.deepcopy(value)
        changed['inputs'][0]['answers'] = ['x']
        with self.assertRaisesRegex(RefusedData, 'changed since'):
            evaluate.load(self.saved('b.json.gz', changed))
        (self.folder / 'c.json.gz').write_bytes(path.read_bytes()[:40])
        with self.assertRaises(RefusedData):
            evaluate.load(self.folder / 'c.json.gz')

    def test_a_baseline_is_recorded_once_by_hand_and_not_by_ci(self):
        good, other = self.saved('a.json.gz', measurement(item('1', ['橋']))), self.saved('b.json.gz', measurement(item('1', ['x'])))
        with mock.patch.dict(os.environ, {'CI': 'true'}):
            self.assertEqual(self.run_cli('baseline', 'previous', good)[0], 4)
        self.assertEqual(self.run_cli('compare', good, '--baseline', 'previous')[0], 3)
        self.assertEqual(self.run_cli('baseline', 'previous', good)[0], 0)
        self.assertEqual(self.run_cli('baseline', 'previous', other)[0], 4)
        self.assertEqual(evaluate.load(evaluate.baseline('previous')), evaluate.load(good))
        failed = self.saved('c.json.gz', measurement(item('1', None)))
        self.assertEqual(self.run_cli('baseline', 'failed', failed)[0], 3)
        self.assertEqual(self.run_cli('baseline', '../out', good)[0], 3)

    def test_commands_and_exit_codes(self):
        good, bad = self.saved('a.json.gz', measurement(item('1', ['橋']))), self.saved('b.json.gz', measurement(item('1', ['葉し', '橋'])))
        self.assertEqual(self.run_cli('baseline', 'previous', good)[0], 0)
        self.assertEqual(self.run_cli('compare', good, '--baseline', 'previous')[0], 0)
        code, out, _ = self.run_cli('compare', bad, '--baseline', 'previous', '--json')
        self.assertEqual((code, json.loads(out)['passed']), (1, False))
        page, data = self.folder / 'r.html', self.folder / 'r.json'
        self.assertEqual(self.run_cli('report', bad, '--baseline', 'previous', '--output', page)[0], 0)
        self.assertEqual(self.run_cli('report', bad, '--format', 'json', '--output', data)[0], 0)
        self.assertIn('葉し', page.read_text())
        self.assertEqual(json.loads(data.read_text())['metrics']['open']['inputs'], 1)
        self.assertEqual(self.run_cli('report', bad, '--output', page)[0], 4)

    def test_a_page_does_not_run_what_is_in_it(self):
        value = measurement(item('1', ['<script>alert(1)</script>']), environment={'system': '<b>'})
        result = evaluate.compare(measurement(item('1', ['橋'])), value)
        page = report.page(value, evaluate.metrics(value), result)
        self.assertNotIn('<script', page)
        self.assertNotIn('<b>', page)
        self.assertIn('&lt;script&gt;', page)


class DatasetTests(unittest.TestCase):
    def test_the_dataset_is_what_it_was(self):
        records, described = evaluate.dataset('benchmark-v1')
        self.assertEqual((len(records), described['name']), (1000, 'benchmark-v1'))
        with self.assertRaisesRegex(RefusedData, 'no such dataset'):
            evaluate.dataset('other')
        with mock.patch.object(evaluate.generate, 'generate', return_value=(records, {'inputs_sha256': 'other'})), self.assertRaisesRegex(RefusedData, 'new name'):
            evaluate.dataset('benchmark-v1')

    def test_measuring_a_run(self):
        records = [{'id': '1', 'reading': 'はし', 'category': 'general', 'family': 'f', 'split': 'train', 'prefix_of': None, 'accepted': ['橋']},
                   {'id': '2', 'reading': 'はし', 'category': 'general', 'family': 'f', 'split': 'holdout', 'prefix_of': '1', 'accepted': []}]
        see = lambda stage, surfaces, mode='conversion', limit=30, **more: {'stage': stage, 'mode': mode, 'limit': limit, 'candidates': [{'reading': 'はし', 'surface': surface, 'origin': 'made-up'} for surface in surfaces], **more}
        with Store.in_memory() as store, mock.patch.object(evaluate, 'dataset', return_value=(records, {'name': 'small'})):
            source, _ = store.add_source('made up', '0' * 64, kind='synthetic', license='MIT', origin='test', publishable=True)
            store.add_inputs(source, [{name: part for name, part in record.items() if name != 'accepted'} for record in records])
            store.add_record(source, '1', 0, kind='accepted', category='general', reading='はし', surface='橋', original='{}')
            store.add_record(source, 'h', 0, kind='held', category='general', reading='はし', surface='橋し', original='{}')
            store.add_review('r1', 'はし', '葉し', 'approved', 'invalid', reviewer='a', reason='made up')
            store.add_review('r2', 'はし', '端', 'approved', 'valid', reviewer='a', reason='made up')
            store.add_review('r3', 'はし', 'ハシ', 'approved', 'low_quality', reviewer='a', reason='made up')
            store.start_run('run-1', {name: name for name in FINGERPRINTS})
            store.add_answer('run-1', '1', observations=[see('presented', ['葉し', '橋']), see('presented', ['橋', '端'], limit=100), see('ranked', ['橋'], mode='diagnostic', milliseconds=5.0)])
            with self.assertRaisesRegex(RefusedData, '1 of the 2 inputs'):
                evaluate.measure(store, 'run-1', 'small')
            store.add_answer('run-1', '2', observations=[], error='made up')
            store.finish_run('run-1', 'finished')
            value = evaluate.measure(store, 'run-1', 'small')
        self.assertEqual(value['labels'], {'right': [['はし', '橋'], ['はし', '端']], 'wrong': [['はし', '葉し']], 'contains': [], 'other': [['はし', 'ハシ', 'low_quality']]})
        # Asked twice: the longer list is what the app ended up with.
        self.assertEqual([value['inputs'][0]['words'][word] for word in value['inputs'][0]['lists']['conversion/presented']], ['橋', '端'])
        self.assertEqual((value['inputs'][0]['milliseconds'], value['inputs'][1]['failed']), (5.0, True))
        self.assertEqual(value['fingerprints']['commit'], 'commit')
        with self.assertRaisesRegex(RefusedData, 'no baseline'), mock.patch.dict(os.environ):
            os.environ.pop('CI', None)
            evaluate.record(value, 'x')


if __name__ == '__main__':
    unittest.main()
