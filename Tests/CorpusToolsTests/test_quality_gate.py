import contextlib
import copy
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import cli, evaluate, gate  # noqa: E402
from ime_quality.errors import RefusedData, UnsafePath  # noqa: E402
from ime_quality.probe import ProbeFailed  # noqa: E402

COMMITTED = gate.FOLDER
DATASET = evaluate.dataset('benchmark-v1')


def setUpModule():
    # Made and compared once, instead of a second for every test.
    patched = mock.patch.object(evaluate, 'dataset', return_value=DATASET)
    patched.start()
    unittest.addModuleCleanup(patched.stop)


class MadeUpApp:
    """Shows what the engine gave, as the committed file expects it, unless `change` says otherwise."""

    def __init__(self, change=lambda identity, words: words):
        self.expected = {item['id']: item for item in evaluate.load(COMMITTED / 'expected.json')['inputs']}
        self.change = change

    def ask(self, identity, *, keys=None, reading=None, modes, limit):
        item = self.expected[identity]
        observations = []
        for place, seen in item['lists'].items():
            mode, stage = place.split('/')
            words = [item['words'][word] for word in seen]
            words = self.change(identity, words) if stage == 'presented' else words
            seen = {'error': 'no answer', 'candidates': []} if words is None else {'candidates': [{'reading': item['reading'], 'surface': word, 'origin': 'made-up'} for word in words]}
            observations.append({'stage': stage, 'mode': mode, 'limit': 60, **seen})
        return {'id': identity, 'reading': item['reading'], 'unfinished': '', 'observations': observations}

    def close(self):
        pass


class GateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.expected = evaluate.load(COMMITTED / 'expected.json')
        cls.judge = staticmethod(evaluate.Judge(cls.expected['labels']))

    def check(self, change=lambda identity, words: words):
        return gate.check(lambda: MadeUpApp(change))[1]

    def item(self, test):
        return next(item for item in self.expected['inputs'] if test(item))

    def test_as_expected(self):
        result = self.check()
        self.assertTrue(result['passed'], result['regressions'])
        self.assertEqual(result['conditions']['changed'], [])

    def test_a_wrong_one_that_comes_back(self):
        reading, surface = next(row for row in self.expected['labels']['wrong'] if any(item['reading'] == row[0] for item in self.expected['inputs']))
        item = self.item(lambda item: item['reading'] == reading)
        result = self.check(lambda identity, words: [*words[:1], surface, *words[1:]] if identity == item['id'] else words)
        self.assertFalse(result['passed'])
        self.assertIn(surface, {row['surface'] for row in result['differences']['wrong_again']})

    def test_a_right_one_that_is_gone_or_lower(self):
        item = self.item(lambda item: item['answers'] and item['words'][item['lists']['conversion/presented'][0]] in item['answers'])
        for change, name in ((lambda words: words[1:], 'right_lost'), (lambda words: [*words[1:9], words[0], *words[9:]], 'right_lower')):
            with self.subTest(name):
                result = self.check(lambda identity, words: change(words) if identity == item['id'] else words)
                self.assertFalse(result['passed'])
                self.assertEqual({row['id'] for row in result['differences'][name]}, {item['id']})

    def test_fewer_or_no_candidates(self):
        item = self.item(lambda item: not item['answers'] and len(item['lists']['conversion/presented']) > 8 and not any(self.judge(item, word) == 'right' for word in item['words']))
        for count, name in ((3, 'short'), (0, 'empty')):
            with self.subTest(name):
                result = self.check(lambda identity, words: words[:count] if identity == item['id'] else words)
                self.assertTrue(any(name in reason for reason in result['regressions']), result['regressions'])

    def test_labels_cannot_just_be_deleted(self):
        old, new = self.expected, copy.deepcopy(self.expected)
        gone = new['labels']['wrong'].pop()
        result = gate.judge(old, new)
        self.assertFalse(result['passed'])
        self.assertIn(gone[1], ' '.join(result['regressions']))
        new['labels']['right'].append(gone)
        self.assertTrue(gate.judge(old, new)['passed'])
        new = copy.deepcopy(old)
        new['labels']['right'].pop()
        self.assertFalse(gate.judge(old, new)['passed'])

    def test_no_answer_is_no_success(self):
        with self.assertRaisesRegex(RefusedData, 'nothing was checked'):
            self.check(lambda identity, words: None if identity == self.expected['inputs'][0]['id'] else words)

        def missing():
            raise ProbeFailed('not built')
        with self.assertRaises(Exception) as caught:
            gate.check(missing)
        self.assertNotEqual(getattr(caught.exception, 'exit_code', 0), 0)
        with mock.patch('ime_quality.probe.BINARY', Path('/nowhere/QualityProbe')), contextlib.redirect_stderr(io.StringIO()):
            self.assertNotIn(cli.main(['gate']), (0, None))

    def test_nothing_held_out_and_only_generated_input(self):
        about, found = gate._read(COMMITTED / 'engine.jsonl')
        records = {record['id']: record for record in evaluate.dataset(about['dataset'])[0]}
        self.assertEqual(len(found), gate.INPUTS)
        self.assertEqual({records[name]['split'] for name in found} - {'train', 'development'}, set())
        self.assertEqual({records[name]['unfinished'] for name in found}, {''})
        wrong = sum(any(self.judge({'reading': records[name]['reading'], 'answers': []}, word) == 'wrong' for word in words) for name, words in found.items())
        self.assertGreater(wrong, 50)


class FileTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve() / 'gate'
        shutil.copytree(COMMITTED, self.folder)
        patched = mock.patch.object(gate, 'FOLDER', self.folder)
        patched.start()
        self.addCleanup(patched.stop)

    def test_files_that_are_missing_or_changed(self):
        answers, expected = self.folder / 'engine.jsonl', self.folder / 'expected.json'
        lines = answers.read_text().splitlines()
        held = next(record for record in evaluate.dataset('benchmark-v1')[0] if record['split'] == 'holdout')
        other = json.dumps({'id': held['id'], 'reading': held['reading'], 'candidates': ['x']})
        for text in ('', lines[0], '\n'.join(lines + ['{']), '\n'.join(lines + [lines[1]]), '\n'.join(lines + [other]), '\n'.join(lines + ['{"id":"typed","reading":"x","candidates":["x"]}'])):
            answers.write_text(text)
            with self.assertRaises(RefusedData):
                gate.check(MadeUpApp)
        # One less is another question.
        answers.write_text('\n'.join(lines[:-1]))
        with self.assertRaisesRegex(RefusedData, 'not comparable'):
            gate.check(MadeUpApp)
        answers.write_text('\n'.join(lines))
        expected.write_text(expected.read_text().replace('"answers":[', '"answers":["x",', 1))
        with self.assertRaisesRegex(RefusedData, 'changed since'):
            gate.check(MadeUpApp)
        expected.unlink()
        with self.assertRaises(RefusedData):
            gate.check(MadeUpApp)

    def test_ci_does_not_record(self):
        with mock.patch.dict(os.environ, {'CI': 'true'}), self.assertRaises(UnsafePath):
            gate.record(None, 'run', 'benchmark-v1')

    def test_measuring_without_an_engine_fails(self):
        script = self.folder / 'Scripts/test-quality.sh'
        script.parent.mkdir()
        shutil.copy(ROOT / 'Scripts/test-quality.sh', script)
        done = subprocess.run([script], capture_output=True, text=True)
        self.assertEqual(done.returncode, 6)
        self.assertIn('Nothing was measured', done.stderr)


if __name__ == '__main__':
    unittest.main()
