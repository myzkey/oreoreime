import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('check_saved_input_source', Path(__file__).resolve().parents[2] / 'Scripts/check-saved-input-source.py')
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)

BUNDLE = 'example.inputmethod.test'
JAPANESE, ROMAN = 'com.apple.inputmethod.Japanese', 'com.apple.inputmethod.Roman'
INFO = {'CFBundleIdentifier': BUNDLE, 'ComponentInputModeDict': {'tsInputModeListKey': {JAPANESE: {}, ROMAN: {}}}}


def saved(*modes, bundle=BUNDLE):
    entries = [{'Bundle ID': bundle, 'InputSourceKind': 'Keyboard Input Method'}]
    return {check.KEY: entries + [{'Bundle ID': bundle, 'Input Mode': mode, 'InputSourceKind': 'Input Mode'} for mode in modes]}


class SavedInputSourceTests(unittest.TestCase):
    def test_modes_of_the_installed_bundle_are_current(self):
        self.assertEqual(check.state(INFO, saved(ROMAN, JAPANESE)), 'current')

    def test_a_mode_name_from_a_previous_version_is_stale(self):
        self.assertEqual(check.state(INFO, saved(BUNDLE + '.Japanese')), 'stale')
        self.assertEqual(check.state(INFO, saved(JAPANESE, ROMAN, BUNDLE + '.Japanese')), 'stale')

    def test_absent_or_partial_entries_are_missing(self):
        for value in ({}, saved(), saved(JAPANESE), saved(JAPANESE, ROMAN, bundle='example.other')):
            self.assertEqual(check.state(INFO, value), 'missing')


if __name__ == '__main__':
    unittest.main()
