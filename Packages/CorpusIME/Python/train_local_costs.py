#!/usr/bin/env python3
"""Learn small corrections to what single dictionary words cost (local costs).

The ranking adds nine features of a path and the neural cost with ten weights
that are the same for every word, so it cannot say that one spelling of a
reading is usually meant where another is about as cheap. This learns one
correction for a few dictionary words, each known by its reading, spelling and
left context. The search adds it to the word's lexical cost
(`src/local_costs.rs`, `--local-costs`); without the file nothing changes.

    train_local_costs.py sentences          # the training sentences
    train_local_costs.py pools SET OUTPUT   # what the search finds for each
    train_local_costs.py fit TRAIN... --dev DEV  # learn, choose on DEV, write the table

The training sentences are from Tatoeba, but none of the one in twenty that
the models never saw (add_sentences.py), so none of the development or
hold-out sentences, and no reading of those. The models saw these sentences,
so their features look better here than on new text; that makes the table
smaller, not the measurement wrong. The hold-out set is never used here.

The loss is the negative log of the share of the right spellings in a
softmax over the candidates of the search (CRF-like over a fixed pool). Each
right spelling is one path, the best the search found for it, so the many
paths of an answer count as one. Nothing is learned for a word unless it
tells right from wrong candidates in at least `--support` sentences; words
that are not in the dictionary (kana as typed, kana runs, numbers) are never
corrected. Corrections are pulled to zero (L1 and L2) and capped."""
import argparse
import bz2
from collections import Counter
import gzip
import hashlib
import itertools
import json
from pathlib import Path
import random
import re
import subprocess
import sys
import unicodedata

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
from add_sentences import bare, is_left_out  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
FORMAT = 'oreoreime-local-costs-1'
LARGEST = 10.0
TATOEBA = ROOT / 'build/data/raw/tatoeba-jpn-20261230.tsv.bz2'
SETS = ROOT / 'build/quality/sentences'
OUTPUT = ROOT / 'build/data/local-costs'
KANJI = re.compile('[\u3400-\u9fff\uf900-\ufaff々]')
#: Candidates kept for each sentence, cheapest first; the right ones are always kept.
KEPT = 128


def digest(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def training_sentences(archive, tagger, count, seed, left_out_readings):
    """Readings as make_sets in ime_quality/sentences.py makes them, of the sentences the models saw."""
    held = {}
    with bz2.open(archive, 'rt', encoding='utf-8') as stream:
        for line in stream:
            text = line.split('\t')[2]
            if is_left_out(text):
                continue
            plain = bare(text)
            words = tagger(plain)
            reading = ''.join(w.feature[20] if len(w.feature) > 20 and w.feature[20] not in ('*', '') else 'X' for w in words)
            reading = ''.join(chr(ord(c) - 96) if 'ァ' <= c <= 'ヶ' else c for c in reading)
            if 4 <= len(reading) <= 16 and re.fullmatch('[ぁ-ゖー]+', reading) and KANJI.search(plain) and reading not in left_out_readings:
                held.setdefault(reading, plain)
    keys = sorted(held)
    random.Random(seed).shuffle(keys)
    return [[key, held[key]] for key in (keys[:count] if count else keys)]


def command_sentences(args):
    import fugashi
    folder = ROOT / 'build/data/engine/orthography'
    left_out = {}
    for name in ('development', 'holdout'):
        for reading, sentence in json.loads((SETS / f'{name}.json').read_text()):
            left_out[reading] = sentence
    items = training_sentences(args.archive, fugashi.GenericTagger(f'-r "{folder}/dicrc" -d "{folder}"'), args.count, args.seed, set(left_out))
    sentences = set(left_out.values())
    if any(reading in left_out or sentence in sentences or is_left_out(sentence) for reading, sentence in items):
        raise SystemExit('a training sentence is among the left-out ones')
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(items, ensure_ascii=False) + '\n')
    print(json.dumps({'sentences': len(items), 'output': str(args.output), 'archive_sha256': digest(args.archive),
                      'seed': args.seed, 'sha256': digest(args.output)}))


def answers(sentence, rows):
    from ime_quality.sentences import spellings
    return spellings(sentence, rows)


def search_command(profile, binary, extra):
    return [str(binary), *profile['base_arguments'], *extra, '--trace']


def command_pools(args):
    """For each sentence: the cheapest candidates, their cost before any correction, and their words."""
    from scorer import Scorer
    import worker
    from ime_quality.sentences import read_set, variants
    profile = json.loads(args.profile.read_text())
    rows = [row for row in variants() if row['status'] == 'approved']
    items = read_set(args.set)
    if args.limit:
        items = items[:args.limit]
    scorer = Scorer(Path(profile['model']), batch_tokens=profile.get('neural_batch_tokens', 1024))
    process = subprocess.Popen(search_command(profile, args.binary, args.search), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               text=True, bufsize=1)
    found, missing = [], 0
    try:
        for number, (reading, sentence) in enumerate(items):
            process.stdin.write(json.dumps({'reading': reading, 'limit': 100, 'paths': True}, ensure_ascii=False) + '\n')
            process.stdin.flush()
            line = process.stdout.readline()
            if not line.startswith('OREOREIME:'):
                raise SystemExit('the search did not answer')
            alternatives = json.loads(line[10:])['alternatives']
            key = worker.normalized(reading)
            long = sum('ぁ' <= c <= 'ヿ' for c in key) > profile['short_length']
            weights = profile['long_weights'] if long else profile['short_weights']
            costs = worker.neural_costs(scorer, alternatives, weights, profile['neural_limit'])
            right = answers(sentence, rows)
            scored = []
            for alternative, cost in zip(alternatives, costs):
                surface = unicodedata.normalize('NFC', alternative['surface'])
                total = sum(a * b for a, b in zip([*alternative['features'], cost], weights))
                scored.append((total, surface, alternative['words']))
            scored.sort(key=lambda value: (value[0], value[1]))
            kept = [value for i, value in enumerate(scored) if i < KEPT or value[1] in right]
            if not any(surface in right for _, surface, _ in kept):
                missing += 1
            found.append({'reading': reading, 'sentence': sentence, 'w0': weights[0],
                          'candidates': [[round(total, 4), surface, [[r, s, left] for r, s, left, made in words if made == 0]]
                                         for total, surface, words in kept],
                          'right': [i for i, (_, surface, _) in enumerate(kept) if surface in right]})
            if number % 500 == 0:
                print(f'{number}/{len(items)}', file=sys.stderr, flush=True)
    finally:
        process.stdin.close()
        process.wait()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with gzip.open(args.output, 'wt', encoding='utf-8') as stream:
        json.dump({'set': str(args.set), 'set_sha256': digest(args.set), 'search': args.search, 'sentences': found}, stream, ensure_ascii=False)
    print(json.dumps({'sentences': len(found), 'right_not_in_pool': missing, 'output': str(args.output)}))


class Pools:
    """Fixed pools as flat arrays: one row per candidate, one entry per word of it."""

    def __init__(self, sentences, vocabulary, grow):
        base, owner, right, entry_candidate, entry_key = [], [], [], [], []
        starts, scales = [0], []
        self.sentences = []
        for sentence in sentences:
            if not sentence['right']:
                continue
            self.sentences.append(sentence)
            index = len(starts) - 1
            for number, (total, _, words) in enumerate(sentence['candidates']):
                candidate = len(base)
                base.append(total)
                owner.append(index)
                right.append(number in sentence['right'])
                scales.append(sentence['w0'])
                for word in words:
                    key = tuple(word)
                    if key not in vocabulary:
                        if not grow:
                            continue
                        vocabulary[key] = len(vocabulary)
                    entry_candidate.append(candidate)
                    entry_key.append(vocabulary[key])
            starts.append(len(base))
        self.base = np.array(base, float)
        self.owner = np.array(owner, np.int64)
        self.right = np.array(right, bool)
        self.scale = np.array(scales, float)
        self.starts = np.array(starts[:-1], np.int64)
        self.count = len(starts) - 1
        self.entry_candidate = np.array(entry_candidate, np.int64)
        self.entry_key = np.array(entry_key, np.int64)
        self.surfaces = [c[1] for s in self.sentences for c in s['candidates']]

    def scores(self, costs):
        added = np.bincount(self.entry_candidate, weights=costs[self.entry_key], minlength=len(self.base))
        return self.base + self.scale * added

    def first(self, costs):
        """How many sentences have a right spelling first, ties broken by spelling as the worker does."""
        scores = self.scores(costs)
        best = np.full(self.count, np.inf)
        np.minimum.at(best, self.owner, scores)
        right = 0
        for index in range(self.count):
            lo = self.starts[index]
            hi = self.starts[index + 1] if index + 1 < self.count else len(self.base)
            values = scores[lo:hi]
            ties = np.flatnonzero(values == values.min())
            chosen = min(ties, key=lambda i: self.surfaces[lo + i])
            right += bool(self.right[lo + chosen])
        return right

    def loss_and_gradient(self, costs, temperature):
        scores = -self.scores(costs) / temperature
        top = np.full(self.count, -np.inf)
        np.maximum.at(top, self.owner, scores)
        p = np.exp(scores - top[self.owner])
        total = np.bincount(self.owner, weights=p, minlength=self.count)
        good = np.bincount(self.owner, weights=p * self.right, minlength=self.count)
        loss = float(np.sum(np.log(total) - np.log(good)))
        # d loss / d score of a candidate, with score = -(cost)/temperature.
        share = p / total[self.owner] - self.right * p / good[self.owner]
        per_candidate = -share * self.scale / temperature
        gradient = np.bincount(self.entry_key, weights=per_candidate[self.entry_candidate], minlength=len(costs))
        return loss, gradient

    def support(self, size):
        """In how many sentences each word is in the cheapest right candidate or
        the cheapest wrong one, but not in both: only those can be learned."""
        counts = np.zeros(size, np.int64)
        bounds = np.searchsorted(self.entry_candidate, np.arange(len(self.base) + 1))
        for index, sentence in enumerate(self.sentences):
            lo = self.starts[index]
            right = [lo + i for i in sentence['right']]
            wrong = [lo + i for i in range(len(sentence['candidates'])) if lo + i not in right]
            if not wrong:
                continue
            keys = lambda c: set(self.entry_key[bounds[c]:bounds[c + 1]].tolist())
            for key in keys(min(right, key=lambda c: self.base[c])) ^ keys(min(wrong, key=lambda c: self.base[c])):
                counts[key] += 1
        return counts


def fit(pools, size, allowed, temperature, l1, l2, cap, steps, rate):
    """Proximal gradient descent: a step, then the L1 pull to zero, then the cap."""
    costs = np.zeros(size)
    m = np.zeros(size)
    v = np.zeros(size)
    for step in range(1, steps + 1):
        _, gradient = pools.loss_and_gradient(costs, temperature)
        gradient = gradient / pools.count + l2 * costs
        gradient[~allowed] = 0
        m = 0.9 * m + 0.1 * gradient
        v = 0.999 * v + 0.001 * gradient ** 2
        costs = costs - rate * (m / (1 - 0.9 ** step)) / (np.sqrt(v / (1 - 0.999 ** step)) + 1e-8)
        costs = np.sign(costs) * np.maximum(np.abs(costs) - rate * l1, 0)
        costs = np.clip(costs, -cap, cap)
        costs[~allowed] = 0
    return costs


def load(path):
    with gzip.open(path, 'rt', encoding='utf-8') as stream:
        return json.load(stream)


def command_fit(args):
    parts, dev_data = [load(path) for path in args.train], load(args.dev)
    train_data = {'sentences': [s for part in parts for s in part['sentences']],
                  'set_sha256': [part['set_sha256'] for part in parts]}
    vocabulary = {}
    train = Pools(train_data['sentences'], vocabulary, grow=True)
    dev = Pools(dev_data['sentences'], vocabulary, grow=False)
    size = len(vocabulary)
    support = train.support(size)
    zero = np.zeros(size)
    report = {'train': {'sentences': len(train_data['sentences']), 'usable': train.count, 'first_before': train.first(zero)},
              'dev': {'sentences': len(dev_data['sentences']), 'usable': dev.count, 'first_before': dev.first(zero)}, 'trials': []}
    best = None
    for temperature, l1, l2, cap, minimum in itertools.product(args.temperature, args.l1, args.l2, args.cap, args.support):
        costs = fit(train, size, support >= minimum, temperature, l1, l2, cap, args.steps, args.rate)
        trial = {'temperature': temperature, 'l1': l1, 'l2': l2, 'cap': cap, 'support': minimum, 'words': int(np.count_nonzero(costs)),
                 'train_first': train.first(costs), 'dev_first': dev.first(costs)}
        report['trials'].append(trial)
        print(json.dumps(trial), file=sys.stderr, flush=True)
        # The fewest words of the best on the development sentences.
        if best is None or (trial['dev_first'], -trial['words']) > (best[0]['dev_first'], -best[0]['words']):
            best = (trial, costs)
    trial, costs = best
    report['chosen'] = trial
    keys = sorted(vocabulary, key=vocabulary.get)
    words = sorted(([*keys[i], round(float(costs[i]), 3)] for i in np.flatnonzero(costs)), key=lambda w: (w[0], w[1], w[2]))
    words = [w for w in words if w[3] != 0]
    table = {'format': FORMAT,
             'description': 'Corrections to the lexical cost of single dictionary words, added by the search (src/local_costs.rs).',
             'provenance': {'sentences': 'Tatoeba Japanese sentences (CC BY 2.0 FR), none of the one in twenty left out for measuring; '
                                         'readings from the UniDic morphology dictionary in build/data/engine/orthography',
                            'candidates': 'the search and ranking of build/engine/profile.json over the dictionary in build/data/engine/dictionary',
                            'dictionary_manifest_sha256': digest(ROOT / 'build/data/engine/dictionary/manifest.json'),
                            'training_set_sha256': train_data['set_sha256'], 'development_set_sha256': dev_data['set_sha256'],
                            'holdout_used': False, 'program': 'Packages/CorpusIME/Python/train_local_costs.py',
                            'program_sha256': digest(__file__)},
             'settings': {'temperature': trial['temperature'], 'l1': trial['l1'], 'l2': trial['l2'], 'cap': trial['cap'],
                          'support': trial['support'], 'steps': args.steps, 'rate': args.rate, 'kept_candidates': KEPT},
             'result': {k: v for k, v in report.items() if k != 'trials'},
             'words': words}
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(table, ensure_ascii=False, indent=1) + '\n')
    report['output'] = str(args.output)
    report['sha256'] = digest(args.output)
    print(json.dumps(report, ensure_ascii=False))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    item = commands.add_parser('sentences', help='the training sentences')
    item.add_argument('--archive', type=Path, default=TATOEBA)
    item.add_argument('--count', type=int, default=0, help='at most this many (default: all)')
    item.add_argument('--seed', type=int, default=79)
    item.add_argument('--output', type=Path, default=OUTPUT / 'training.json')
    item = commands.add_parser('pools', help='what the search finds for each sentence')
    item.add_argument('set', type=Path)
    item.add_argument('output', type=Path)
    item.add_argument('--profile', type=Path, default=ROOT / 'build/engine/profile.json')
    item.add_argument('--binary', type=Path, default=ROOT / 'Packages/CorpusIME/target/release/oreoreime-corpus')
    item.add_argument('--search', nargs='*', default=[], help='more arguments for the search, such as --local-costs FILE')
    item.add_argument('--limit', type=int, default=0)
    item = commands.add_parser('fit', help='learn on TRAIN, choose the settings on DEV, write the table')
    item.add_argument('train', type=Path, nargs='+', help='pools of the training sentences')
    item.add_argument('--dev', type=Path, required=True, help='pools of the development sentences')
    item.add_argument('--output', type=Path, default=OUTPUT / 'local-costs.json')
    item.add_argument('--temperature', type=float, nargs='+', default=[1.0, 3.0])
    item.add_argument('--l1', type=float, nargs='+', default=[0.0, 0.01])
    item.add_argument('--l2', type=float, nargs='+', default=[1e-5, 1e-4])
    item.add_argument('--support', type=int, nargs='+', default=[2, 4])
    item.add_argument('--cap', type=float, nargs='+', default=[1.5, 3.0])
    item.add_argument('--steps', type=int, default=200)
    item.add_argument('--rate', type=float, default=0.05)
    args = parser.parse_args()
    {'sentences': command_sentences, 'pools': command_pools, 'fit': command_fit}[args.command](args)


if __name__ == '__main__':
    main()
