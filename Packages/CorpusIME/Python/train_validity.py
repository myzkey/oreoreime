#!/usr/bin/env python3
"""Fit the weights of validity.py from judged candidates.

The table has the columns reading, surface, rank, first and label (valid,
invalid or unsure; unsure ones are left out). The candidates must come from
other inputs than those that the result is measured with."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import sys

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
import validity  # noqa: E402

ROOT = Path(__file__).resolve().parents[3]


def fit(values, labels, strength=0.01, steps=4000, rate=0.5):
    """Logistic regression with a little weight decay, on standardized values."""
    mean, spread = values.mean(0), values.std(0)
    # A feature that never changes says nothing; it must not divide by nothing.
    scale = np.where(spread > 1e-6, spread, 1.0)
    z = (values - mean) / scale
    weights, bias = np.zeros(z.shape[1]), 0.0
    for _ in range(steps):
        p = 1 / (1 + np.exp(-(z @ weights + bias)))
        weights -= rate * (z.T @ (p - labels) / len(labels) + strength * weights)
        bias -= rate * float((p - labels).mean())
    return weights, bias, mean, scale


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('labels', type=Path, nargs='?')
    parser.add_argument('--lexicon', action='store_true', help='only make the lexicon of the profile from the dictionary and the word model')
    parser.add_argument('--source', help='who judged the candidates, and of which inputs')
    parser.add_argument('--output', type=Path, default=ROOT / 'Data/candidate-validity.json')
    args = parser.parse_args()
    profile = json.loads((ROOT / 'Data/engine-profile.json').read_text())
    lexicon = ROOT / profile['validity']['lexicon']
    if args.lexicon:
        validity.make_lexicon(ROOT / profile['dictionary'] / 'vocabulary.json', ROOT / profile['base_arguments'][profile['base_arguments'].index('--word-model') + 1], lexicon)
        print(lexicon)
        return
    if args.labels is None or not args.source:
        parser.error('the labels and --source are needed')
    import fugashi
    morphology = ROOT / profile['validity']['morphology']
    tagger = fugashi.GenericTagger(f'-r "{morphology}/dicrc" -d "{morphology}"')
    words = validity.Words(lexicon)
    with args.labels.open(newline='', encoding='utf-8') as stream:
        rows = [row for row in csv.DictReader(stream, delimiter='\t') if row['label'] in ('valid', 'invalid')]
    values = np.array([validity.features(tagger, words, row['reading'], row['surface'], int(row['rank']), row['first']) for row in rows], float)
    labels = np.array([row['label'] == 'invalid' for row in rows], float)
    weights, bias, mean, scale = fit(values, labels)
    args.output.write_text(json.dumps({'names': list(validity.NAMES), 'weights': weights.round(6).tolist(), 'bias': round(bias, 6),
                                       'mean': mean.round(6).tolist(), 'scale': scale.round(6).tolist(),
                                       'trained': {'candidates': len(rows), 'invalid': int(labels.sum()), 'source': args.source,
                                                   'labels_sha256': hashlib.sha256(args.labels.read_bytes()).hexdigest()}}, ensure_ascii=False, indent=1) + '\n')
    print(f'{args.output}: {len(rows)} candidates, {int(labels.sum())} invalid')


if __name__ == '__main__':
    main()
