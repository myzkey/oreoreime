#!/usr/bin/env python3
"""Learn the ranking stage of CorpusIME v2 (v2_ranking.py): validity and
preference as two outputs, and choose by measurement between one model with
two heads and two separate models.

    train_v2_ranking.py pools SET OUTPUT [--split] [--count N]
    train_v2_ranking.py judged LABELS OUTPUT
    train_v2_ranking.py made OUTPUT [--count N] [--seed S]
    train_v2_ranking.py fit --train POOLS... --judged JUDGED --dev POOLS... --output MODEL

pools: what the search of v2 finds for each [reading, sentence] of SET, the
best POOL of the present ranking with their features, and which of them are
right (the sentence, or a way of writing it approved in
Data/orthographic-variants.tsv). With --split each sentence is cut at a word
boundary near its middle: the first part is the left context, the rest is
the reading, as if typed after it. Only made-up or licensed sentences
(Tatoeba, CC BY 2.0 FR).

made: pools of made-up inputs (Tools/IMEQuality/vocabulary.tsv, written for
this project, MIT): single words, short phrases and the short sentences of
the generator, whose right spellings are those the generator accepts. Only
its train side, and no reading of any fixed dataset (benchmark-v1 and the
others in Data/quality/datasets.json), so that the hold-out side of a
benchmark is never learned from and its open side can still choose settings.

judged: the features of candidates that were judged valid or invalid
(train_validity.py's table). Unsure ones are left out.

fit: preference is learned from the pools: a softmax over the pool, in which
every right spelling counts (several may be right) and the others are only
compared with them, never called wrong. Validity is learned from the judged
candidates only: those judged invalid are its only negatives, and the right
spellings of the pools are kept as valid. Homophones, unknown words, ways of
writing, and candidates nobody judged are never negatives of validity.
Settings are chosen on the development pools and by cross-validation of
the judged table; the hold-out sentences are never read here."""
import argparse
import csv
import gzip
import hashlib
import json
from pathlib import Path
import random
import subprocess
import sys
import time
import unicodedata

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
import v2_ranking  # noqa: E402
import worker  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
POOL = 32
WINDOW = 20


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def profile():
    value = json.loads((ROOT / 'build/engine/profile.json').read_text())
    if 'lexicon' not in value.get('validity', {}):
        raise SystemExit('build/engine is for the worker in Rust, which has no v2 ranking: run cargo xtask configure-engine --engine python')
    value['engine'] = 'v2'
    return value


def search(readings, configuration):
    """The answer of v2's search, with what the ranking needs, for each reading."""
    request = ''.join(json.dumps({'reading': r, 'limit': 100, 'id': i + 1}, ensure_ascii=False) + '\n' for i, r in enumerate(readings))
    done = subprocess.run([str(ROOT / 'Packages/CorpusIME/target/release/oreoreime-corpus'), *worker.engine_arguments(configuration), '--trace'],
                          input=request, capture_output=True, text=True, check=True)
    answers = [json.loads(line[10:]) for line in done.stdout.splitlines() if line.startswith('OREOREIME:')]
    if len(answers) != len(readings):
        raise SystemExit('the search did not answer every reading')
    for answer in answers:
        if answer.get('engine') != 'v2' or tuple(answer.get('typedFeatures', ())) != v2_ranking.TYPED:
            raise SystemExit('v2 did not answer, or without the typed features')
    return answers


def split(items, tagger):
    """[context, reading, sentence] from [reading, sentence]: cut between words
    near the middle, so that the rest has at least four kana and a kanji."""
    import re
    kanji = re.compile('[\u3400-\u9fff\uf900-\ufaff々]')
    made = []
    for reading, sentence in items:
        words = tagger(sentence)
        said = [worker.normalized(w.feature[20]) if len(w.feature) > 20 and w.feature[20] not in ('*', '') else None for w in words]
        if None in said or ''.join(said) != reading or len(words) < 3:
            continue
        best = None
        for cut in range(1, len(words)):
            context = ''.join(w.surface for w in words[:cut])
            rest = ''.join(w.surface for w in words[cut:])
            rest_reading = ''.join(said[cut:])
            if len(context) >= 2 and len(rest_reading) >= 4 and kanji.search(rest):
                distance = abs(len(context) - len(rest))
                if best is None or distance < best[0]:
                    best = (distance, context, rest_reading, rest)
        if best:
            made.append(best[1:])
    return made


class Spellings:
    def __init__(self):
        from ime_quality import sentences
        self.sentences = sentences
        self.rows = [row for row in sentences.variants() if row['status'] == 'approved']

    def __call__(self, sentence):
        return self.sentences.spellings(sentence, self.rows)


def pools(arguments):
    from scorer import Scorer
    configuration = profile()
    items = json.loads(arguments.set.read_text())
    if arguments.count and len(items) > arguments.count:
        items = random.Random(arguments.seed).sample(items, arguments.count)
    scorer = Scorer(Path(configuration['model']), batch_tokens=configuration.get('neural_batch_tokens', 1024))
    extractor = v2_ranking.Extractor(configuration['validity'], scorer)
    if arguments.split:
        items = split(items, extractor.tagger)
    else:
        items = [(None, reading, sentence) for reading, sentence in items]
    right = Spellings()
    answers = search([reading for _, reading, _ in items], configuration)
    started, records = time.perf_counter(), []
    for number, ((context, reading, sentence), payload) in enumerate(zip(items, answers)):
        alternatives = payload['alternatives']
        if not alternatives:
            continue
        key = worker.normalized(reading)
        weights = configuration['long_weights'] if sum('ぁ' <= c <= 'ヿ' for c in key) > configuration['short_length'] else configuration['short_weights']
        costs = worker.neural_costs(scorer, alternatives, weights, configuration['neural_limit'])
        found = extractor.prepare(alternatives, costs, weights, key, POOL, context)
        wanted = right(sentence)
        surfaces = [v2_ranking.nfc(alternatives[i]['surface']) for i in found.pool]
        records.append({'reading': key, 'context': context, 'sentence': sentence, 'surfaces': surfaces,
                        'totals': [found.totals[i] for i in found.pool], 'rows': [found.row(i) for i in found.pool],
                        'right': [s in wanted for s in surfaces], 'searched': any(v2_ranking.nfc(a['surface']) in wanted for a in alternatives)})
        if number % 500 == 0:
            print(f'{number}/{len(items)} {time.perf_counter() - started:.0f}s', file=sys.stderr, flush=True)
    meta = {'set': arguments.set.name, 'set_sha256': digest(arguments.set), 'split': arguments.split, 'count': len(records),
            'pool': POOL, 'names': list(v2_ranking.NAMES), 'seed': arguments.seed}
    with gzip.open(arguments.output, 'wt', encoding='utf-8') as stream:
        json.dump({'meta': meta, 'records': records}, stream, ensure_ascii=False)
    print(json.dumps(meta, ensure_ascii=False))


def made_up(count, seed):
    """[reading, accepted] of the generator's train side, no reading of a fixed dataset."""
    from ime_quality import evaluate, generate
    fixed = set()
    for name in json.loads(evaluate.DATASETS.read_text()):
        fixed |= {worker.normalized(r['reading']) for r in evaluate.dataset(name)[0]}
    records, _ = generate.generate(count, seed, False)
    found, seen = [], set()
    for r in records:
        key = worker.normalized(r['reading'])
        if r['split'] == 'train' and r['prefix_of'] is None and r['accepted'] and key not in fixed and key not in seen:
            seen.add(key)
            found.append((key, [v2_ranking.nfc(a) for a in r['accepted']]))
    return found


def made(arguments):
    from scorer import Scorer
    configuration = profile()
    items = made_up(arguments.count, arguments.seed)
    scorer = Scorer(Path(configuration['model']), batch_tokens=configuration.get('neural_batch_tokens', 1024))
    extractor = v2_ranking.Extractor(configuration['validity'], scorer)
    answers = search([reading for reading, _ in items], configuration)
    records = []
    for (key, accepted), payload in zip(items, answers):
        alternatives = payload['alternatives']
        if not alternatives:
            continue
        weights = configuration['long_weights'] if sum('ぁ' <= c <= 'ヿ' for c in key) > configuration['short_length'] else configuration['short_weights']
        costs = worker.neural_costs(scorer, alternatives, weights, configuration['neural_limit'])
        found = extractor.prepare(alternatives, costs, weights, key, POOL)
        surfaces = [v2_ranking.nfc(alternatives[i]['surface']) for i in found.pool]
        records.append({'reading': key, 'context': None, 'sentence': accepted[0], 'surfaces': surfaces,
                        'totals': [found.totals[i] for i in found.pool], 'rows': [found.row(i) for i in found.pool],
                        'right': [s in accepted for s in surfaces], 'searched': any(v2_ranking.nfc(a['surface']) in accepted for a in alternatives)})
    meta = {'set': f'made-up inputs, train side (generate {arguments.count}, seed {arguments.seed})', 'count': len(records),
            'pool': POOL, 'names': list(v2_ranking.NAMES), 'seed': arguments.seed}
    with gzip.open(arguments.output, 'wt', encoding='utf-8') as stream:
        json.dump({'meta': meta, 'records': records}, stream, ensure_ascii=False)
    print(json.dumps(meta, ensure_ascii=False))


def judged(arguments):
    """The features of each judged candidate, as the stage would compute them."""
    from scorer import Scorer
    configuration = profile()
    with arguments.labels.open(newline='', encoding='utf-8') as stream:
        rows = [row for row in csv.DictReader(stream, delimiter='\t') if row['label'] in ('valid', 'invalid')]
    readings = sorted({row['reading'] for row in rows})
    answers = dict(zip(readings, search(readings, configuration)))
    scorer = Scorer(Path(configuration['model']), batch_tokens=configuration.get('neural_batch_tokens', 1024))
    extractor = v2_ranking.Extractor(configuration['validity'], scorer)
    prepared, found, missing = {}, [], 0
    for row in rows:
        reading = row['reading']
        if reading not in prepared:
            alternatives = answers[reading]['alternatives']
            key = worker.normalized(reading)
            weights = configuration['long_weights'] if sum('ぁ' <= c <= 'ヿ' for c in key) > configuration['short_length'] else configuration['short_weights']
            costs = worker.neural_costs(scorer, alternatives, weights, configuration['neural_limit']) if alternatives else []
            prepared[reading] = extractor.prepare(alternatives, costs, weights, key, POOL) if alternatives else None
        p = prepared[reading]
        surface = v2_ranking.nfc(row['surface'])
        if p is None or surface not in p.rank:
            missing += 1
            continue
        found.append({'reading': reading, 'surface': surface, 'invalid': row['label'] == 'invalid', 'row': p.row(p.rank[surface][0])})
    meta = {'labels_sha256': digest(arguments.labels), 'judged': len(rows), 'found': len(found), 'not_found_by_v2': missing,
            'names': list(v2_ranking.NAMES)}
    with gzip.open(arguments.output, 'wt', encoding='utf-8') as stream:
        json.dump({'meta': meta, 'rows': found}, stream, ensure_ascii=False)
    print(json.dumps(meta, ensure_ascii=False))


def load(path):
    with gzip.open(path, 'rt', encoding='utf-8') as stream:
        return json.load(stream)


def tensors(records, pool=POOL, size=len(v2_ranking.NAMES)):
    n = len(records)
    z, base = np.zeros((n, pool, size), np.float32), np.zeros((n, pool), np.float32)
    right, present = np.zeros((n, pool), bool), np.zeros((n, pool), bool)
    for k, r in enumerate(records):
        m = min(pool, len(r['rows']))
        z[k, :m], base[k, :m] = np.asarray(r['rows'][:m]), np.asarray(r['totals'][:m]) - r['totals'][0]
        right[k, :m], present[k, :m] = r['right'][:m], True
    return z, base, right, present


class Data:
    """Pools and judged rows, standardized by the training part."""

    def __init__(self, train, judged, dev):
        self.train = tensors([r for r in train if any(r['right'])])
        self.dev = tensors(dev)
        self.dev_records = dev
        self.jz = np.asarray([r['row'] for r in judged], np.float32)
        self.jy = np.asarray([r['invalid'] for r in judged], np.float32)
        self.groups = [r['reading'] for r in judged]
        # Right spellings of the training pools: kept as valid, so that what
        # is right is never learned as broken.
        z, _, right, _ = self.train
        self.kept = z[right]
        rows = np.concatenate([z[self.train[3]], self.jz])
        self.mean = rows.mean(0)
        spread = rows.std(0)
        self.scale = np.where(spread > 1e-6, spread, 1.0)


def model_class(kind, size, hidden):
    import mlx.core as mx
    import mlx.nn as nn

    class TwoOutputs(nn.Module):
        """kind: linear (two linear models), separate (a hidden layer each) or
        shared (one hidden layer, two heads)."""

        def __init__(self):
            super().__init__()
            self.kind = kind
            self.p_linear, self.v_linear = nn.Linear(size, 1, bias=False), nn.Linear(size, 1)
            self.p_linear.weight = mx.zeros_like(self.p_linear.weight)
            if kind == 'shared':
                self.shared = nn.Linear(size, hidden)
            if kind == 'separate':
                self.p_hidden, self.v_hidden = nn.Linear(size, hidden), nn.Linear(size, hidden)
            if kind != 'linear':
                self.p_out, self.v_out = nn.Linear(hidden, 1, bias=False), nn.Linear(hidden, 1, bias=False)
                self.p_out.weight = mx.zeros_like(self.p_out.weight)

        def heads(self, z):
            p, v = self.p_linear(z)[..., 0], self.v_linear(z)[..., 0]
            if self.kind == 'shared':
                h = mx.tanh(self.shared(z))
                p, v = p + self.p_out(h)[..., 0], v + self.v_out(h)[..., 0]
            elif self.kind == 'separate':
                p = p + self.p_out(mx.tanh(self.p_hidden(z)))[..., 0]
                v = v + self.v_out(mx.tanh(self.v_hidden(z)))[..., 0]
            return p, v
    return TwoOutputs


def train(data, kind, hidden=16, l2=1e-3, balance=1.0, steps=600, rate=0.01, judged=None, seed=0, objectives=('preference', 'validity'), mask=None):
    """Both outputs at once; for linear and separate models the two losses
    share no parameter, so this is the same as fitting them apart."""
    import mlx.core as mx
    import mlx.nn as nn
    import mlx.optimizers as optim
    mx.random.seed(seed)
    model = model_class(kind, len(v2_ranking.NAMES), hidden)()
    mean, scale = mx.array(data.mean), mx.array(data.scale * (1 if mask is None else np.where(mask > 0, 1, np.inf))).astype(mx.float32)
    z, base, right, present = (mx.array(a) for a in data.train)
    z = (z - mean) / scale
    jz, jy = data.jz if judged is None else data.jz[judged], data.jy if judged is None else data.jy[judged]
    jz, jy = (mx.array(jz) - mean) / scale, mx.array(jy)
    kept = (mx.array(data.kept) - mean) / scale
    big = 1e9

    def loss():
        m = model
        p, _ = m.heads(z)
        total = 0.0
        if 'preference' in objectives:
            score = mx.where(present, -(base + p), -big)
            everything = mx.logsumexp(score, axis=1)
            wanted = mx.logsumexp(mx.where(right, score, -big), axis=1)
            total = total + mx.mean(everything - wanted)
        if 'validity' in objectives:
            _, v = m.heads(jz)
            _, vk = m.heads(kept)
            judged_loss = mx.mean(nn.losses.binary_cross_entropy(v, jy, with_logits=True))
            kept_loss = mx.mean(nn.losses.binary_cross_entropy(vk, mx.zeros_like(vk), with_logits=True))
            total = total + balance * (judged_loss + 0.25 * kept_loss)
        weights = [w for name, w in nn.utils.tree_flatten(m.parameters()) if name.endswith('weight')]
        return total + l2 * sum(mx.sum(w * w) for w in weights)
    optimizer = optim.Adam(learning_rate=rate)
    step = nn.value_and_grad(model, loss)
    for _ in range(steps):
        _, grads = step()
        optimizer.update(model, grads)
        mx.eval(model.parameters(), optimizer.state)
    return model


def predict(model, data, z, mask=None):
    """MASK leaves features out: as if each were its mean."""
    import mlx.core as mx
    standard = (np.asarray(z, np.float32) - data.mean) / data.scale
    if mask is not None:
        standard = standard * mask
    p, v = model.heads(mx.array(standard.astype(np.float32)))
    return np.array(p), np.array(v)


def auc(y, s):
    order = np.argsort(s)
    ranks = np.empty(len(s))
    ranks[order] = np.arange(1, len(s) + 1)
    positive = y.sum()
    return float((ranks[y == 1].sum() - positive * (positive + 1) / 2) / (positive * (len(y) - positive)))


def folds(groups, count=5):
    keys = sorted(set(groups))
    random.Random(5).shuffle(keys)
    place = {k: i % count for i, k in enumerate(keys)}
    return np.asarray([place[g] for g in groups])


def platt(logits, labels, steps=2000):
    a, b = 1.0, 0.0
    for _ in range(steps):
        p = 1 / (1 + np.exp(-(a * logits + b)))
        a -= 0.05 * float(((p - labels) * logits).mean())
        b -= 0.05 * float((p - labels).mean())
    return a, b


def at_precision(p, y, wanted):
    """The lowest threshold at which at least WANTED of what is doubted is invalid."""
    best = None
    for threshold in np.arange(0.995, 0.495, -0.005):
        flagged = p >= threshold
        if flagged.sum() >= 10 and y[flagged].mean() >= wanted:
            best = float(round(threshold, 3))
    return best


def validity_report(p, y, threshold):
    flagged = p >= threshold
    return {'threshold': threshold, 'doubted_share': round(float(flagged.mean()), 3),
            'invalid_in_doubted': round(float(y[flagged].mean()), 3) if flagged.any() else None,
            'valid_kept': round(float((~flagged[y == 0]).mean()), 3), 'invalid_caught': round(float(flagged[y == 1].mean()), 3)}


def cross_validate(data, kind, **settings):
    fold = folds(data.groups)
    logits = np.zeros(len(data.jy))
    for k in range(5):
        # Only the shared layer ties validity to the pools.
        objectives = ('preference', 'validity') if kind == 'shared' else ('validity',)
        model = train(data, kind, judged=fold != k, objectives=objectives, **settings)
        logits[fold == k] = predict(model, data, data.jz[fold == k])[1]
    return logits


def baseline_validity(data_rows, fold):
    """validity.py's own features and fit, by the same folds, for comparison."""
    import train_validity
    import validity
    configuration = profile()['validity']
    import fugashi
    tagger = fugashi.GenericTagger(f'-r "{configuration["morphology"]}/dicrc" -d "{configuration["morphology"]}"')
    words = validity.Words(configuration['lexicon'])
    labels_path = ROOT / 'build/quality/validity/train-v1.tsv'
    with labels_path.open(newline='', encoding='utf-8') as stream:
        table = {(r['reading'], unicodedata.normalize('NFC', r['surface'])): r for r in csv.DictReader(stream, delimiter='\t')}
    values = np.array([validity.features(tagger, words, r['reading'], r['surface'], int(table[(r['reading'], r['surface'])]['rank']),
                                         table[(r['reading'], r['surface'])]['first']) for r in data_rows], float)
    y = np.array([r['invalid'] for r in data_rows], float)
    p = np.zeros(len(y))
    for k in range(5):
        w, b, mean, scale = train_validity.fit(values[fold != k], y[fold != k])
        p[fold == k] = 1 / (1 + np.exp(-(((values[fold == k] - mean) / scale) @ w + b)))
    return p


GROUPS = {'typed': v2_ranking.TYPED, 'morphology': tuple(n for n in v2_ranking.NAMES if n.startswith(('m_', 'md_'))), 'context': ('d_context',)}


def mask_without(*groups):
    dropped = {name for group in groups for name in GROUPS[group]}
    return np.asarray([0.0 if name in dropped or name[2:] in dropped else 1.0 for name in v2_ranking.NAMES], np.float32)


def dev_folds(records, count=5):
    """By whole sentence: a sentence cut in two is in the same part as itself."""
    keys = sorted({(r['context'] or '') + r['sentence'] for r in records})
    random.Random(0).shuffle(keys)
    place = {k: i % count for i, k in enumerate(keys)}
    return np.asarray([place[(r['context'] or '') + r['sentence']] for r in records])


def chosen_right(data, model, records, mask=None):
    """Whether the first of each development pool is right, by the model."""
    z, base, right, present = tensors(records)
    p = 0 if model is None else predict(model, data, z, mask)[0]
    best = np.where(present, base + p, np.inf).argmin(1)
    return right[np.arange(len(best)), best]


def measure(train_records, dev_records, judged_rows, fold, kind, settings, objectives=('preference', 'validity'), mask=None, weight=5):
    """Cross-validated on the development pools, which are learned from too
    (WEIGHT times each): the first of each held-out pool, with the context and
    without it."""
    found = {'with': np.zeros(len(dev_records), bool), 'without': np.zeros(len(dev_records), bool)}
    for k in range(fold.max() + 1):
        learned = train_records + [r for r, f in zip(dev_records, fold) if f != k] * weight
        held = [r for r, f in zip(dev_records, fold) if f == k]
        data = Data(learned, judged_rows, held)
        model = train(data, kind, objectives=objectives, mask=mask, **settings)
        found['with'][fold == k] = chosen_right(data, model, held, mask)
        found['without'][fold == k] = chosen_right(data, model, held, mask_without('context') if mask is None else mask * mask_without('context'))
    return found


def fit(arguments):
    train_records = [r for path in arguments.train for r in load(path)['records']]
    dev_records = [r for path in arguments.dev for r in load(path)['records']]
    judged_file = load(arguments.judged)
    judged_rows = judged_file['rows']
    split = np.asarray([r['context'] is not None for r in dev_records])
    fold = dev_folds(dev_records)
    everything = Data(train_records + dev_records * arguments.weight, judged_rows, dev_records)
    base = chosen_right(everything, None, dev_records)

    def counts(flags):
        return {'sentences': int(flags[~split].sum()), 'with_context': int(flags[split].sum())}
    report = {'train_pools': len(train_records), 'dev_pools': int((~split).sum()), 'dev_pools_with_context': int(split.sum()),
              'dev_right_in_pool': counts(np.asarray([any(r['right']) for r in dev_records])), 'judged': len(everything.jy),
              'judged_invalid': int(everything.jy.sum()), 'present_first_right': counts(base), 'candidates': []}
    jfold = folds(everything.groups)
    baseline = baseline_validity(judged_rows, jfold)
    report['validity_py'] = {'auc': round(auc(everything.jy, baseline), 4)}
    for kind, hidden, l2, steps, rate in arguments.grid:
        settings = {'hidden': hidden, 'l2': l2, 'steps': steps, 'rate': rate}
        started = time.perf_counter()
        found = measure(train_records, dev_records, judged_rows, fold, kind, settings, weight=arguments.weight)
        logits = cross_validate(everything, kind, **settings)
        entry = {'kind': kind, **settings, 'first_right': counts(found['with']), 'first_right_without_context': counts(found['without']),
                 'validity_auc': round(auc(everything.jy, logits), 4), 'seconds': round(time.perf_counter() - started, 1)}
        report['candidates'].append(entry)
        print(json.dumps(entry), file=sys.stderr, flush=True)
    # The most right first candidates of the development sentences, then the
    # judged table; on a tie the one with fewer parts.
    order = {'linear': 0, 'separate': 2, 'shared': 1}
    chosen = max(report['candidates'], key=lambda e: (e['first_right']['sentences'], e['validity_auc'], -order[e['kind']], -e['hidden']))
    settings = {k: chosen[k] for k in ('hidden', 'l2', 'steps', 'rate')}
    report['chosen'] = chosen
    # What each kind of feature adds to preference, measured the same way.
    report['ablation'] = {}
    for group in ('typed', 'morphology', 'context'):
        found = measure(train_records, dev_records, judged_rows, fold, chosen['kind'], settings, objectives=('preference',),
                        mask=mask_without(group), weight=arguments.weight)
        report['ablation'][f'without_{group}'] = counts(found['with'])
        print(json.dumps({group: report['ablation'][f'without_{group}']}), file=sys.stderr, flush=True)
    logits = cross_validate(everything, chosen['kind'], **settings)
    scale, shift = platt(logits, everything.jy)
    p = 1 / (1 + np.exp(-(scale * logits + shift)))
    threshold = at_precision(p, everything.jy, arguments.precision) or 0.95
    automatic = min(threshold, at_precision(p, everything.jy, arguments.automatic_precision) or threshold)
    by_precision = [threshold, automatic]
    if arguments.thresholds:
        # Chosen elsewhere (on benchmark-v1's open side, docs/v2-ranking.md); reported as such.
        threshold, automatic = arguments.thresholds
    report['validity'] = {'calibrated': [round(scale, 4), round(shift, 4)], 'manual': validity_report(p, everything.jy, threshold),
                          'automatic': validity_report(p, everything.jy, automatic),
                          'validity_py_at_0.9': validity_report(baseline, everything.jy, 0.9),
                          'validity_py_at_0.85': validity_report(baseline, everything.jy, 0.85), 'by_precision': by_precision}
    model = train(everything, chosen['kind'], **settings)
    write(model, everything, chosen, settings, (scale, shift), threshold, automatic, arguments, report, judged_file['meta'])
    print(json.dumps(report, ensure_ascii=False, indent=1))


def write(model, data, chosen, settings, calibration, threshold, automatic, arguments, report, judged_meta):
    import mlx.core as mx  # noqa: F401
    import mlx.nn as nn
    flat = dict(nn.utils.tree_flatten(model.parameters()))
    vector = lambda name: np.array(flat[name]).reshape(-1).round(6).tolist()  # noqa: E731
    matrix = lambda name: np.array(flat[name]).T.round(6).tolist()  # noqa: E731
    kind = chosen['kind']

    def head(prefix, bias):
        value = {'linear': [vector(f'{prefix}_linear.weight')], 'bias': round(float(np.array(flat[f'{prefix}_linear.bias'])[0]), 6) if bias else 0.0}
        value['linear'] = value['linear'][0]
        if kind == 'shared':
            value['hidden'], value['out'] = 'shared', vector(f'{prefix}_out.weight')
        elif kind == 'separate':
            value['hidden'] = {'weights': matrix(f'{prefix}_hidden.weight'), 'bias': vector(f'{prefix}_hidden.bias')}
            value['out'] = vector(f'{prefix}_out.weight')
        return value
    value = {'format': v2_ranking.FORMAT, 'names': list(v2_ranking.NAMES), 'typed': list(v2_ranking.TYPED),
             'mean': data.mean.round(6).tolist(), 'scale': data.scale.round(6).tolist(), 'kind': kind,
             'shared': {'weights': matrix('shared.weight'), 'bias': vector('shared.bias')} if kind == 'shared' else None,
             'preference': head('p', False), 'validity': {**head('v', True), 'calibration': {'scale': round(calibration[0], 6), 'shift': round(calibration[1], 6)}},
             'settings': {'pool': POOL, 'window': WINDOW, 'threshold': threshold, 'automatic_threshold': automatic,
                          'context': True, 'preference': True, 'validity': True,
                          **({'preference_cap': arguments.preference_cap} if arguments.preference_cap else {})},
             'trained': {'train': [{'file': Path(p).name, 'sha256': digest(p)} for p in arguments.train],
                         'dev': [{'file': Path(p).name, 'sha256': digest(p)} for p in arguments.dev],
                         'judged': judged_meta, 'program_sha256': digest(__file__), 'stage_sha256': digest(v2_ranking.__file__),
                         'settings': settings, 'source': 'Tatoeba sentences (CC BY 2.0 FR) and candidates judged by a language model for made-up inputs; no user input'},
             'report': {k: v for k, v in report.items() if k != 'candidates'}}
    arguments.output.write_text(json.dumps(value, ensure_ascii=False) + '\n')


def replay(arguments):
    """The whole ranking of worker.py, with and without the left context, for
    sentences cut by --split (the app does not send context yet)."""
    items = json.loads(arguments.set.read_text())
    if 'holdout' in arguments.set.name and not arguments.final:
        raise SystemExit('the hold-out sentences are measured once, for the decision, with --final')
    import fugashi
    configuration = json.loads(arguments.configuration.read_text())
    folder = configuration['validity']['morphology']
    if arguments.split:
        items = split(items, fugashi.GenericTagger(f'-r "{folder}/dicrc" -d "{folder}"'))
    else:
        items = [(None, reading, sentence) for reading, sentence in items]
    right = Spellings()
    process = subprocess.Popen([sys.executable, str(Path(__file__).with_name('worker.py')), '--worker',
                                str(ROOT / 'Packages/CorpusIME/target/release/oreoreime-corpus'), '--configuration', str(arguments.configuration)],
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
    counts = {f'{use}_{way}_{k}': 0 for use in ('without', 'with') for way in ('exact', 'approved') for k in ('top1', 'recall@8', 'typing@8')}
    counts.update({f'{use}_shown_while_typing': 0 for use in ('without', 'with')})
    changed, started = 0, time.perf_counter()
    for number, (context, reading, sentence) in enumerate(items, 1):
        shown = {}
        for use in ('without', 'with'):
            request = {'reading': reading, 'limit': 8, 'id': 2 * number + (use == 'with'), 'mode': 'manual'}
            if use == 'with' and context:
                request['context'] = context
            process.stdin.write(json.dumps(request, ensure_ascii=False) + '\n')
            process.stdin.flush()
            line = process.stdout.readline()
            if not line.startswith('OREOREIME:'):
                raise SystemExit('the worker ended')
            answer = json.loads(line[10:])
            shown[use] = answer['surfaces']
            # While typing, what the ranking doubts is left out (the app does this).
            typing = [s for i, s in enumerate(shown[use]) if i not in set(answer.get('doubted', []))]
            counts[f'{use}_shown_while_typing'] += len(typing)
            wanted = right(sentence)
            for way, good in (('exact', {sentence}), ('approved', wanted)):
                counts[f'{use}_{way}_top1'] += bool(shown[use]) and shown[use][0] in good
                counts[f'{use}_{way}_recall@8'] += any(s in good for s in shown[use][:8])
                counts[f'{use}_{way}_typing@8'] += any(s in good for s in typing[:8])
        changed += shown['with'] != shown['without']
    process.stdin.close()
    process.wait()
    print(json.dumps({'set': arguments.set.name, 'split': arguments.split, 'sentences': len(items), 'changed_by_context': changed,
                      **counts, 'seconds': round(time.perf_counter() - started)}, ensure_ascii=False))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    p = commands.add_parser('pools')
    p.add_argument('set', type=Path)
    p.add_argument('output', type=Path)
    p.add_argument('--split', action='store_true')
    p.add_argument('--count', type=int)
    p.add_argument('--seed', type=int, default=82)
    p.set_defaults(run=pools)
    j = commands.add_parser('judged')
    j.add_argument('labels', type=Path)
    j.add_argument('output', type=Path)
    j.set_defaults(run=judged)
    m = commands.add_parser('made')
    m.add_argument('output', type=Path)
    m.add_argument('--count', type=int, default=10000, help='inputs the generator makes, of which the train side is kept')
    m.add_argument('--seed', type=int, default=7, help='another seed than the fixed datasets have')
    m.set_defaults(run=made)
    f = commands.add_parser('fit')
    f.add_argument('--train', type=Path, nargs='+', required=True)
    f.add_argument('--dev', type=Path, nargs='+', required=True)
    f.add_argument('--judged', type=Path, required=True)
    f.add_argument('--output', type=Path, required=True)
    f.add_argument('--weight', type=int, default=5, help='how many times each development pool counts in learning')
    f.add_argument('--precision', type=float, default=0.96, help='of what is put after the others (default as validity.py at 0.9)')
    f.add_argument('--automatic-precision', type=float, default=0.94, help='of what is left out while typing (as at 0.85)')
    f.add_argument('--preference-cap', type=float, default=0.0, help='how far, at most, preference may move a candidate from the first (0: no limit)')
    f.add_argument('--thresholds', type=float, nargs=2, metavar=('MANUAL', 'AUTOMATIC'), help='of validity, instead of those of --precision and --automatic-precision')
    f.set_defaults(run=fit, grid=[('linear', 0, 1e-4, 1000, 0.003), ('shared', 16, 1e-3, 600, 0.01), ('shared', 32, 1e-3, 600, 0.01),
                                  ('separate', 16, 1e-3, 600, 0.01), ('separate', 32, 1e-3, 600, 0.01)])
    r = commands.add_parser('replay')
    r.add_argument('configuration', type=Path)
    r.add_argument('set', type=Path)
    r.add_argument('--split', action='store_true')
    r.add_argument('--final', action='store_true', help='the one measurement of the hold-out sentences for the decision')
    r.set_defaults(run=replay)
    arguments = parser.parse_args()
    for path in [*getattr(arguments, 'train', []), *getattr(arguments, 'dev', [])]:  # never fitted on
        if 'holdout' in Path(path).name:
            parser.error('the hold-out sentences are for deciding, never for fitting')
    if arguments.command == 'pools' and 'holdout' in arguments.set.name:
        parser.error('the hold-out sentences are for deciding, never for fitting')
    arguments.run(arguments)


if __name__ == '__main__':
    main()
