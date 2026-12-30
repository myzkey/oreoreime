import contextlib
import io
import json
from pathlib import Path
import sys
import tempfile
import threading
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import cli, collect, fingerprints, generate, importers  # noqa: E402
from ime_quality.collect import Options, Stopped  # noqa: E402
from ime_quality.errors import RefusedData  # noqa: E402
from ime_quality.model import FINGERPRINTS  # noqa: E402
from ime_quality.probe import ProbeFailed  # noqa: E402
from ime_quality.store import Store  # noqa: E402
from ime_quality.validate import problems  # noqa: E402

PRINTS = {name: name for name in FINGERPRINTS}
SEEN = 'SELECT input,stage,mode,retrieval_limit,returned,rank,surface,origin FROM retrievals LEFT JOIN observations ON retrieval=id ORDER BY 1,2,3,4,6'


class MadeUpProbe:
    """Answers as the probe does. `trouble` gets every request first."""
    started = 0

    def __init__(self, by_keys, trouble=lambda identity: None):
        type(self).started += 1
        self.by_keys, self.trouble, self.closed = by_keys, trouble, False

    def ask(self, identity, *, keys=None, reading=None, modes, limit):
        assert not self.closed
        wrong = self.trouble(identity)
        item = self.by_keys[identity]
        error = {'error': wrong} if wrong else {}
        # The app adds to what the engine gave: more than was asked for.
        lists = {'ranked': limit, 'presented': limit + 1}
        observations = [{'stage': stage, 'mode': mode, 'limit': limit, 'candidates': [] if wrong else [{'reading': item['reading'], 'surface': f'{item["reading"]}{index}', 'origin': 'made-up'} for index in range(count)], **error}
                        for mode in modes for stage, count in lists.items()] if item['reading'] else []
        return {'id': identity, 'reading': item['reading'], 'unfinished': item['unfinished'], 'observations': observations}

    def close(self):
        self.closed = True


class CollectTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.records, cls.manifest = generate.generate(40, 42, True)

    def setUp(self):
        self.store = self.prepared()
        MadeUpProbe.started = 0
        self.options = Options(limit=3, modes=('conversion',), retries=1)

    def prepared(self):
        store = Store.in_memory()
        self.addCleanup(store.close)
        fields = ('id', 'reading', 'category', 'family', 'typed_keys', 'seed', 'unfinished', 'prefix_of', 'split', 'roots')
        source, _ = store.add_source('made up', '0' * 64, kind='synthetic', license='MIT', origin='test', publishable=True)
        store.add_inputs(source, ({name: record[name] for name in fields} for record in self.records))
        return store

    def run_id(self, store=None, prints=PRINTS, **options):
        store = store or self.store
        return collect.open_run(store, prints, **{'resume': False, 'again': False, 'seed': 42, 'manifest': store.add_manifest('run', {'inputs': len(self.records)}), **options})

    def collect(self, run, trouble=lambda identity: None, store=None, options=None, **more):
        by_keys = {record['id']: record for record in self.records}
        return collect.collect(store or self.store, run, self.records, options or self.options, lambda: MadeUpProbe(by_keys, trouble), **more)

    def status(self, run):
        return self.store.db.execute('SELECT status FROM runs WHERE id=?', (run,)).fetchone()[0]

    def errors(self):
        return [item for item in problems(self.store) if item.severity == 'error']

    def test_everything_is_kept(self):
        run = self.run_id()
        self.assertEqual(self.collect(run), {'asked': 40, 'failed': 0, 'known': 0})
        result = collect.summary(self.store, run)
        self.assertEqual((result['status'], result['inputs'], result['failed'], self.errors()), ('finished', 40, 0, []))
        self.assertEqual({(row['stage'], row['requests'], row['candidates']) for row in result['requests']}, {('ranked', 40, 120), ('presented', 40, 160)})
        self.assertEqual(sum(row['inputs'] for row in result['categories']), 40)

    def test_an_interrupted_run_ends_up_the_same(self):
        whole = self.prepared()
        self.collect(self.run_id(whole), store=whole)
        for failure, status in ((KeyboardInterrupt(), 'cancelled'), (OSError('full'), 'failed')):
            with self.subTest(status):
                self.store = self.prepared()
                run = self.run_id()

                def progress(count, *_):
                    if count == 17:
                        raise failure
                with self.assertRaises(type(failure)):
                    self.collect(run, progress=progress)
                self.assertEqual((self.status(run), collect.summary(self.store, run)['inputs'], self.errors()), (status, 17, []))
                self.assertEqual(self.run_id(resume=True), run)
                self.assertEqual(self.collect(run), {'asked': 23, 'failed': 0, 'known': 17})
                self.assertEqual([tuple(row) for row in self.store.db.execute(SEEN)], [tuple(row) for row in whole.db.execute(SEEN)])
                self.assertEqual(self.errors(), [])

    def test_an_answer_is_kept_whole_or_not_at_all(self):
        run = self.run_id()
        with mock.patch.object(Store, 'add_retrieval', side_effect=[True, OSError('full')]), self.assertRaises(OSError):
            self.collect(run)
        self.assertEqual((self.store.counts()['retrievals'], self.store.counts()['collected']), (0, 0))

    def test_a_probe_that_ends_is_started_again(self):
        times = {}

        def trouble(identity):
            times[identity] = times.get(identity, 0) + 1
            if identity == self.records[5]['id'] and times[identity] == 1:
                raise ProbeFailed('it ended')
        run = self.run_id()
        self.assertEqual(self.collect(run, trouble)['failed'], 0)
        self.assertEqual((MadeUpProbe.started, times[self.records[5]['id']]), (2, 2))

    def test_what_failed_is_noted_and_asked_again(self):
        bad = {self.records[3]['id']: 'the engine said no', self.records[20]['id']: 'the engine said no'}
        run = self.run_id()
        self.assertEqual(self.collect(run, bad.get)['failed'], 2)
        result = collect.summary(self.store, run)
        self.assertEqual((self.status(run), result['failed'], result['errors'], self.errors()), ('finished', 2, {'the engine said no': 2}, []))
        self.run_id(resume=True)
        self.assertEqual(self.collect(run), {'asked': 2, 'failed': 0, 'known': 38})
        self.assertEqual((collect.summary(self.store, run)['errors'], self.errors()), ({}, []))
        self.assertEqual({row[0] for row in self.store.db.execute('SELECT attempts FROM collected')}, {1, 2})

    def test_a_dead_engine_ends_the_run(self):
        def trouble(identity):
            raise ProbeFailed('no engine')
        run = self.run_id()
        with self.assertRaisesRegex(Stopped, 'no engine.*--resume'):
            self.collect(run, trouble)
        self.assertEqual((self.status(run), collect.summary(self.store, run)['failed']), ('failed', collect.GIVE_UP_AFTER))

    def test_another_reading_than_expected_ends_the_run(self):
        run, record = self.run_id(), self.records[0]
        by_keys = {item['id']: {**item, 'reading': 'ちがう'} if item is record else item for item in self.records}
        with self.assertRaisesRegex(RefusedData, 'instead of'):
            collect.collect(self.store, run, self.records, self.options, lambda: MadeUpProbe(by_keys))
        self.assertEqual(self.store.counts()['collected'], 0)

    def test_only_the_wanted_stages_are_kept(self):
        self.collect(self.run_id(), options=Options(limit=3, modes=('suggestion',), stages=('presented',)))
        self.assertEqual([tuple(row) for row in self.store.db.execute('SELECT DISTINCT stage,mode FROM retrievals')], [('presented', 'suggestion')])

    def test_several_at_once_see_the_same(self):
        other = self.prepared()
        self.collect(self.run_id())
        self.collect(self.run_id(other), store=other, options=Options(limit=3, modes=('conversion',), jobs=4))
        self.assertEqual([tuple(row) for row in self.store.db.execute(SEEN)], [tuple(row) for row in other.db.execute(SEEN)])
        self.assertFalse([thread for thread in threading.enumerate() if thread.daemon and 'work' in thread.name])

    def test_runs_are_told_apart(self):
        run = self.run_id()
        with self.assertRaisesRegex(RefusedData, '--resume'):
            self.run_id()
        again = self.run_id(again=True)
        self.assertEqual((again, self.run_id(resume=True)), (run + '-2', run + '-2'))
        for name in FINGERPRINTS:
            with self.assertRaisesRegex(RefusedData, f'{name} changed'):
                self.run_id(prints={**PRINTS, name: 'new'}, resume=True)
        self.assertNotIn(self.run_id(prints={**PRINTS, 'model': 'new'}), (run, again))

    def test_a_finished_run_that_lacks_inputs_is_found(self):
        run = self.run_id()
        self.collect(run)
        self.store.db.execute('PRAGMA foreign_keys=OFF')
        self.store.db.execute('DELETE FROM collected WHERE input=?', (self.records[0]['id'],))
        self.assertEqual([item.code for item in self.errors()], ['incomplete', 'incomplete'])

    def test_options(self):
        for wrong in ({'limit': 0}, {'limit': 101}, {'jobs': 0}, {'jobs': 5}, {'retries': -1}, {'modes': ()}, {'stages': ('other',)}, {'splits': ('other',)}):
            with self.assertRaises(RefusedData, msg=wrong):
                Options(**wrong)
        self.assertEqual(Options(jobs=2, retries=5).shaping, Options().shaping)
        self.assertNotEqual(Options(limit=99).shaping, Options().shaping)


class CommandTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()
        self.database, self.input = self.folder / 'q.sqlite3', self.folder / 'i.jsonl'
        records, manifest = generate.generate(30, 42, True)
        importers.write_inputs(self.input, records, manifest)
        by_keys = {record['id']: record for record in records}
        self.engine = [({name: name for name in ('engine', 'model', 'dictionary', 'profile')}, {})]
        self.trouble = {}
        for name, value in (('fingerprints.engine', lambda: self.engine.pop(0) if len(self.engine) > 1 else self.engine[0]), ('fingerprints.commit', lambda: 'c'),
                            ('Probe', lambda timeout: MadeUpProbe(by_keys, self.trouble.get))):
            patch = mock.patch(f'ime_quality.cli.{name}', value)
            patch.start()
            self.addCleanup(patch.stop)
        self.say('init')

    def say(self, *arguments):
        output, errors = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(errors):
            code = cli.main([*map(str, arguments), '--database', str(self.database), '--json'])
        return code, output.getvalue(), errors.getvalue()

    def test_from_file_to_summary(self):
        code, output, _ = self.say('collect', '--input', self.input, '--limit', 5, '--split', 'train')
        result = json.loads(output)
        self.assertEqual((code, result['status'], result['failed']), (0, 'finished', 0))
        self.assertLess(result['inputs'], 30)
        self.assertEqual(self.say('validate')[0], 0)
        self.assertEqual(json.loads(self.say('runs')[1])['runs'][0]['inputs'], result['inputs'])
        self.assertEqual(json.loads(self.say('runs', result['run'])[1]), result)
        self.assertEqual(self.say('collect', '--input', self.input, '--limit', 5, '--split', 'train')[0], 3)

    def test_failures_show_in_the_exit_code(self):
        self.trouble[json.loads(self.input.read_text().splitlines()[4])['id']] = 'no'
        self.assertEqual(self.say('collect', '--input', self.input)[0], 1)
        self.trouble.clear()
        self.assertEqual(self.say('collect', '--input', self.input, '--resume')[0], 0)

    def test_an_engine_that_changes_meanwhile_spoils_the_run(self):
        self.engine.append(({**self.engine[0][0], 'model': 'new'}, {}))
        code, _, errors = self.say('collect', '--input', self.input)
        self.assertEqual((code, 'changed in the meantime' in errors), (3, True))
        self.assertEqual(json.loads(self.say('runs')[1])['runs'][0]['status'], 'failed')

    def test_only_one_collects_at_a_time(self):
        with collect._alone(self.database):
            code, _, errors = self.say('collect', '--input', self.input)
        self.assertEqual((code, 'something else' in errors), (3, True))


class FingerprintTests(unittest.TestCase):
    def test_a_folder_depends_on_names_and_contents(self):
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            with self.assertRaises(ProbeFailed):
                fingerprints._folder(folder)
            (folder / 'a').write_text('1')
            first = fingerprints._folder(folder)
            (folder / 'Licenses').mkdir()
            (folder / 'Licenses/MIT').write_text('x')
            self.assertEqual(fingerprints._folder(folder), first)
            (folder / 'a').write_text('2')
            self.assertNotEqual(fingerprints._folder(folder), first)

    @unittest.skipUnless(fingerprints.ENGINE.is_file() and fingerprints.BINARY.is_file(), 'the engine is not built')
    def test_the_engine_is_described_without_paths_of_this_computer(self):
        prints, details = fingerprints.engine()
        self.assertEqual(set(prints), {'engine', 'model', 'dictionary', 'profile'})
        self.assertNotIn(str(Path.home()), json.dumps(details))


if __name__ == '__main__':
    unittest.main()
