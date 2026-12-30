import csv
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import classify, cli, export, review  # noqa: E402
from ime_quality.errors import RefusedData, UnsafePath  # noqa: E402
from ime_quality.model import FINGERPRINTS  # noqa: E402
from ime_quality.store import Store  # noqa: E402
from ime_quality.validate import problems  # noqa: E402

PRINTS = {name: name for name in FINGERPRINTS}
INPUTS = [('i1', 'でーた', 'train', ['データ', 'デー多', 'デー田']), ('i2', 'さーばー', 'development', ['サーバー', 'サー馬ー']), ('i3', 'えんじん', 'train', ['エンジン', '猿人'])]
LABELS = {'デー多': 'invalid', 'デー田': 'invalid', 'サー馬ー': 'invalid', '猿人': 'low_quality', 'エンジン': 'valid', 'サーバー': 'valid', 'データ': 'valid'}


class Prepared(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()
        self.store = self.prepared()

    def prepared(self, name='made up', publishable=True):
        store = Store.in_memory()
        self.addCleanup(store.close)
        source, _ = store.add_source(name, '0' * 64, kind='synthetic', license='MIT', origin='test', publishable=publishable)
        store.add_inputs(source, [{'id': identity, 'reading': reading, 'category': 'loanword', 'family': identity, 'split': split} for identity, reading, split, _ in INPUTS])
        store.add_record(source, 'i1', 0, kind='accepted', category='c', reading='でーた', surface='データ', original='{}')
        store.add_record(source, 'h1', 0, kind='held', category='c', reading='さーばー', surface='サー場ー', original='{}')
        store.start_run('r', PRINTS)
        for identity, reading, _, surfaces in INPUTS:
            store.add_retrieval('r', identity, 'presented', 'conversion', 30, candidates=[{'reading': reading, 'surface': surface, 'origin': 'search'} for surface in surfaces])
            for surface in surfaces:
                self.propose(store, reading, surface, LABELS[surface])
        return store

    def propose(self, store, reading, surface, label, version='1'):
        return store.add_proposal(reading, surface, label, proposer='rules', version=version, reason='rule', evidence={'a': 1}, origins='search')

    def row(self, surface, store=None, **options):
        return next(row for row in review.waiting(store or self.store, 'r', **options) if row['surface'] == surface)

    def decide(self, surface, answer='approve', store=None, **more):
        return review.decide(store or self.store, self.row(surface, store), answer, reviewer='tester', **more)

    def pending(self, **options):
        return [row['surface'] for row in review.waiting(self.store, 'r', **options)]

    def errors(self, store=None):
        return [item for item in problems(store or self.store) if item.severity == 'error']


class DecisionTests(Prepared):
    def test_what_is_shown(self):
        row = self.row('デー多')
        self.assertEqual((row['right'], row['rank'], row['inputs'], row['seen_in'], row['input_kinds'], row['after']), (['データ'], 2, 1, ['conversion/presented'], ['loanword'], ''))
        self.assertEqual(self.pending()[:3], ['猿人', 'サー馬ー', 'デー多'])
        self.assertEqual(self.pending(sort='reading', label='invalid'), ['サー馬ー', 'デー多', 'デー田'])

    def test_each_answer(self):
        self.decide('デー多', scope='everywhere')
        self.decide('サー馬ー', 'relabel', label='low_quality', scope='ranking', reason='rare')
        self.decide('猿人', 'reject', reason='a real word')
        self.decide('エンジン', 'abstain', reason='not sure')
        self.assertEqual([self.store.approved(*key) for key in (('でーた', 'デー多'), ('さーばー', 'サー馬ー'), ('えんじん', '猿人'), ('えんじん', 'エンジン'))], ['invalid', 'low_quality', None, None])
        self.assertEqual(sorted(self.pending()), ['サーバー', 'データ', 'デー田'])
        self.assertEqual((self.pending(status='rejected'), self.pending(status='abstained')), (['猿人'], ['エンジン']))
        self.assertEqual(self.errors(), [])

    def test_what_is_refused(self):
        for surface, answer, more in (('デー多', 'relabel', {'reason': 'x'}), ('デー多', 'relabel', {'label': 'invalid', 'reason': 'x'}), ('デー多', 'relabel', {'label': 'valid'}), ('デー多', 'reject', {}),
                                      ('デー多', 'approve', {'label': 'valid'}), ('デー多', 'approve', {'scope': 'all'}), ('エンジン', 'approve', {'scope': 'everywhere'}), ('デー多', 'maybe', {}),
                                      ('データ', 'relabel', {'label': 'invalid', 'reason': 'x'})):
            with self.subTest((surface, answer, more)), self.assertRaises(RefusedData):
                self.decide(surface, answer, **more)
        with self.assertRaisesRegex(RefusedData, 'set aside'):
            self.store.add_review('1', 'さーばー', 'サー場ー', 'approved', 'invalid', reviewer='tester', reason='x')
        self.assertEqual(self.store.counts()['reviews'], 0)

    def test_the_same_answer_counts_once_and_another_is_a_conflict(self):
        row = self.row('デー多')
        self.assertEqual([review.decide(self.store, row, 'approve', reviewer='tester') for _ in range(2)], [True, False])
        with self.assertRaisesRegex(RefusedData, 'in the meantime'):
            review.decide(self.store, row, 'reject', reviewer='other', reason='no')
        old = self.row('デー田')
        self.propose(self.store, 'でーた', 'デー田', 'low_quality', '2')
        with self.assertRaisesRegex(RefusedData, 'newer proposal'):
            review.decide(self.store, old, 'approve', reviewer='tester')

    def test_taking_back(self):
        row = self.row('デー多')
        review.decide(self.store, row, 'approve', reviewer='tester', scope='everywhere')
        identity = review.last(self.store, 'でーた', 'デー多')
        review.withdraw(self.store, identity, reviewer='tester', reason='too quick')
        self.assertIsNone(self.store.approved('でーた', 'デー多'))
        self.assertIn('デー多', self.pending())
        # An old table does not bring the decision back.
        self.assertFalse(review.decide(self.store, row, 'approve', reviewer='tester', scope='everywhere'))
        self.assertIsNone(self.store.approved('でーた', 'デー多'))
        self.decide('デー多')
        self.assertEqual([item['decision'] for item in review.history(self.store, 'でーた', 'デー多')], ['approved', 'withdrawn', 'approved'])
        with self.assertRaisesRegex(RefusedData, 'not the newest'):
            review.withdraw(self.store, identity, reviewer='tester', reason='again')

    def test_a_rejected_label_stays_rejected_in_a_new_version(self):
        self.decide('デー多', 'reject', reason='a brand')
        self.propose(self.store, 'でーた', 'デー多', 'invalid', '2')
        self.assertNotIn('デー多', self.pending())
        self.propose(self.store, 'でーた', 'デー多', 'low_quality', '3')
        self.assertIn('デー多', self.pending())


class TableTests(Prepared):
    def table(self, **answers):
        path = self.folder / 'r.tsv'
        path.unlink(missing_ok=True)
        review.write_table(path, review.waiting(self.store, 'r'))
        rows = list(csv.DictReader(io.StringIO(path.read_text()), delimiter='\t'))
        for row in rows:
            row.update(answers.get(row['surface'], {}))
        return path, rows

    def write(self, path, rows, bom=''):
        stream = io.StringIO()
        table = csv.DictWriter(stream, review.COLUMNS, delimiter='\t')
        table.writeheader()
        table.writerows(rows)
        path.write_text(bom + stream.getvalue(), newline='')
        return path

    def test_there_and_back(self):
        path = self.write(*self.table(デー多={'decision': 'approve', 'scope': 'everywhere'}, 猿人={'decision': 'reject', 'reason': 'a real word'}), bom='\ufeff')
        self.assertEqual([review.read_table(self.store, path, 'tester') for _ in range(2)], [{'added': 2, 'known': 0, 'empty': 5}, {'added': 0, 'known': 2, 'empty': 5}])
        self.assertEqual(self.store.approved('でーた', 'デー多'), 'invalid')

    def test_all_or_nothing(self):
        good = {'decision': 'approve'}
        for wrong in ({'decision': 'yes'}, {'decision': 'reject'}, {'label': 'valid'}, {'decision': 'approve', 'scope': 'all'}, {'decision': 'approve', 'surface': '別'}, {'decision': 'approve', 'proposed': 'valid'}, {'decision': 'approve', 'proposal': 'x'}):
            with self.subTest(wrong), self.assertRaisesRegex(RefusedData, 'line'):
                review.read_table(self.store, self.write(*self.table(サー馬ー=good, デー田=wrong)), 'tester')
            self.assertEqual(self.store.counts()['reviews'], 0)
        path, rows = self.table(サー馬ー=good)
        with self.assertRaisesRegex(RefusedData, 'twice'):
            review.read_table(self.store, self.write(path, [*rows, *(row for row in rows if row['decision'])]), 'tester')
        path.write_text('a\tb\n')
        with self.assertRaises(RefusedData):
            review.read_table(self.store, path, 'tester')
        self.assertEqual(self.store.counts()['reviews'], 0)


class OneByOneTests(Prepared):
    def go(self, *answers, scope=None):
        waiting, said = iter(answers), []

        def ask(prompt):
            try:
                return next(waiting)
            except StopIteration:
                raise EOFError from None
        return review.one_by_one(self.store, review.waiting(self.store, 'r', sort='impact'), reviewer='tester', scope=scope, ask=ask, say=said.append), '\n'.join(said)

    def test_a_session(self):
        # 猿人 (skipped), サー馬ー, デー多, デー田 …
        counts, said = self.go('s', 'a', '1', '?', 'l', 'low_quality', '', 'odd', 'r', '', 'r', 'fine', 'q')
        self.assertEqual(counts, {'decided': 3, 'skipped': 1, 'undone': 0})
        self.assertIn('needs a reason', said)
        rows = {row['key_surface']: (row['decision'], row['label'], row['scope']) for row in self.store.db.execute('SELECT * FROM reviews')}
        self.assertEqual(rows['サー馬ー'], ('approved', 'invalid', 'everywhere'))
        self.assertEqual(rows['デー多'], ('approved', 'low_quality', None))
        self.assertEqual(len(rows), 3)

    def test_undo(self):
        counts, _ = self.go('a', 'z', 'z', 'a', scope='suggestions')
        self.assertEqual(counts, {'decided': 1, 'skipped': 0, 'undone': 1})
        self.assertEqual([row[0] for row in self.store.db.execute('SELECT decision FROM reviews ORDER BY sequence')], ['approved', 'withdrawn', 'approved'])
        self.assertEqual(self.store.approved('えんじん', '猿人'), 'low_quality')


class ExportTests(Prepared):
    def decided(self, store=None):
        self.decide('デー多', store=store, scope='everywhere')
        self.decide('サー馬ー', store=store)
        self.decide('エンジン', store=store)
        self.decide('猿人', 'reject', store=store, reason='a real word')
        self.decide('デー田', 'abstain', store=store, reason='hm')

    def test_only_what_people_approved(self):
        self.decided()
        manifest = export.export(self.store, self.folder / 'out')
        lines, again = export.read(self.folder / 'out')
        self.assertEqual(again, manifest)
        self.assertEqual([(line['surface'], line['label'], line['scope']) for line in lines['labels.train.jsonl']], [('エンジン', 'valid', None), ('デー多', 'invalid', 'everywhere')])
        self.assertEqual([line['surface'] for line in lines['labels.development.jsonl']], ['サー馬ー'])
        self.assertEqual({(line['surface'], line['kind']) for line in lines['protected.jsonl']}, {('データ', 'accepted'), ('サー場ー', 'held')})
        self.assertEqual((manifest['scopes'], manifest['left_out'], manifest['sources'][0]['license']), ({'everywhere': 1, 'undecided': 1}, {}, 'MIT'))

    def test_the_same_again_but_never_over_something(self):
        self.decided()
        first = export.contents(self.store)
        self.assertEqual(export.contents(self.store), first)
        export.export(self.store, self.folder / 'out')
        with self.assertRaises(UnsafePath):
            export.export(self.store, self.folder / 'out')
        self.assertEqual([path.name for path in self.folder.iterdir()], ['out'])
        with self.assertRaises(UnsafePath):
            export.export(self.store, ROOT / 'docs/out')

    def test_and_back(self):
        self.decided()
        export.export(self.store, self.folder / 'out')
        other = self.prepared()
        self.assertEqual([export.import_labels(other, self.folder / 'out')['added'] for _ in range(2)], [3, 0])
        self.assertEqual(export.contents(other), export.contents(self.store))
        self.assertEqual(self.errors(other), [])
        self.assertEqual(export.import_labels(self.store, self.folder / 'out')['added'], 0)

    def test_a_different_decision_here_is_not_overruled(self):
        self.decided()
        export.export(self.store, self.folder / 'out')
        other = self.prepared()
        self.decide('サー馬ー', 'relabel', store=other, label='context_dependent', reason='a horse')
        with self.assertRaisesRegex(RefusedData, 'decided otherwise'):
            export.import_labels(other, self.folder / 'out')
        self.assertEqual(other.counts()['reviews'], 1)

    def test_changed_files_are_refused(self):
        self.decided()
        for change in ('labels', 'manifest', 'missing'):
            folder = self.folder / change
            export.export(self.store, folder)
            if change == 'labels':
                path = folder / 'labels.train.jsonl'
                path.write_text(path.read_text().replace('デー多', 'データ'))
            elif change == 'manifest':
                content = json.loads((folder / 'manifest.json').read_text())
                (folder / 'manifest.json').write_text(json.dumps({**content, 'labels': {}}))
            else:
                (folder / 'protected.jsonl').unlink()
            other = self.prepared()
            with self.subTest(change), self.assertRaises(RefusedData):
                export.import_labels(other, folder)
            self.assertEqual(other.counts()['reviews'], 0)

    def test_what_may_not_be_shown_is_left_out(self):
        store = self.prepared(publishable=False)
        self.decided(store)
        data, manifest = export.contents(store)
        self.assertEqual((sum(map(len, data.values())), manifest['left_out'], manifest['sources']), (0, {'not_publishable': 3, 'protected_not_publishable': 2}, []))

    def test_something_accepted_later_stops_the_export(self):
        self.decided()
        source, _ = self.store.add_source('later', '1' * 64, kind='synthetic', license='MIT', origin='test', publishable=True)
        self.store.add_record(source, 'x', 0, kind='accepted', category='c', reading='でーた', surface='デー多', original='{}')
        with self.assertRaisesRegex(RefusedData, 'approved as invalid, but accepted'):
            export.export(self.store, self.folder / 'out')
        self.assertFalse((self.folder / 'out').exists())
        self.assertEqual([item.code for item in self.errors()], ['label'])


class CommandTests(unittest.TestCase):
    def test_who_decides_has_to_be_said(self):
        with tempfile.TemporaryDirectory() as name:
            database = str(Path(name).resolve() / 'q.sqlite3')
            self.assertEqual(cli.main(['init', '--database', database]), 0)
            self.assertEqual(cli.main(['review', '--database', database]), 3)
            self.assertEqual(cli.main(['history', '--withdraw', 'x', '--database', database]), 3)
            self.assertEqual(cli.main(['export', '--output', str(Path(name).resolve() / 'e'), '--database', database]), 0)


if __name__ == '__main__':
    unittest.main()
