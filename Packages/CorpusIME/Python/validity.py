"""Whether a candidate after the first looks like broken Japanese: 美術観 for
美術館, 一書 for 一緒, ガメン設計. A small logistic model over how the words of
the candidate are found in the everyday sentences, compared with the first
candidate. What it doubts is put after the others of the first page; nothing
is taken away, and the first candidate never moves.

Trained by train_validity.py; the weights are in Data/candidate-validity.json."""
import hashlib
import json
import math
from pathlib import Path
import re
import struct

import numpy as np

NAMES = ('tokens', 'unk', 'single', 'kata', 'minlog', 'meanlog', 'pairs', 'npairs', 'readok', 'trans', 'len', 'kanji', 'kana', 'ascii',
         'rank', 'logrank', 'first', 'd_minlog', 'd_meanlog', 'd_pairs', 'd_npairs', 'd_trans', 'd_single', 'd_unk', 'd_tokens')
COMPARED = ('minlog', 'meanlog', 'pairs', 'npairs', 'trans', 'single', 'unk', 'tokens')


def char_type(c):
    if '\u3041' <= c <= '\u309f':
        return 'h'
    if '\u30a0' <= c <= '\u30ff':
        return 'k'
    if '\u4e00' <= c <= '\u9fff' or c == '々':
        return 'K'
    return 'a' if c.isascii() else 'o'


def hiragana(text):
    return ''.join(chr(ord(c) - 96) if 'ァ' <= c <= 'ヶ' else c for c in text)


def word_hash(surface):
    return int.from_bytes(hashlib.blake2b(surface.encode(), digest_size=8).digest(), 'little')


def make_lexicon(vocabulary, model, output):
    """What Words needs, in a small file: the words by a hash of each, how
    often each is found, and which pairs are found. Made once per dictionary."""
    surfaces = json.loads(Path(vocabulary).read_text())
    data = Path(model).read_bytes()
    if data[:8] != b'OREWORD5':
        raise ValueError('Not a word model')
    count, pairs = struct.unpack_from('<II', data, 8)
    hashes = np.array([word_hash(surface) for surface in surfaces[:count]], np.uint64)
    order = np.argsort(hashes, kind='stable')
    found = np.frombuffer(data, [('k', '<u8'), ('c', '<u4')], pairs, 16 + 4 * count)['k']
    output = Path(output)
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open('wb') as stream:
        np.savez(stream, hashes=hashes[order], ids=order.astype(np.uint32), single=np.frombuffer(data, '<u4', count, 16).copy(),
                 pairs=np.ascontiguousarray(found))


class Words:
    """How often each word, and each pair of words, is in the everyday sentences."""

    def __init__(self, lexicon):
        with np.load(lexicon) as found:
            self.hashes, self.ids, self.single, self.pairs = (found[name] for name in ('hashes', 'ids', 'single', 'pairs'))

    def known(self, surface):
        key = np.uint64(word_hash(surface))
        place = int(np.searchsorted(self.hashes, key))
        index = int(self.ids[place]) if place < len(self.hashes) and self.hashes[place] == key else 0
        return index if 0 < index < len(self.single) else 0

    def log(self, index):
        return math.log1p(int(self.single[index])) if index else 0.0

    def pair(self, first, second):
        key = np.uint64(first) << np.uint64(32) | np.uint64(second)
        place = int(np.searchsorted(self.pairs, key))
        return place < len(self.pairs) and self.pairs[place] == key


def describe(tagger, words, reading, surface):
    found = tagger(surface)
    pieces = [word.surface for word in found]
    ids = [words.known(piece) for piece in pieces]
    logs = [words.log(index) for index in ids]
    pairs = [words.pair(a, b) for a, b in zip(ids, ids[1:]) if a and b]
    said = ''.join(w.feature[20] if len(w.feature) > 20 and w.feature[20] not in ('*', '') else w.surface for w in found)
    types = [char_type(c) for c in surface]
    typed = re.sub('[a-zA-Z]+$', '', reading)
    return {'tokens': len(pieces), 'unk': sum(1 for w, index in zip(found, ids) if w.is_unk or not index),
            'single': sum(1 for p in pieces if len(p) == 1 and char_type(p) == 'K'), 'kata': sum(1 for p in pieces if all(char_type(c) == 'k' for c in p)),
            'minlog': min(logs) if logs else 0.0, 'meanlog': sum(logs) / len(logs) if logs else 0.0,
            'pairs': sum(pairs) / len(pairs) if pairs else 1.0, 'npairs': len(pairs) - sum(pairs),
            'readok': float(hiragana(said) in (typed, reading)), 'trans': sum(a != b for a, b in zip(types, types[1:])), 'len': len(surface),
            'kanji': types.count('K') / max(1, len(types)), 'kana': types.count('h') / max(1, len(types)), 'ascii': float(surface.isascii())}


def features(tagger, words, reading, surface, rank, first, described=None):
    own = describe(tagger, words, reading, surface)
    top = described if described is not None else describe(tagger, words, reading, first)
    values = {**own, 'rank': rank, 'logrank': math.log(rank), 'first': float(rank == 1)}
    values.update({'d_' + name: own[name] - top[name] for name in COMPARED})
    return [values[name] for name in NAMES]


class Validity:
    def __init__(self, configuration):
        import fugashi
        weights = json.loads(Path(configuration['weights']).read_text())
        if tuple(weights['names']) != NAMES:
            raise ValueError('The validity weights are for other features')
        self.weights, self.bias = np.array(weights['weights']), float(weights['bias'])
        self.mean, self.scale = np.array(weights['mean']), np.array(weights['scale'])
        if not np.all(self.scale > 0) or not np.all(np.isfinite([*self.weights, self.bias, *self.mean])):
            raise ValueError('Invalid validity weights')
        self.threshold, self.window = float(configuration['threshold']), int(configuration['window'])
        if not 0.5 <= self.threshold < 1 or not 2 <= self.window <= 100:
            raise ValueError('Invalid validity settings')
        directory = Path(configuration['morphology'])
        self.tagger = fugashi.GenericTagger(f'-r "{directory}/dicrc" -d "{directory}"')
        self.words = Words(configuration['lexicon'])

    def doubt(self, reading, surface, rank, first, described=None):
        values = (np.array(features(self.tagger, self.words, reading, surface, rank, first, described)) - self.mean) / self.scale
        score = float(values @ self.weights) + self.bias
        # Not known is not doubted.
        return 1 / (1 + math.exp(-score)) if math.isfinite(score) else 0.0

    def reorder(self, result, reading):
        """The doubted ones of the first WINDOW go after the others there."""
        if len(result) < 3:
            return result
        top = describe(self.tagger, self.words, reading, result[0])
        kept, doubted = [result[0]], []
        for rank, surface in enumerate(result[1:self.window], 2):
            # Letters as typed, English spellings and symbols are offered on purpose.
            sure = surface == reading or not any(char_type(c) in 'hkK' for c in surface)
            (kept if sure or self.doubt(reading, surface, rank, result[0], top) < self.threshold else doubted).append(surface)
        return kept + doubted + result[self.window:]
