#!/usr/bin/env python3
"""Opt-in real installer rollback test. No key events or user data changes."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
BUNDLE = 'io.github.myzkey.inputmethod.oreoreime'
INSTALLED = Path.home() / 'Library/Input Methods/OreoreIME.app'
QA = ROOT / 'build/qa/install-recovery'


def manifest(app):
    result = {}
    for path in sorted(app.rglob('*')):
        name = str(path.relative_to(app))
        if path.is_symlink():
            result[name] = {'symlink': os.readlink(path)}
        elif path.is_file():
            with path.open('rb') as stream:
                result[name] = {'sha256': hashlib.file_digest(stream, 'sha256').hexdigest()}
    return result


def metadata(app):
    with (app / 'Contents/Info.plist').open('rb') as stream:
        value = plistlib.load(stream)
    if value.get('CFBundleIdentifier') != BUNDLE:
        raise RuntimeError('Unexpected application identity')
    return value


def catalog():
    result = subprocess.run(['swift', 'Scripts/input-source.swift', 'status'], cwd=ROOT,
                            text=True, capture_output=True, check=True)
    current = next(line.removeprefix('Current: ') for line in result.stdout.splitlines() if line.startswith('Current: '))
    own = sorted(line for line in result.stdout.splitlines() if line.startswith(BUNDLE))
    return current, own


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run', action='store_true', help='Temporarily replace the installed test bundle and verify rollback')
    args = parser.parse_args()
    if not args.run:
        parser.error('--run is required: this test exercises the real installed application')
    metadata(ROOT / 'build/OreoreIME.app')
    before_version = metadata(INSTALLED)['CFBundleVersion']
    before = manifest(INSTALLED)
    before_identity = (INSTALLED.stat().st_dev, INSTALLED.stat().st_ino)
    current, before_catalog = catalog()
    if not current.startswith('com.apple.'):
        raise RuntimeError('Select a system input source before this recovery test')
    pending = subprocess.run(['/usr/bin/defaults', 'read', BUNDLE, 'OreoreIMEUpdateSourceRestore'],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if pending.returncode == 0:
        raise RuntimeError('An existing restore intent must finish before this test')
    lock = INSTALLED.parent / '.oreoreime-install.lock'
    if lock.exists():
        raise RuntimeError('Another installation is in progress')
    stages_before = set(INSTALLED.parent.glob('.oreoreime-install.*'))
    journals_before = set((ROOT / 'build/qa').glob('install-*.json'))
    QA.mkdir(parents=True, exist_ok=True)
    environment = dict(os.environ, OREOREIME_INSTALL_TEST_FAILURE='after-register')
    log = QA / 'installer.log'
    with log.open('w') as stream:
        # The installer owns rollback. Never kill it on a timeout mid-exchange.
        result = subprocess.run(['/bin/zsh', 'Scripts/install.sh', '--use-built-bundle'], cwd=ROOT,
                                env=environment, stdout=stream, stderr=subprocess.STDOUT)
    after_current, after_catalog = catalog()
    journals = set((ROOT / 'build/qa').glob('install-*.json')) - journals_before
    states = [json.loads(path.read_text()) for path in journals]
    def failed_bundle_is_the_new_staged_inode(state):
        failed = Path(state['backup']).with_suffix('.failed')
        return failed.is_dir() and [failed.stat().st_dev, failed.stat().st_ino] == state['new_identity']
    checks = {
        'previous_directory_inode_restored': (INSTALLED.stat().st_dev, INSTALLED.stat().st_ino) == before_identity,
        'new_bundle_retained_separately': len(states) == 1 and all(failed_bundle_is_the_new_staged_inode(state) for state in states),
        'injected_failure_reached': result.returncode != 0 and 'Injected registration-phase failure' in log.read_text(),
        'entire_previous_bundle_restored': manifest(INSTALLED) == before,
        'previous_version_restored': metadata(INSTALLED)['CFBundleVersion'] == before_version,
        'previous_catalog_restored': after_catalog == before_catalog,
        'system_input_unchanged': after_current == current,
        'lock_released': not lock.exists(),
        'staging_cleaned': set(INSTALLED.parent.glob('.oreoreime-install.*')) == stages_before,
        'rollback_recorded': len(journals) == 1 and all(json.loads(path.read_text())['phase'] == 'rolled-back' for path in journals),
    }
    report = {'passed': all(checks.values()), 'checks': checks, 'previous_version': before_version}
    (QA / 'result.json').write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report, indent=2))
    return 0 if report['passed'] else 1


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f'Recovery integration test stopped: {error}', file=sys.stderr)
        sys.exit(1)
