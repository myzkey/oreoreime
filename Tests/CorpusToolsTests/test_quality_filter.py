import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import build_filter, export, review  # noqa: E402
from ime_quality.errors import RefusedData  # noqa: E402
from ime_quality.store import Store  # noqa: E402

TOOLS = build_filter.generator()
HAND = [('hand-1', 'でーた', 'デー他', 'contains', 'わけ', 'user-report:x', 'everywhere'), ('hand-2', 'さーばー', 'サー馬ー', 'exact', 'わけ', 'suggestion-audit-v1:x', 'everywhere')]


class FilterTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()
        self.table, self.swift = self.folder / 'table.tsv', self.folder / 'x.swift'
        self.table.write_text('\n'.join('\t'.join(row) for row in [TOOLS.COLUMNS, *HAND]) + '\n')
        self.swift.write_text(TOOLS.render(TOOLS.parse(self.table.read_text())))
        self.store = Store.in_memory()
        self.addCleanup(self.store.close)
        self.source, _ = self.store.add_source('made up', '0' * 64, kind='synthetic', license='MIT', origin='test', publishable=True)
        self.store.add_inputs(self.source, [{'id': name, 'reading': reading, 'category': 'c', 'family': name, 'split': split} for name, reading, split in
                                            (('a', 'くらうど', 'train'), ('b', 'さーばー', 'development'), ('c', 'かーてん', 'holdout'), ('d', 'でーた', 'train'))])

    def approve(self, reading, surface, label='invalid', scope='everywhere', reason='split-loanword'):
        proposal = self.store.add_proposal(reading, surface, label, proposer='rules', version='1', reason=reason, evidence={'word': 'クラウド'})
        row = {'reading': reading, 'surface': surface, 'label': label, 'proposal': proposal, 'after': review.last(self.store, reading, surface)}
        review.decide(self.store, row, 'approve', reviewer='tester', scope=scope)

    def plan(self, store=True):
        return build_filter.plan(build_filter.labels_of(self.store), self.store if store else None, self.table)

    def write(self):
        change = self.plan()
        build_filter.write(change, self.table, self.swift)
        return change

    def rows(self):
        return [tuple(row.values()) for row in TOOLS.parse(self.table.read_text())]

    def test_only_what_is_approved_for_everywhere_gets_in(self):
        self.approve('くらうど', 'クラウ度')
        self.approve('くらうど', '九ラウ度', scope=None)
        self.approve('くらうど', '九ラウド', scope='ranking')
        self.approve('くらうど', '蔵うど', label='low_quality', scope=None)
        self.approve('かーてん', 'カー点')
        self.approve('さーばー', 'サー馬ー')
        self.approve('でーた', 'デー他')
        self.store.add_proposal('くらうど', '苦ラウド', 'invalid', proposer='rules', version='1', reason='split-loanword')
        change = self.write()
        self.assertEqual(change.passed_over, {'another_label': 1, 'excluded_already': 2, 'held_out': 1, 'narrower_scope': 1, 'scope_undecided': 1})
        self.assertEqual(self.rows()[:2], HAND)
        self.assertEqual([row[1:5] for row in self.rows()[2:]], [('くらうど', 'クラウ度', 'exact', '外来語「クラウド」を割った表記。人が確認。完全一致のみ')])
        self.assertEqual(self.rows()[2][6], 'everywhere')
        self.assertEqual(self.rows()[2][5], 'ime-quality:' + review.last(self.store, 'くらうど', 'クラウ度'))
        self.assertEqual(self.swift.read_text(), TOOLS.render(TOOLS.parse(self.table.read_text())))

    def test_what_is_right_but_not_while_typing_is_only_kept_from_suggestions(self):
        self.approve('くらうど', '蔵うど', label='low_quality', scope='suggestions')
        self.approve('くらうど', '九ラウド', scope='suggestions')
        self.approve('さーばー', 'サー馬ー', label='low_quality', scope='suggestions')
        change = self.write()
        self.assertEqual(change.passed_over, {'excluded_already': 1})
        self.assertEqual([(row[2], row[6]) for row in self.rows()[2:]], [('九ラウド', 'suggestions'), ('蔵うど', 'suggestions')])
        self.assertTrue(self.rows()[3][4].endswith('入力中の候補だけ'))
        # Wrong everywhere after all: the row for suggestions gives way.
        self.approve('くらうど', '蔵うど', label='invalid', scope='everywhere')
        change = self.write()
        self.assertEqual(([row['surface'] for row in change.removed], [row['surface'] for row in change.added]), (['蔵うど'], ['蔵うど']))
        self.assertEqual([(row[2], row[6]) for row in self.rows()[2:]], [('九ラウド', 'suggestions'), ('蔵うど', 'everywhere')])

    def test_looking_changes_nothing_and_again_adds_nothing(self):
        self.approve('くらうど', 'クラウ度')
        before = self.table.read_bytes(), self.swift.read_bytes()
        self.plan()
        self.assertEqual((self.table.read_bytes(), self.swift.read_bytes()), before)
        self.write()
        after = self.table.read_bytes()
        change = self.write()
        self.assertEqual((change.added, change.removed, self.table.read_bytes()), ([], [], after))

    def test_the_order_of_decisions_does_not_matter(self):
        tables = []
        for order in (['クラウ度', '九ラウ度'], ['九ラウ度', 'クラウ度']):
            self.setUp()
            for surface in order:
                self.approve('くらうど', surface)
                self.write()
            tables.append(self.table.read_bytes())
        self.assertEqual(*tables)

    def test_a_decision_taken_back_leaves_again_and_those_by_hand_stay(self):
        self.approve('くらうど', 'クラウ度')
        original = self.table.read_bytes()
        self.write()
        review.withdraw(self.store, review.last(self.store, 'くらうど', 'クラウ度'), reviewer='tester', reason='no')
        # Without the database nobody can tell that it was taken back.
        self.assertEqual(self.plan(store=False).removed, [])
        self.assertEqual([row['surface'] for row in self.write().removed], ['クラウ度'])
        self.assertEqual(self.table.read_bytes(), original)

    def test_an_export_gives_the_same(self):
        self.approve('くらうど', 'クラウ度')
        export.export(self.store, self.folder / 'out')
        self.assertEqual(build_filter.plan(build_filter.labels_from(self.folder / 'out'), None, self.table), self.plan())

    def test_what_is_right_stops_everything(self):
        # The database does not know that this is in the fixtures of the app.
        item = json.loads((ROOT / 'Tests/Fixtures/quality-corpus.json').read_text())[0]
        self.store.add_inputs(self.source, [{'id': 'x', 'reading': item['reading'], 'category': 'c', 'family': 'x', 'split': 'train'}])
        self.approve('くらうど', 'クラウ度')
        self.approve(item['reading'], item['accepted'][0])
        with self.assertRaisesRegex(RefusedData, 'approved as invalid, but'):
            self.plan()

    def test_the_reading_itself_always_stays(self):
        for surface in ('くらうど', 'クラウド'):
            self.setUp()
            self.approve('くらうど', surface)
            with self.assertRaises(RefusedData):
                self.plan()

    def test_a_broad_rule_against_something_right_is_found(self):
        self.table.write_text(self.table.read_text() + 'x\tでーた\tデータ\tcontains\tわけ\tx\teverywhere\n')
        with self.assertRaisesRegex(RefusedData, 'would take away'):
            self.plan()

    def test_damaged_tables_are_refused(self):
        good = self.table.read_text()
        for bad in (good + 'x\n', good + '\t'.join(HAND[0]) + '\n', good.replace('contains', 'some'), good.replace('でーた', 'データ'),
                    good + 'q\tあ\t亜\tcontains\tr\time-quality:review-' + '0' * 24 + '\teverywhere\n', good + 'q\tあ\t亜\texact\tr\time-quality:x\teverywhere\n',
                    good + 'q\tあ\t亜\tcontains\tr\tuser-report:x\tsuggestions\n', good + 'q\tあ\t亜\texact\tr\tuser-report:x\tsomewhere\n', good.replace('わけ', 'わけ"""#')):
            self.table.write_text(bad)
            with self.assertRaises(RefusedData, msg=bad[-60:]):
                self.plan()

    def test_both_files_or_neither(self):
        self.approve('くらうど', 'クラウ度')
        change, before = self.plan(), (self.table.read_bytes(), self.swift.read_bytes())
        real = build_filter.os.replace

        def replace(source, target):
            if target == self.swift:
                raise OSError('full')
            real(source, target)
        with mock.patch.object(build_filter.os, 'replace', replace), self.assertRaises(OSError):
            build_filter.write(change, self.table, self.swift)
        self.assertEqual((self.table.read_bytes(), self.swift.read_bytes()), before)
        self.assertEqual(sorted(path.name for path in self.folder.iterdir()), ['table.tsv', 'x.swift'])
        self.table.write_text(self.table.read_text() + '\n')
        with self.assertRaisesRegex(RefusedData, 'in the meantime'):
            build_filter.write(change, self.table, self.swift)

    def test_what_was_judged_for_measuring_makes_no_exclusion(self):
        for name in ('build_filter', 'export', 'importers', 'review'):
            self.assertNotIn('evaluation-labels', (ROOT / f'Tools/IMEQuality/ime_quality/{name}.py').read_text(), name)

    def test_the_repository_is_in_order(self):
        rows = TOOLS.parse(TOOLS.SOURCE.read_text())
        self.assertEqual(TOOLS.OUTPUT.read_text(), TOOLS.render(rows))
        self.assertGreaterEqual(len([row for row in rows if not row['source'].startswith('ime-quality:')]), 191)
        empty = {name: [] for name in export.FILES}
        self.assertEqual(build_filter.plan(empty, None, TOOLS.SOURCE).table, TOOLS.SOURCE.read_bytes())


if __name__ == '__main__':
    unittest.main()
