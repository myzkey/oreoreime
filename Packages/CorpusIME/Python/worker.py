#!/usr/bin/env python3
"""Own Rust search and source-trained character-model ranking over JSON lines."""
import argparse
from collections import OrderedDict
import json
from pathlib import Path
import subprocess
import sys
import unicodedata

from contracts import validate_word_ids
from scorer import Scorer, mx, sha


def normalized(value):
    return ''.join(chr(ord(c) - 96) if 'ァ' <= c <= 'ヶ' else c
                   for c in unicodedata.normalize('NFC', value))


def ranked(alternatives, costs, weights, reading, orthography=None, temperature=1):
    values = sorted(zip(alternatives, costs), key=lambda pair: (
        sum(a * b for a, b in zip([*pair[0]['features'], pair[1]], weights)), pair[0]['surface']))
    result, seen, items = [], set(), []
    for value, cost in values:
        surface = unicodedata.normalize('NFC', value['surface'])
        if surface not in seen:
            result.append(surface)
            seen.add(surface)
            items.append((surface, sum(a * b for a, b in zip([*value['features'], cost], weights))))
        if len(result) == 100:
            break
    if orthography is not None and temperature < 1:
        from orthography import compress
        result = [surface for surface, _ in compress(
            items, [orthography.key(surface) for surface, _ in items], temperature)]
    katakana = ''.join(chr(ord(c) + 96) if 'ぁ' <= c <= 'ゖ' else c for c in reading)
    for surface, slot in [(reading, 9), (katakana, 99)]:
        if surface in result:
            if result.index(surface) <= slot:
                continue
            result.remove(surface)
        result.insert(min(slot, len(result)), surface)
    return result[:100]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--worker', type=Path, required=True)
    parser.add_argument('--configuration', type=Path, required=True)
    args = parser.parse_args()
    config = json.loads(args.configuration.read_text())
    options = config['base_arguments']
    validate_word_ids(options)
    weights, long_weights = config['short_weights'], config['long_weights']
    for array in [weights, long_weights]:
        if len(array) != 10 or not all(type(w) in (int, float) and abs(w) <= 100 for w in array):
            raise ValueError('Invalid ranker weights')
    model = Path(config['model'])
    manifest = json.loads((model / 'manifest.json').read_text())
    if manifest['model_source_sha256'] != sha(Path(__file__).with_name('model.py')):
        raise ValueError('Model implementation does not match its training record')
    scorer = Scorer(model)
    mx.set_cache_limit(config['metal_cache_bytes'])
    orthography = None
    if config['orthography_temperature'] < 1:
        from orthography import Orthography
        directory = Path(config['orthography_model'])
        if json.loads((directory / 'manifest.json').read_text())['external_engine_assets_used'] is not False:
            raise ValueError('Independent morphology dictionary required')
        orthography = Orthography(directory, config['orthography_mode'])
    cache = OrderedDict()
    worker = subprocess.Popen([str(args.worker), *options, '--trace'], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=sys.stderr, text=True, bufsize=1)
    try:
        for line in sys.stdin:
            request = json.loads(line)
            reading, limit = request['reading'], request['limit']
            if not isinstance(reading, str) or not 1 <= len(reading) <= 256 or '\0' in reading:
                raise ValueError('Invalid reading')
            if type(limit) is not int or not 1 <= limit <= 100:
                raise ValueError('Invalid candidate limit')
            key = normalized(reading)
            if key in cache:
                result = cache.pop(key)
                cache[key] = result
            else:
                worker.stdin.write(json.dumps({'reading': reading, 'limit': 100}, ensure_ascii=False) + '\n')
                worker.stdin.flush()
                response = worker.stdout.readline()
                if not response.startswith('OREOREIME:'):
                    raise RuntimeError('Rust worker disconnected')
                alternatives = json.loads(response[10:])['alternatives']
                if not alternatives or len(alternatives) > 8192:
                    raise ValueError('Invalid candidate pool')
                costs = scorer.scores([a['surface'] for a in alternatives])
                active = long_weights if sum('ぁ' <= c <= 'ヿ' for c in key) > config['short_length'] else weights
                result = ranked(alternatives, costs, active, key, orthography, config['orthography_temperature'])
                cache[key] = result
                if len(cache) > 256:
                    cache.popitem(last=False)
            print('OREOREIME:' + json.dumps({'surfaces': result[:limit]}, ensure_ascii=False), flush=True)
    finally:
        worker.stdin.close()
        try:
            worker.wait(timeout=5)
        except subprocess.TimeoutExpired:
            worker.kill()
            worker.wait()


if __name__ == '__main__':
    main()
