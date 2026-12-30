#!/usr/bin/env python3
"""Fetch hash-pinned public sources and build the independent base dictionary."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import urllib.request

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--wikipedia', action='store_true', help='Also download the optional training text shard')
    parser.add_argument('--download-only', action='store_true')
    args = parser.parse_args()
    sources = json.loads((ROOT / 'Data/sources.lock.json').read_text())
    directory = ROOT / 'build/data/raw'
    directory.mkdir(parents=True, exist_ok=True)
    for key in ['frequency', 'dictionary'] + (['text'] if args.wikipedia else []):
        spec = sources[key]
        destination = directory / spec['file']
        if not destination.exists():
            temporary = destination.with_suffix(destination.suffix + '.part')
            print('Downloading', spec['id'], flush=True)
            urllib.request.urlretrieve(spec['url'], temporary)
            if temporary.stat().st_size != spec['bytes'] or digest(temporary) != spec['sha256']:
                temporary.unlink()
                raise ValueError('Source checksum mismatch: ' + key)
            temporary.replace(destination)
        if destination.stat().st_size != spec['bytes'] or digest(destination) != spec['sha256']:
            raise ValueError('Source checksum mismatch: ' + key)
    if not args.download_only:
        output = ROOT / 'build/data/engine/dictionary'
        if output.exists():
            raise ValueError('Dictionary already exists; move it aside before rebuilding')
        subprocess.run([sys.executable, str(ROOT / 'Packages/CorpusIME/Python/prepare_dictionary.py'), '--output', str(output)], check=True)
        subprocess.run([sys.executable, str(ROOT / 'Scripts/generate-word-frequency.py')], check=True)


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


if __name__ == '__main__':
    main()
