#!/usr/bin/env python3
"""Check that the shared core converts the same way on a system.

  test-portable-core.py [macos | ios-simulator | windows] [--record]

The command line, and a host that has the engine in its own process, are both
compared with Tests/Fixtures/portable-candidates.json. The test dictionary is
written anew each time. --record replaces the expectation, from the command line.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

root = Path(__file__).resolve().parents[1]
expected = root / 'Tests/Fixtures/portable-candidates.json'
READINGS = ['きょう', 'きょうは', 'きょうはあめ', 'きょうはあめです', 'かんじ', 'キョウ', 'ほし', 'が', 'か\u3099', 'き', 'あ', 'めあめ', '。', '「', 'かっこ',
            'ねこ', 'わらい', 'ABC', 'abcあめ', '123', 'きょうは2', 'ん', 'きょうはあめですきょうはあめです', '🙂']


def run(command, **options):
    return subprocess.run([str(part) for part in command], check=True, **options)


def settings(dictionary):
    return ['--context-model', dictionary / 'context.bin', '--word-model', dictionary / 'words.bin', '--weights', '[1,1,0.5,0.5,0.5,0,0,0,0]']


def command_line(program, dictionary):
    requests = ''.join(json.dumps({'reading': r, 'limit': 100, 'final': True}, ensure_ascii=False) + '\n' for r in READINGS)
    output = run([program, '--dictionary', dictionary, *settings(dictionary)], input=requests.encode(), stdout=subprocess.PIPE, timeout=60).stdout.decode()
    rows = [json.loads(line.removeprefix('OREOREIME:')) for line in output.splitlines()]
    if len(rows) != len(READINGS):
        raise SystemExit('The command line did not answer every request')
    # Like the session, which has no use for a single phrase.
    return [{'reading': reading, 'candidates': row['surfaces'],
             'phrases': [[text for _, text in found] if found and len(found) > 1 else [] for found in row['phrases']]}
            for reading, row in zip(READINGS, rows)]


def host(system):
    package = ['swift', 'build', '-c', 'release', '--package-path', root / 'Packages/IMECore',
               '--scratch-path', root / 'build/portable' / f'swift-{system}', '--product', 'portable-host']
    library = root / 'build/portable' / system
    package += ['-Xlinker', f'/LIBPATH:{library}'] if system == 'windows' else ['-Xlinker', f'-L{library}']
    if system == 'ios-simulator':
        sdk = run(['xcrun', '--sdk', 'iphonesimulator', '--show-sdk-path'], stdout=subprocess.PIPE, text=True).stdout.strip()
        processor = 'arm64' if os.uname().machine == 'arm64' else 'x86_64'
        package += ['--triple', f'{processor}-apple-ios18.0-simulator', '--sdk', sdk]
    run(package)
    directory = run([*package, '--show-bin-path'], stdout=subprocess.PIPE, text=True).stdout.strip().splitlines()[-1]
    return Path(directory) / ('portable-host.exe' if system == 'windows' else 'portable-host')


def simulator():
    """An iPhone that is running, started if none is; and whether it was."""
    def devices(*state):
        found = json.loads(run(['xcrun', 'simctl', 'list', 'devices', *state, '-j'], stdout=subprocess.PIPE, timeout=120).stdout)['devices']
        return [d for name, list_ in found.items() if '.iOS-' in name for d in list_ if d.get('isAvailable', True) and 'iPhone' in d['name']]
    if booted := devices('booted'):
        return booted[0]['udid'], False
    if not (available := devices('available')):
        raise SystemExit('No iPhone simulator is installed')
    run(['xcrun', 'simctl', 'bootstatus', available[-1]['udid'], '-b'], timeout=600)
    return available[-1]['udid'], True


def main():
    values = [a for a in sys.argv[1:] if a != '--record']
    system = values[0] if values else 'macos'
    if len(values) > 1 or system not in ['macos', 'ios-simulator', 'windows']:
        raise SystemExit(__doc__)
    run(['cargo', 'build', '--release', '--locked', '--manifest-path', root / 'Packages/CorpusIME/Cargo.toml'])
    program = root / 'Packages/CorpusIME/target/release' / ('oreoreime-corpus.exe' if system == 'windows' else 'oreoreime-corpus')
    with tempfile.TemporaryDirectory() as directory:
        dictionary = Path(directory) / 'dictionary'
        run([sys.executable, root / 'Scripts/make-test-dictionary.py', dictionary])
        found = command_line(program, dictionary)
        if '--record' in sys.argv:
            expected.write_text(json.dumps(found, ensure_ascii=False, indent=1) + '\n', encoding='utf-8')
        if found != json.loads(expected.read_text(encoding='utf-8')):
            raise SystemExit('The command line found other candidates than recorded')
        print(f'Command line: {len(found)} readings as recorded', flush=True)
        run([sys.executable, root / 'Scripts/build-core-library.py', system])
        built = host(system)
        if system != 'ios-simulator':
            run([built, dictionary, expected, *settings(dictionary)], timeout=120)
            return
        device, started = simulator()
        try:
            run(['xcrun', 'simctl', 'spawn', device, built, dictionary, expected, *settings(dictionary)], timeout=180)
        finally:
            if started:
                run(['xcrun', 'simctl', 'shutdown', device], timeout=120)


if __name__ == '__main__':
    main()
