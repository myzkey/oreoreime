#!/usr/bin/env python3
"""Add everyday sentences from Tatoeba to the models made from Wikipedia.

Which words follow each other in an encyclopedia says little about messages.
Each sentence counts once: counted more often, common words make every pair
that was never seen look wrong. One in twenty is left out for good, so that
conversion can be measured with it. The character model is mixed, so that a
small source does not make what Wikipedia knows look unlikely.
"""
import argparse
import bz2
from collections import Counter
import hashlib
import math
import json
from pathlib import Path
import re
import shutil
import struct
import unicodedata
import zlib

ROOT = Path(__file__).resolve().parents[3]
ENGINE = ROOT / 'build/data/engine'
SHARE = 0.15
BACKOFF = -math.log(0.4)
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


def characters(text):
    """As candidates are written: no full-width figures or letters, no full stop."""
    text = unicodedata.normalize('NFC', text)
    wide = lambda c: '０' <= c <= '９' or 'Ａ' <= c <= 'Ｚ' or 'ａ' <= c <= 'ｚ'
    return ''.join(chr(ord(c) - 0xfee0) if wide(c) else c for c in text).rstrip('。')


def character_model(texts, minimum=2, tau=10.0):
    """Costs of one, two and three characters, smoothed as for context.bin."""
    counts, contexts = [Counter(), Counter(), Counter()], [Counter(), Counter()]
    for text in texts:
        codes = [0, 0, *map(ord, characters(text)), 0]
        for a, b, c in zip(codes, codes[1:], codes[2:]):
            counts[0][c] += 1
            counts[1][b << 21 | c] += 1
            counts[2][a << 42 | b << 21 | c] += 1
            contexts[0][b] += 1
            contexts[1][a << 21 | b] += 1
    total, kinds = sum(counts[0].values()), len(counts[0]) + 1
    one = {k: (v + .1) / (total + .1 * kinds) for k, v in counts[0].items()}
    two = {k: (v + tau * one[k & 0x1fffff]) / (contexts[0][k >> 21] + tau) for k, v in counts[1].items()}
    three = {k: (v + tau * two[k & 0x3ffffffffff]) / (contexts[1][k >> 21] + tau) for k, v in counts[2].items()}
    kept = lambda p, c: {k: -math.log(v) for k, v in p.items() if c is None or c[k] >= minimum}
    return [kept(one, None), kept(two, counts[1]), kept(three, counts[2])], -math.log(.1 / (total + .1 * kinds))


def read_model(data):
    magic, *sizes = struct.unpack_from('<8s3I', data)
    unknown, offset, tables = struct.unpack_from('<d', data, 20)[0], 28, []
    if magic != b'ORELM3\0\0' or len(data) != 28 + 12 * sum(sizes):
        raise ValueError('Invalid character model')
    for size in sizes:
        tables.append(dict(struct.iter_unpack('<Qf', data[offset:offset + 12 * size])))
        offset += 12 * size
    return tables, unknown


def cost(model, key, order):
    """As LanguageModel::next in language_model.rs."""
    tables, unknown = model
    found = tables[0].get(key & 0x1fffff, unknown)
    for table in tables[1:order + 1]:
        stored = table.get(key & (0x3ffffffffff if table is tables[1] else 0xffffffffffffffff))
        found = found + BACKOFF if stored is None else stored
    return found


def mixed(base, own, share=SHARE):
    """Both models as one: the probabilities are mixed, then written as costs."""
    mix = lambda a, b: -math.log((1 - share) * math.exp(-a) + share * math.exp(-b))
    tables = [{k: mix(cost(base, k, i), cost(own, k, i)) for k in base[0][i].keys() | own[0][i].keys()} for i in range(3)]
    unknown = mix(base[1], own[1])
    return (struct.pack('<8s3Id', b'ORELM3\0\0', *map(len, tables), unknown)
            + b''.join(struct.pack('<Qf', k, max(0.0, t[k])) for t in tables for k in sorted(t)))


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
    # Characters as they are written: NFKC would turn ！ into !.
    kept = [text for text in texts if not is_left_out(text)]
    context = mixed(read_model((ENGINE / 'context/context.bin').read_bytes()), character_model(kept))
    for name, file, make in [('word', 'wordlm.bin', lambda data: merged(data, single[0], pairs[0])),
                             ('content', 'wordlm.bin', lambda data: merged(data, single[1], pairs[1])),
                             ('context', 'context.bin', lambda data: context)]:
        base, output = ENGINE / name, args.output / name
        data = make((base / file).read_bytes())
        output.mkdir(parents=True)
        (output / file).write_bytes(data)
        shutil.copytree(base / 'Licenses', output / 'Licenses')
        (output / 'Licenses/Tatoeba.txt').write_text('\n'.join(
            [source['credit'], source['license'], source['license_url'], source['terms_url'],
             'Changes: counts of words, pairs of words and characters only; no sentence is kept.']) + '\n')
        manifest = json.loads((base / 'manifest.json').read_text())
        manifest['added'] = {'source': source, 'sentences': len(used), 'left_out': len(texts) - len(used),
                             'base_sha256': digest(base / file),
                             'model_sha256': hashlib.sha256(data).hexdigest(), 'builder_sha256': digest(Path(__file__))}
        (output / 'manifest.json').write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + '\n')
        print(output / file, len(data))


if __name__ == '__main__':
    main()
