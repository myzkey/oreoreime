#!/usr/bin/env python3
"""Opt-in installed-engine contracts and signed-bundle immutability. No UI input."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import subprocess

ROOT = Path(__file__).resolve().parents[2]
APP = Path.home() / 'Library/Input Methods/OreoreIME.app'


def signature():
    subprocess.run(['codesign', '--verify', '--strict', '--deep', str(APP)], check=True)


def manifest():
    return {str(p.relative_to(APP)): os.readlink(p) if p.is_symlink() else
            hashlib.sha256(p.read_bytes()).hexdigest()
            for p in APP.rglob('*') if p.is_symlink() or p.is_file()}


def requests(items, limit=100):
    environment = dict(os.environ)
    environment.pop('OREOREIME_ENGINE_CONFIG', None)
    result = subprocess.run([str(APP / 'Contents/MacOS/OreoreIME'), '--engine-worker'],
                            env=environment, text=True, capture_output=True, timeout=90,
                            input=''.join(json.dumps({'reading': i['reading'], 'limit': limit}) + '\n' for i in items))
    if result.returncode != 0:
        raise RuntimeError('Installed engine worker did not exit successfully')
    rows = [json.loads(line.removeprefix('OREOREIME:')) for line in result.stdout.splitlines()
            if line.startswith('OREOREIME:')]
    if len(rows) != len(items):
        raise RuntimeError('Installed engine response count did not match requests')
    return [{'id': item['id'], 'passed': 0 < len(row['surfaces']) <= limit and
             len(set(row['surfaces'])) == len(row['surfaces']) and
             all(isinstance(s, str) and s for s in row['surfaces']) and
             item['surface'] in row['surfaces']}
            for item, row in zip(items, rows)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()
    if not args.run:
        parser.error('--run is required to execute the installed engine')
    metadata = plistlib.loads((APP / 'Contents/Info.plist').read_bytes())
    if metadata.get('CFBundleIdentifier') != 'io.github.myzkey.inputmethod.oreoreime':
        raise RuntimeError('Unexpected installed application identity')
    signature()
    before = manifest()
    checks = {}
    for name in ['conversion', 'symbol']:
        items = json.loads((ROOT / f'Tests/Fixtures/{name}-corpus.json').read_text())
        # Repeat within the live worker, then verify a fresh worker starts too.
        rows = requests(items + [items[0]]) + requests([items[0]], limit=30)
        checks[name] = {'passed': sum(r['passed'] for r in rows), 'total': len(rows), 'cases': rows}
    unchanged = before == manifest()
    signature()
    report = {'installedBuild': metadata['CFBundleVersion'], 'bundle_unchanged': unchanged,
              'strict_signature_after_runtime': True, 'checks': checks,
              'passed': unchanged and all(c['passed'] == c['total'] for c in checks.values())}
    destination = ROOT / 'build/qa/install-runtime/result.json'
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps({k: v for k, v in report.items() if k != 'checks'}))
    for name, result in checks.items():
        print(f"Installed {name}: {result['passed']}/{result['total']}")
    return 0 if report['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
