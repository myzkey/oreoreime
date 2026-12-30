#!/usr/bin/env python3
"""Add everyday sentences from Tatoeba to the word models made from Wikipedia.

Which words follow each other in an encyclopedia says little about messages.
Each sentence counts once: counted more often, common words make every pair
that was never seen look wrong. One in twenty is left out for good, so that
conversion can be measured with it.
"""
import argparse
import bz2
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import shutil
import struct
import unicodedata
import zlib

ROOT = Path(__file__).resolve().parents[3]
ENGINE = ROOT / 'build/data/engine'
CONTENT = {'名詞', '動詞', '形容詞', '副詞', '形状詞'}


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def bare(text):
    return re.sub('[。、！？!?「」 ]', '', unicodedata.normalize('NFKC', text))


def is_left_out(text):
    """The same sentence with other punctuation is left out as well."""
    return zlib.crc32(bare(text).encode()) % 20 == 0


def count(sentences, ids, words_of):
    """How often each word and pair is found: of all words, then of content words."""
    single, pairs = (Counter(), Counter()), (Counter(), Counter())
    for sentence in sentences:
        last = [0, 0]
        for surface, kind in words_of(sentence):
            index = ids.get(surface, 0)
            for model in (0, 1) if kind in CONTENT else (0,):
                if index:
                    single[model][index] += 1
                    if last[model]:
                        pairs[model][last[model] << 32 | index] += 1
                last[model] = index
    return single, pairs


def merged(model, single, pairs):
    """The model of WordModel in lib.rs, with the new counts added."""
    magic, size, known = struct.unpack_from('<8sII', model)
    if magic != b'OREWORD5' or len(model) != 16 + 4 * size + 12 * known:
        raise ValueError('Invalid word model')
    counts = list(struct.unpack_from(f'<{size}I', model, 16))
    for index, number in single.items():
        if index < size:
            counts[index] += number
    joined = dict(struct.iter_unpack('<QI', model[16 + 4 * size:]))
    for key, number in pairs.items():
        if key >> 32 < size and key & 0xffffffff < size:
            joined[key] = joined.get(key, 0) + number
    return (struct.pack('<8sII', magic, size, len(joined)) + struct.pack(f'<{size}I', *counts)
            + b''.join(struct.pack('<QI', key, joined[key]) for key in sorted(joined)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=ENGINE / 'everyday')
    args = parser.parse_args()
    if args.output.exists():
        raise SystemExit(f'{args.output} already exists; move it aside before rebuilding')
    source = json.loads((ROOT / 'Data/sources.lock.json').read_text())['sentences']
    archive = ROOT / 'build/data/raw' / source['file']
    if not archive.exists() or digest(archive) != source['sha256']:
        raise SystemExit(f'{archive} is missing or another version than in Data/sources.lock.json')
    import fugashi
    directory = ENGINE / 'orthography'
    tagger = fugashi.GenericTagger(f'-r "{directory}/dicrc" -d "{directory}"')
    vocabulary = json.loads((ENGINE / 'dictionary/vocabulary.json').read_text())
    with bz2.open(archive, 'rt') as stream:
        texts = [line.split('\t')[2] for line in stream]
    used = [unicodedata.normalize('NFKC', t) for t in texts if not is_left_out(t)]
    single, pairs = count(used, {word: i for i, word in enumerate(vocabulary)},
                          lambda text: [(w.surface, w.feature[0]) for w in tagger(text)])
    for index, name in enumerate(['word', 'content']):
        base, output = ENGINE / name, args.output / name
        data = merged((base / 'wordlm.bin').read_bytes(), single[index], pairs[index])
        output.mkdir(parents=True)
        (output / 'wordlm.bin').write_bytes(data)
        shutil.copytree(base / 'Licenses', output / 'Licenses')
        (output / 'Licenses/Tatoeba.txt').write_text('\n'.join(
            [source['credit'], source['license'], source['license_url'], source['terms_url'],
             'Changes: counts of words and pairs of words only; no sentence is kept.']) + '\n')
        manifest = json.loads((base / 'manifest.json').read_text())
        manifest['added'] = {'source': source, 'sentences': len(used), 'left_out': len(texts) - len(used),
                             'base_sha256': digest(base / 'wordlm.bin'),
                             'model_sha256': hashlib.sha256(data).hexdigest(), 'builder_sha256': digest(Path(__file__))}
        (output / 'manifest.json').write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + '\n')
        print(output / 'wordlm.bin', len(data))


if __name__ == '__main__':
    main()
