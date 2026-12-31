import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import sqlite3
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import importers, model, paths, schema  # noqa: E402
from ime_quality.cli import main  # noqa: E402
from ime_quality.errors import RefusedData, UnsafePath, WrongVersion  # noqa: E402
from ime_quality.store import Store  # noqa: E402
from ime_quality.validate import problems  # noqa: E402

PRINTS = dict.fromkeys(model.FINGERPRINTS, 'a')


def candidates(*surfaces, reading='でーた'):
    return [{'reading': reading, 'surface': surface, 'origin': 'decoder'} for surface in surfaces]


class Folder(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()
        self.path = self.folder / 'q.sqlite3'

    def store(self):
        store = Store.open(self.path) if self.path.exists() else Store.create(self.path)
        self.addCleanup(store.close)
        return store

    def filled(self):
        store = self.store()
        source, _ = store.add_source('made-up', 'x', kind='synthetic', license='MIT', origin='test', publishable=True)
        store.add_inputs(source, [{'id': 'i1', 'reading': 'でーた', 'category': 'loanword', 'family': 'f', 'seed': 42, 'split': 'train'}])
        store.start_run('r1', PRINTS, seed=42)
        return store

    def codes(self, store, severity='error'):
        return [item.code for item in problems(store) if item.severity == severity]

    def run_tool(self, *arguments):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                code = main([str(item) for item in arguments])
            except SystemExit as stop:
                code = stop.code
        return code, out.getvalue(), err.getvalue()


class ModelTests(unittest.TestCase):
    def test_readings_are_normalized_as_in_the_app(self):
        for before, after in json.loads((ROOT / 'Tests/Fixtures/reading-normalization.json').read_text()):
            self.assertEqual(model.normalized_reading(before), after)

    def test_spellings_stay_different(self):
        self.assertNotEqual(model.candidate_key('えー', 'Ａ'), model.candidate_key('えー', 'A'))
        self.assertEqual(model.candidate_key('ガ', 'か\u3099'), ('が', 'が'))

    def test_unusable_text_is_refused(self):
        for value in ('', 'a\nb', 'a\tb', 'a\u2028b', '\x7f', '\ud800', 'あ' * 1001, None, 3):
            with self.assertRaises(RefusedData, msg=repr(value)):
                model.candidate_key('あ', value)
        self.assertEqual(model.candidate_key('かぞく', '👨\u200d👩')[1], '👨\u200d👩')

    def test_exclusions_match_as_in_the_app(self):
        broad = ('でーた', 'デー他', 'contains')
        self.assertTrue(model.excluded(broad, 'でーたを', 'デー他を'))
        self.assertFalse(model.excluded(broad, 'でーたにでー他', 'データにデー他'))
        self.assertFalse(model.excluded(('でーた', 'デー他', 'exact'), 'でーたを', 'デー他を'))


class StoreTests(Folder):
    def test_everything_comes_back_as_it_was_written(self):
        store = self.filled()
        for stage in model.STAGES:
            self.assertTrue(store.add_retrieval('r1', 'i1', stage, 'suggestion', 30, candidates=candidates('デ\u30fcタ', 'か\u3099'), milliseconds=1.5))
        store.close()
        store = self.store()
        rows = store.db.execute('SELECT rank,surface,key_surface FROM observations ORDER BY retrieval,rank').fetchall()
        self.assertEqual(len(rows), 2 * len(model.STAGES))
        self.assertEqual(tuple(rows[1]), (2, 'か\u3099', 'が'))
        self.assertEqual(store.db.execute('SELECT seed FROM inputs').fetchone()[0], 42)
        self.assertEqual(self.codes(store), [])

    def test_the_same_again_changes_nothing_and_another_is_refused(self):
        store = self.filled()
        arguments = ('r1', 'i1', 'ranked', 'conversion', 100)
        self.assertTrue(store.add_retrieval(*arguments, candidates=candidates('データ')))
        self.assertFalse(store.add_retrieval(*arguments, candidates=candidates('データ'), milliseconds=9))
        for change in ({'candidates': candidates('デー他')}, {'candidates': []}, {'error': 'gone'}):
            with self.assertRaises(RefusedData):
                store.add_retrieval(*arguments, **change)
        self.assertFalse(store.start_run('r1', PRINTS, seed=42))
        with self.assertRaises(RefusedData):
            store.start_run('r1', PRINTS | {'model': 'b'}, seed=42)
        self.assertEqual(store.counts()['observations'], 1)
        # Another run, stage or limit is something else.
        store.start_run('r2', PRINTS)
        for other in (('r2', *arguments[1:]), (*arguments[:2], 'decoder', *arguments[3:]), (*arguments[:4], 30)):
            self.assertTrue(store.add_retrieval(*other, candidates=candidates('データ')))

    def test_nothing_found_is_not_the_same_as_not_asked_or_failed(self):
        store = self.filled()
        store.add_retrieval('r1', 'i1', 'decoder', 'suggestion', 30, candidates=[])
        store.add_retrieval('r1', 'i1', 'ranked', 'suggestion', 30, error='timeout')
        self.assertEqual(dict(store.db.execute('SELECT stage,status FROM retrievals').fetchall()), {'decoder': 'empty', 'ranked': 'error'})
        self.assertTrue(store.add_retrieval('r1', 'i1', 'ranked', 'suggestion', 30, candidates=candidates('データ')))
        self.assertEqual(self.codes(store), [])

    def test_a_refused_list_leaves_nothing_behind(self):
        store = self.filled()
        with self.assertRaises(RefusedData):
            store.add_retrieval('r1', 'i1', 'ranked', 'suggestion', 30, candidates=candidates('データ', 'bad\n'))
        with self.assertRaises(RefusedData):
            store.add_retrieval('r1', 'i1', 'ranked', 'suggestion', 1, candidates=candidates('a', 'b'))
        with self.assertRaises(sqlite3.IntegrityError):
            store.add_retrieval('r1', 'unknown', 'ranked', 'suggestion', 30, candidates=candidates('データ'))
        with self.assertRaises(RefusedData):
            store.add_inputs(1, [{'id': 'i2', 'reading': 'あ', 'category': 'c', 'family': 'f', 'split': 'train'}, {'id': 'i1', 'reading': 'い', 'category': 'c', 'family': 'f', 'split': 'train'}])
        self.assertEqual((store.counts()['retrievals'], store.counts()['inputs']), (0, 1))

    def test_a_proposal_is_not_a_decision_and_decisions_are_kept(self):
        store = self.store()
        proposal = store.add_proposal('でーた', 'デー太', 'invalid', proposer='rule', version='1', reason='split', confidence=0.9)
        self.assertEqual(store.add_proposal('データ', 'デー太', 'invalid', proposer='rule', version='1', reason='split', confidence=0.9), proposal)
        self.assertIsNone(store.approved('でーた', 'デー太'))
        review = lambda name, decision, label, **more: store.add_review(name, 'でーた', 'デー太', decision, label, reviewer='me', reason='looked', **more)
        self.assertTrue(review('1', 'approved', 'invalid', proposal=proposal))
        self.assertFalse(review('1', 'approved', 'invalid', proposal=proposal))
        self.assertEqual(store.approved('でーた', 'デー太'), 'invalid')
        review('2', 'rejected', 'valid')
        self.assertEqual(store.approved('でーた', 'デー太'), 'invalid')
        review('3', 'withdrawn', None)
        self.assertIsNone(store.approved('でーた', 'デー太'))
        for change in ("UPDATE reviews SET label='valid'", 'DELETE FROM reviews'):
            with self.assertRaises(sqlite3.IntegrityError):
                store.db.execute(change)
        self.assertEqual(store.counts()['reviews'], 3)
        with self.assertRaises(RefusedData):
            store.add_review('4', 'でーた', '別', 'approved', 'valid', reviewer='me', reason='x', proposal=proposal)
        with self.assertRaises(RefusedData):
            store.add_review('5', 'でーた', '別', 'approved', 'valid', reviewer='me@example.com', reason='x')


class VersionTests(Folder):
    def test_a_newer_file_is_left_alone(self):
        self.store().close()
        with contextlib.closing(sqlite3.connect(self.path)) as db:
            db.execute('PRAGMA user_version=99')
        before = self.path.read_bytes()
        for attempt in (Store.open, Store.migrate, lambda path: Store.restore(path, self.folder / 'other.sqlite3')):
            with self.assertRaises(WrongVersion):
                attempt(self.path)
        self.assertEqual(self.path.read_bytes(), before)
        self.assertEqual(self.run_tool('status', '--database', self.path)[0], 5)

    def test_other_databases_are_left_alone(self):
        with contextlib.closing(sqlite3.connect(self.path)) as db:
            db.execute('CREATE TABLE user_dictionary(reading TEXT)')
        before = self.path.read_bytes()
        good = self.folder / 'good.sqlite3'
        Store.create(good).close()
        for attempt in (lambda: Store.open(self.path), lambda: Store.migrate(self.path), lambda: Store.restore(good, self.path)):
            with self.assertRaises(WrongVersion):
                attempt()
        self.assertEqual(self.path.read_bytes(), before)

    def test_an_older_file_is_brought_up_to_date_and_kept(self):
        self.filled().close()
        with mock.patch.object(schema, 'MIGRATIONS', schema.MIGRATIONS + ['ALTER TABLE inputs ADD COLUMN extra TEXT;\nCREATE TABLE more(id INTEGER) STRICT;\n']):
            with self.assertRaises(WrongVersion):
                Store.open(self.path)
            before, after, kept = Store.migrate(self.path)
            self.assertEqual((before, after), (1, 2))
            store = self.store()
            self.assertEqual(store.counts()['inputs'], 1)
            self.assertEqual(self.codes(store), [])
            store.close()
        with Store.open(kept) as old:
            self.assertEqual(old.counts()['inputs'], 1)

    def test_a_migration_that_fails_changes_nothing(self):
        self.filled().close()
        with mock.patch.object(schema, 'MIGRATIONS', schema.MIGRATIONS + ['CREATE TABLE more(id INTEGER) STRICT;\nCREATE TABLE inputs(id INTEGER) STRICT;\n']):
            with self.assertRaises(sqlite3.Error):
                Store.migrate(self.path)
        store = self.store()
        self.assertEqual((store.counts()['inputs'], self.codes(store)), (1, []))


class CopyTests(Folder):
    def test_backup_and_restore(self):
        store, copy = self.filled(), self.folder / 'copies/b.sqlite3'
        store.backup(copy)
        with self.assertRaises(UnsafePath):
            store.backup(copy)
        store.add_proposal('あ', '亜', 'unknown', proposer='rule', version='1', reason='x')
        store.close()
        kept = Store.restore(copy, self.path)
        self.assertEqual(self.store().counts()['proposals'], 0)
        with Store.open(kept) as old:
            self.assertEqual(old.counts()['proposals'], 1)
        self.assertEqual(sorted(p.name for p in self.folder.iterdir()), sorted(['copies', self.path.name, kept.name]))

    def test_a_damaged_backup_is_refused(self):
        store = self.filled()
        store.backup(self.folder / 'b.sqlite3')
        store.close()
        before = self.path.read_bytes()
        with contextlib.closing(sqlite3.connect(self.folder / 'b.sqlite3')) as db, db:
            db.execute("UPDATE inputs SET reading='a' || char(10)")
        with self.assertRaises(RefusedData):
            Store.restore(self.folder / 'b.sqlite3', self.path)
        self.assertEqual(self.path.read_bytes(), before)


class ImportTests(Folder):
    def test_the_repository_is_taken_over_word_for_word_and_once(self):
        store = self.store()
        first = importers.import_repository(store)
        self.assertEqual([item['added'] for item in importers.import_repository(store)], [0, 0, 0])
        kinds = dict(store.db.execute('SELECT kind,count(*) FROM source_records GROUP BY kind').fetchall())
        self.assertEqual((sum(kinds.values()), set(kinds)), (sum(item['added'] for item in first), {'accepted', 'variant', 'held', 'excluded'}))
        lines = (ROOT / importers.REPOSITORY[0][1]).read_text().splitlines()[1:]
        self.assertEqual([row[0] for row in store.db.execute("SELECT original FROM source_records WHERE kind='excluded' ORDER BY rowid")], lines)
        # Bringing something in labels nothing.
        self.assertEqual((store.counts()['proposals'], store.counts()['reviews']), (0, 0))
        self.assertEqual(self.codes(store), [])

    def exclusions(self, *rows, name='x.tsv'):
        path = self.folder / name
        path.write_text('\n'.join(['\t'.join(importers._COLUMNS), *('\t'.join(row) for row in rows)]) + '\n')
        return path

    def test_an_older_file_counts_again_when_it_is_brought_back(self):
        store, terms = self.store(), {'license': 'MIT', 'origin': 'test'}
        current = lambda: [row[0] for row in store.db.execute('SELECT surface FROM current_records')]
        for surface in ('一', '二', '一'):
            importers.import_file(store, 'exclusions', self.exclusions(('a', 'あ', surface, 'exact', 'r', 's', 'everywhere')), **terms)
            self.assertEqual(current(), [surface])
        self.assertEqual(store.counts()['source_records'], 2)

    def test_damaged_files_change_nothing(self):
        store, terms = self.store(), {'license': 'MIT', 'origin': 'test'}
        good = ('a', 'あ', '亜', 'exact', 'r', 's', 'everywhere')
        files = [self.exclusions(good, good, name='twice.tsv'), self.exclusions(good, ('b', 'あ', '亜', 'some', 'r', 's', 'everywhere'), name='match.tsv'),
                 self.exclusions(good, ('b', 'あ'), name='short.tsv'), self.exclusions(good, ('b', 'あ', '"亜\n"', 'exact', 'r', 's', 'everywhere'), name='break.tsv')]
        for path in files:
            with self.assertRaises(RefusedData, msg=path.name):
                importers.import_file(store, 'exclusions', path, **terms)
        for content in ('{', '{}', '[{"id":"a"}]', '[{"id":"a","id":"b","category":"c","reading":"あ","accepted":["亜"]}]',
                        '[{"id":"a","category":"c","reading":"あ","accepted":[]}]', '[' * 100_000):
            path = self.folder / 'x.json'
            path.write_text(content)
            with self.assertRaises(RefusedData, msg=content[:60]):
                importers.import_file(store, 'positive', path, **terms)
        with self.assertRaises(RefusedData):
            importers.import_file(store, 'exclusions', self.exclusions(good, ('b', 'い', '居', 'exact', 'r', 's', 'somewhere'), name='scope.tsv'), **terms)
        with self.assertRaises(RefusedData):
            importers.import_file(store, 'exclusions', self.exclusions(good))
        self.assertEqual(store.counts()['sources'], 0)

    def test_what_is_hidden_only_while_typing_is_not_known_as_wrong(self):
        store = self.store()
        importers.import_file(store, 'exclusions', self.exclusions(('a', 'あ', '亜', 'exact', 'r', 's', 'everywhere'), ('b', 'い', '居', 'exact', 'r', 's', 'suggestions')),
                              license='MIT', origin='test')
        self.assertEqual([tuple(row) for row in store.db.execute('SELECT reading,surface FROM current_records')], [('あ', '亜')])


class ValidateTests(Folder):
    def test_what_is_accepted_may_not_be_excluded(self):
        store = self.store()
        source, _ = store.add_source('a', 'x', kind='synthetic', license='MIT', origin='test', publishable=True)
        record = lambda name, kind, reading, surface, match=None: store.add_record(source, name, 0, kind=kind, category='c', reading=reading, surface=surface, original='o', match=match)
        record('rule', 'excluded', 'でーた', 'デー他', 'contains')
        record('kept', 'held', 'でーたを', 'デー他を')
        record('fine', 'accepted', 'でーた', 'データ')
        self.assertEqual(self.codes(store), ['conflict'])
        with self.assertRaises(RefusedData):
            store.add_review('1', 'でーた', 'データ', 'approved', 'invalid', reviewer='me', reason='x')
        with self.assertRaises(RefusedData):
            store.add_review('2', 'でーた', 'デー他', 'approved', 'valid', reviewer='me', reason='x')
        store.db.execute("INSERT INTO reviews(id,key_reading,key_surface,decision,label,reviewer,reason,created) VALUES('2','でーた','デー他','approved','valid','me','x','2026-01-01')")
        self.assertEqual(sorted(self.codes(store)), ['conflict', 'label'])

    def test_changes_from_outside_are_noticed(self):
        for change, code in (("UPDATE observations SET key_surface='x'", 'key'), ('DELETE FROM observations WHERE rank=1', 'ranks'),
                             ("UPDATE inputs SET reading='a'||char(10)", 'text'), ("UPDATE observations SET retrieval=9", 'reference'),
                             ('CREATE TABLE extra(id)', 'schema'), ('DROP TRIGGER reviews_are_kept', 'schema'), ("UPDATE manifests SET content='{}'", 'manifest')):
            with self.subTest(change):
                self.path = self.folder / f'{code}{len(change)}.sqlite3'
                store = self.filled()
                store.add_manifest('run', {'b': 1})
                store.add_retrieval('r1', 'i1', 'ranked', 'suggestion', 30, candidates=candidates('データ', 'デー他'))
                self.assertEqual(self.codes(store), [])
                store.db.execute('PRAGMA foreign_keys=OFF')
                store.db.execute(change)
                self.assertIn(code, self.codes(store))

    def test_a_repeated_candidate_is_only_pointed_out(self):
        store = self.filled()
        store.add_retrieval('r1', 'i1', 'ranked', 'suggestion', 30, candidates=candidates('データ', 'データ'))
        self.assertEqual((self.codes(store), self.codes(store, 'warning')), ([], ['repeated']))


class PathTests(Folder):
    def test_personal_places_are_neither_read_nor_written(self):
        home = self.folder / 'home'
        personal = home / 'Library/Application Support/x'
        personal.mkdir(parents=True)
        (personal / 'a.json').write_text('[]')
        (self.folder / 'link').symlink_to(personal)
        with mock.patch.object(Path, 'home', return_value=home), mock.patch.dict(os.environ, {'TMPDIR': '', 'TEMP': '', 'TMP': ''}):
            for path in (personal / 'a.json', self.folder / 'link/a.json', home / 'library/application support/x/a.json'):
                with self.assertRaises(UnsafePath):
                    paths.readable(path)
                with self.assertRaises(UnsafePath):
                    paths.writable(path)

    def test_the_repository_stays_clean(self):
        for name in ('Data/q.sqlite3', 'Tests/Fixtures/suggestion-positive-v1.json', 'q.sqlite3'):
            with self.assertRaises(UnsafePath):
                paths.writable(ROOT / name)
        self.assertEqual(paths.writable(ROOT / 'build/quality/none.sqlite3').name, 'none.sqlite3')

    def test_what_is_held_out_is_refused_by_every_command(self):
        file, ledger = self.folder / 'any-name.json', self.folder / 'uses.json'
        file.write_text('[["ほし", "星"]]')
        used = [{'sha256': hashlib.sha256(file.read_bytes()).hexdigest(), 'status': 'finished'}]
        with mock.patch.object(paths, 'LEDGER', ledger):
            for role, closed in (('release', True), ('reserve', True), ('external', True), ('development', False)):
                ledger.write_text(json.dumps({'sets': {used[0]['sha256']: {'role': role}}, 'uses': used}))
                with self.subTest(role):
                    if not closed:
                        self.assertEqual(paths.readable(file), file)
                        continue
                    for words in (['diagnose', '--set', file], ['sentences', file], ['estimate', file, '--labels', file]):
                        with contextlib.redirect_stderr(io.StringIO()) as said:
                            self.assertEqual(main([str(word) for word in words]), RefusedData.exit_code)
                        self.assertIn(f'held out ({role})', said.getvalue())
                    # Its sentences may still be kept out of a new set.
                    self.assertEqual(paths.readable(file, only_compared=True), file)

    def test_large_files_are_refused(self):
        path = self.folder / 'large'
        path.write_bytes(b'x' * 11)
        self.assertEqual(len(paths.read_limited(path, 11)), 11)
        with self.assertRaises(RefusedData):
            paths.read_limited(path, 10)


class CommandTests(Folder):
    def test_a_whole_round(self):
        run = lambda *arguments: self.run_tool(*arguments, '--database', self.path)
        self.assertEqual(run('init')[0], 0)
        self.assertEqual(run('init')[0], 4)
        self.assertEqual(run('import', '--repository')[0], 0)
        code, out, _ = run('--json', 'validate')
        self.assertEqual((code, json.loads(out)['errors']), (0, 0))
        self.assertEqual(run('backup', self.folder / 'b.sqlite3')[0], 0)
        self.assertEqual(run('restore', self.folder / 'b.sqlite3')[0], 0)
        self.assertGreater(json.loads(run('status', '--json')[1])['counts']['source_records'], 600)

    def test_errors_have_their_own_codes_and_go_to_stderr(self):
        self.assertEqual(self.run_tool('--help')[0], 0)
        self.assertEqual(self.run_tool('validate', '--repository')[0], 0)
        self.assertEqual(self.run_tool('unknown')[0], 2)
        code, out, err = self.run_tool('status', '--database', self.path)
        self.assertEqual((code, out), (3, ''))
        self.assertIn('no such file', err)
        with self.store() as store:
            store.db.execute('CREATE TABLE extra(id)')
        self.assertEqual(self.run_tool('validate', '--database', self.path)[0], 1)

    def test_settings(self):
        config = self.folder / 'c.json'
        config.write_text(json.dumps({'database': str(self.path)}))
        self.assertEqual(self.run_tool('init', '--config', config)[0], 0)
        self.assertTrue(self.path.exists())
        config.write_text('{"databse":"x"}')
        self.assertEqual(self.run_tool('status', '--config', config)[0], 3)


if __name__ == '__main__':
    unittest.main()
