#!/usr/bin/env python3
"""Learn the weights of long readings from sentences with known answers.

Each candidate of the search has nine features and the cost of the neural
model; the ranking adds them with long_weights. Here the weights are fitted so
that the known answer gets the lowest cost (a softmax over the candidates),
with a pull back towards the present weights. The result is scaled to the
size of the present weights, because later steps use the costs themselves,
and only a share of the change is taken.

Use sentences that the models never saw: those they saw make their features
look better than they are. build/quality/sentences/development.json is such a
set; the hold-out set is for deciding, never for fitting."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import unicodedata

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
from scorer import Scorer  # noqa: E402
import worker  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]


def candidates(items, profile):
    """For each [reading, answer]: the features, with the neural cost last, and the surfaces."""
    request = ''.join(json.dumps({'reading': reading, 'limit': 100, 'id': i}) + '\n' for i, (reading, _) in enumerate(items))
    done = subprocess.run([str(ROOT / 'Packages/CorpusIME/target/release/oreoreime-corpus'), *profile['base_arguments'], '--trace'],
                          input=request, capture_output=True, text=True, check=True)
    answers = [json.loads(line[10:]) for line in done.stdout.splitlines() if line.startswith('OREOREIME:')]
    if len(answers) != len(items):
        raise SystemExit('the search did not answer every reading')
    scorer = Scorer(Path(profile['model']), batch_tokens=profile.get('neural_batch_tokens', 1024))
    found = []
    for (reading, answer), payload in zip(items, answers):
        alternatives = payload['alternatives']
        key = worker.normalized(reading)
        if sum('ぁ' <= c <= 'ヿ' for c in key) <= profile['short_length']:
            continue
        costs = worker.neural_costs(scorer, alternatives, profile['long_weights'], profile['neural_limit'])
        surfaces = [unicodedata.normalize('NFC', a['surface']) for a in alternatives]
        values = np.array([[*a['features'], cost] for a, cost in zip(alternatives, costs)], float)
        found.append((values, [i for i, s in enumerate(surfaces) if s == answer], surfaces))
    return found


def first(weights, found):
    right = 0
    for values, answer, surfaces in found:
        order = np.lexsort((np.array(surfaces), values @ weights))
        right += bool(answer) and int(order[0]) in answer
    return right


def fit(found, start, strength, total, steps=300, rate=0.05):
    """TOTAL is the number of all sentences, short ones included, as the weights were first fitted."""
    weights = start.copy()
    for _ in range(steps):
        gradient = np.zeros_like(weights)
        for values, answer, _ in found:
            if not answer:
                continue
            score = -(values @ weights)
            p = np.exp(score - score.max())
            p /= p.sum()
            gradient += (p[answer, None] * values[answer]).sum(0) / p[answer].sum() - (p[:, None] * values).sum(0)
        weights -= rate * (gradient / total + strength * (weights - start))
    return weights * np.linalg.norm(start) / np.linalg.norm(weights)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('sentences', type=Path, help='a list of [reading, sentence]')
    parser.add_argument('--strength', type=float, default=0.003)
    parser.add_argument('--share', type=float, default=0.5, help='how much of the change to take (default: 0.5)')
    parser.add_argument('--folds', type=int, default=5)
    args = parser.parse_args()
    profile = json.loads((ROOT / 'build/engine/profile.json').read_text())
    start = np.array(profile['long_weights'], float)
    items = json.loads(args.sentences.read_text())
    total = len(items)
    found = candidates(items, profile)
    order = np.random.RandomState(0).permutation(len(found))
    before = after = 0
    for part in np.array_split(order, args.folds):
        held = set(part.tolist())
        learned = fit([f for i, f in enumerate(found) if i not in held], start, args.strength, total * (len(found) - len(part)) / len(found))
        test = [found[i] for i in part]
        before += first(start, test)
        after += first((1 - args.share) * start + args.share * learned, test)
    weights = (1 - args.share) * start + args.share * fit(found, start, args.strength, total)
    print(json.dumps({'sentences': len(found), 'first_before': before, 'first_after_cross_validated': after,
                      'long_weights': [round(float(w), 3) for w in weights]}, ensure_ascii=False))


if __name__ == '__main__':
    main()
