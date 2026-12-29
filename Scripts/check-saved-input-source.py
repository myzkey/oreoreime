#!/usr/bin/env python3
"""Compare the input modes macOS saved for OreoreIME with the installed bundle.

Text Input Sources reports a source as enabled even when the saved entry still
names a mode that only a previous version declared. Such an entry is missing
from the input menu, so the saved names have to be checked separately.
"""
import argparse
from pathlib import Path
import plistlib
import subprocess
import sys
import time

DOMAIN = 'com.apple.inputsources'
KEY = 'AppleEnabledThirdPartyInputSources'
EXIT = {'current': 0, 'stale': 3, 'missing': 4}
MESSAGES = {
    'current': '入力ソースの登録名は、インストールした版と一致しています。',
    'stale': '以前の版の登録が残っているため、入力メニューに表示されないことがあります。\n'
             '再起動してから、「システム設定 → キーボード → 入力ソース → 編集」で OreoreIME を削除し、もう一度追加してください。',
    'missing': '入力ソースにまだ追加されていません。\n'
               '「システム設定 → キーボード → 入力ソース → 編集」の「＋」から OreoreIME を追加してください。',
}


def state(info, saved):
    bundle = info['CFBundleIdentifier']
    expected = set(info['ComponentInputModeDict']['tsInputModeListKey'])
    modes = {entry['Input Mode'] for entry in saved.get(KEY, [])
             if entry.get('Bundle ID') == bundle and entry.get('Input Mode')}
    if modes - expected:
        return 'stale'
    return 'current' if modes == expected else 'missing'


def read_saved():
    # `defaults` asks the preferences daemon, so unsaved changes are included.
    result = subprocess.run(['/usr/bin/defaults', 'export', DOMAIN, '-'], capture_output=True, check=True)
    return plistlib.loads(result.stdout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('application', type=Path)
    args = parser.parse_args()
    with (args.application / 'Contents/Info.plist').open('rb') as stream:
        info = plistlib.load(stream)
    # Enabling a source is saved asynchronously.
    for attempt in range(6):
        if attempt:
            time.sleep(0.5)
        result = state(info, read_saved())
        if result != 'missing':
            break
    print(MESSAGES[result], file=sys.stdout if result == 'current' else sys.stderr)
    return EXIT[result]


if __name__ == '__main__':
    sys.exit(main())
