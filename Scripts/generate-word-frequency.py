#!/usr/bin/env python3
"""Store how often each word of the dictionary is found in the NWJC web corpus.

The result is read by Packages/CorpusIME/src/rarity.rs. Its source is the one
that the dictionary was built from, so no other data is needed.
"""
import hashlib
import io
import json
import math
from pathlib import Path
import shutil
import struct
import sys
import unicodedata
import zipfile

ROOT = Path(__file__).resolve().parents[1]
DICTIONARY, OUTPUT = ROOT / 'build/data/engine/dictionary', ROOT / 'build/data/engine/frequency'


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def encoded(vocabulary, lines):
    """A header, then ten times the logarithm of count + 1 for each word."""
    ids, counts = {word: i for i, word in enumerate(vocabulary)}, [0] * len(vocabulary)
    for line in lines:
        surface, count = line.rstrip('\r\n').rsplit('\t', 1)
        index = ids.get(unicodedata.normalize('NFC', surface))
        if index:
            counts[index] += int(count)
    return struct.pack('<8sII', b'OREFREQ1', len(counts), 0) + bytes(
        min(255, round(10 * math.log(count + 1))) for count in counts)


def main():
    source = json.loads((ROOT / 'Data/sources.lock.json').read_text())['frequency']
    archive = ROOT / 'build/data/raw' / source['file']
    if not archive.exists() or digest(archive) != source['sha256']:
        raise SystemExit('Run Scripts/prepare-engine-data.py first')
    if OUTPUT.exists():
        raise SystemExit(f'{OUTPUT} already exists; move it aside before rebuilding')
    words = DICTIONARY / 'vocabulary.json'
    with zipfile.ZipFile(archive) as z, z.open('NWJC-surface-1gram.txt') as stream:
        data = encoded(json.loads(words.read_text()), io.TextIOWrapper(stream, encoding='utf-8'))
    OUTPUT.mkdir(parents=True)
    (OUTPUT / 'frequency.bin').write_bytes(data)
    (OUTPUT / 'Licenses').mkdir()
    shutil.copy(DICTIONARY / 'Licenses/NWJC.txt', OUTPUT / 'Licenses/NWJC.txt')
    (OUTPUT / 'manifest.json').write_text(json.dumps({
        'version': 1, 'source': source, 'vocabulary_sha256': digest(words),
        'frequency_sha256': hashlib.sha256(data).hexdigest(),
        'changes': 'Counts of the words of the dictionary only, as rounded logarithms',
    }, ensure_ascii=False, indent=2) + '\n')
    print(OUTPUT / 'frequency.bin')


if __name__ == '__main__':
    sys.exit(main())
