import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('install_transaction', Path(__file__).resolve().parents[2] / 'Scripts/install-transaction.py')
transaction = importlib.util.module_from_spec(spec)
spec.loader.exec_module(transaction)


class InstallTransactionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        root = Path(self.temp.name)
        self.staged = root / 'stage/OreoreIME.app'
        self.destination = root / 'Input Methods/OreoreIME.app'
        self.backup = root / 'backups/previous.backup'
        self.journal = root / 'journal.json'
        for path, contents in [(self.staged, 'new'), (self.destination, 'old')]:
            path.mkdir(parents=True)
            (path / 'version').write_text(contents)

    def begin(self):
        transaction.begin(self.staged, self.destination, self.backup, self.journal)

    def test_registration_failure_restores_the_old_bundle(self):
        self.begin()
        self.assertEqual((self.destination / 'version').read_text(), 'new')
        transaction.rollback(self.journal)
        self.assertEqual((self.destination / 'version').read_text(), 'old')
        self.assertEqual((self.backup.with_suffix('.failed') / 'version').read_text(), 'new')
        transaction.rollback(self.journal)
        self.assertEqual((self.destination / 'version').read_text(), 'old')

    def test_commit_preserves_backup_and_disables_rollback(self):
        self.begin()
        transaction.commit(self.journal)
        transaction.rollback(self.journal)
        self.assertEqual((self.destination / 'version').read_text(), 'new')
        self.assertEqual((self.backup / 'version').read_text(), 'old')

    def test_failure_between_moves_restores_old_installation(self):
        replace = Path.replace

        def fail_new(source, target):
            if source == self.staged:
                raise OSError('fixture failure placing the new bundle')
            return replace(source, target)

        with patch.object(Path, 'replace', fail_new):
            with self.assertRaises(OSError):
                self.begin()
        self.assertEqual((self.destination / 'version').read_text(), 'old')
        self.assertTrue(self.staged.exists())

    def test_failed_first_install_leaves_no_installed_application(self):
        (self.destination / 'version').unlink()
        self.destination.rmdir()
        self.begin()
        transaction.rollback(self.journal)
        self.assertFalse(self.destination.exists())
        self.assertTrue(self.backup.with_suffix('.failed').exists())

    def test_interruption_after_old_bundle_was_moved_is_recoverable(self):
        self.backup.parent.mkdir()
        self.destination.replace(self.backup)
        self.journal.write_text(json.dumps(dict(staged=str(self.staged), destination=str(self.destination),
                                                backup=str(self.backup), had_old=True, phase='prepared')))
        transaction.rollback(self.journal)
        self.assertEqual((self.destination / 'version').read_text(), 'old')

    def test_existing_backup_is_never_overwritten(self):
        self.backup.mkdir(parents=True)
        with self.assertRaises(ValueError):
            self.begin()
        self.assertEqual((self.destination / 'version').read_text(), 'old')

    def test_rollback_does_not_overwrite_another_installation(self):
        self.begin()
        self.destination.rename(self.destination.with_suffix('.other'))
        self.destination.mkdir()
        (self.destination / 'version').write_text('someone-else')
        with self.assertRaises(RuntimeError):
            transaction.rollback(self.journal)
        self.assertEqual((self.destination / 'version').read_text(), 'someone-else')
        self.assertEqual((self.backup / 'version').read_text(), 'old')

    def test_journal_write_failures_at_each_exchange_boundary_preserve_old_bundle(self):
        for phase in ['prepared', 'old-moved', 'installed']:
            with self.subTest(phase=phase):
                save = transaction.save

                def fail_record(path, state):
                    if state['phase'] == phase:
                        raise OSError('fixture journal write failure')
                    return save(path, state)

                with patch.object(transaction, 'save', fail_record):
                    with self.assertRaises(OSError):
                        self.begin()
                self.assertEqual((self.destination / 'version').read_text(), 'old')
                self.assertFalse(self.backup.exists())
                # Reset only this temporary fixture for the next boundary.
                if self.journal.exists():
                    self.journal.unlink()
                failed = self.backup.with_suffix('.failed')
                if failed.exists():
                    failed.rename(self.staged)

    def test_commit_write_failure_leaves_a_recoverable_installation(self):
        self.begin()
        save = transaction.save

        def fail_commit(path, state):
            if state['phase'] == 'committed':
                raise OSError('fixture commit write failure')
            return save(path, state)

        with patch.object(transaction, 'save', fail_commit):
            with self.assertRaises(OSError):
                transaction.commit(self.journal)
        transaction.rollback(self.journal)
        self.assertEqual((self.destination / 'version').read_text(), 'old')

    def test_commit_refuses_a_missing_or_replaced_destination(self):
        self.begin()
        self.destination.rename(self.destination.with_suffix('.other'))
        with self.assertRaises(RuntimeError):
            transaction.commit(self.journal)
        self.destination.mkdir()
        (self.destination / 'version').write_text('another-installation')
        with self.assertRaises(RuntimeError):
            transaction.commit(self.journal)
        self.destination.rename(self.destination.with_suffix('.replaced'))
        self.destination.symlink_to(self.destination.with_suffix('.other'), target_is_directory=True)
        with self.assertRaises(RuntimeError):
            transaction.commit(self.journal)
        self.assertEqual(json.loads(self.journal.read_text())['phase'], 'installed')
        self.assertEqual((self.backup / 'version').read_text(), 'old')

    def test_recovery_move_failure_keeps_the_old_backup_and_can_be_retried(self):
        self.begin()
        replace = Path.replace

        def fail_old(source, target):
            if source == self.backup:
                raise OSError('fixture recovery move failure')
            return replace(source, target)

        with patch.object(Path, 'replace', fail_old):
            with self.assertRaises(OSError):
                transaction.rollback(self.journal)
        self.assertEqual((self.backup / 'version').read_text(), 'old')
        self.assertEqual((self.backup.with_suffix('.failed') / 'version').read_text(), 'new')
        transaction.rollback(self.journal)
        self.assertEqual((self.destination / 'version').read_text(), 'old')

    def test_recovery_never_overwrites_an_existing_failed_bundle(self):
        self.begin()
        failed = self.backup.with_suffix('.failed')
        failed.mkdir()
        (failed / 'version').write_text('previous-failure')
        with self.assertRaises(FileExistsError):
            transaction.rollback(self.journal)
        self.assertEqual((failed / 'version').read_text(), 'previous-failure')
        self.assertEqual((self.destination / 'version').read_text(), 'new')
        self.assertEqual((self.backup / 'version').read_text(), 'old')

    def test_corrupt_recovery_record_does_not_touch_either_bundle(self):
        self.begin()
        self.journal.write_text('{broken')
        with self.assertRaises(json.JSONDecodeError):
            transaction.rollback(self.journal)
        self.assertEqual((self.destination / 'version').read_text(), 'new')
        self.assertEqual((self.backup / 'version').read_text(), 'old')

    def test_missing_recovery_inputs_fail_without_claiming_success(self):
        self.begin()
        self.destination.rename(self.destination.with_suffix('.other'))
        self.backup.rename(self.backup.with_suffix('.elsewhere'))
        with self.assertRaises(RuntimeError):
            transaction.rollback(self.journal)
        self.assertEqual(json.loads(self.journal.read_text())['phase'], 'installed')

    def test_destination_symlink_is_rejected_without_changing_its_target(self):
        old = self.destination.with_suffix('.other')
        self.destination.rename(old)
        self.destination.symlink_to(old, target_is_directory=True)
        with self.assertRaises(ValueError):
            self.begin()
        self.assertEqual((old / 'version').read_text(), 'old')
        self.assertTrue(self.staged.exists())

    def test_recovery_record_is_private_to_the_current_user(self):
        self.begin()
        self.assertEqual(self.journal.stat().st_mode & 0o777, 0o600)
