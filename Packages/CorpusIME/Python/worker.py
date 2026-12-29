#!/usr/bin/env python3
"""Own Rust search and source-trained character-model ranking over JSON lines."""
import argparse
from collections import OrderedDict
import json
from pathlib import Path
import subprocess
import sys
import time
import unicodedata

# Runtime imports live inside the signed application bundle. Never create
# bytecode beside them, even when the invoking Python has its default settings.
sys.dont_write_bytecode = True

from contracts import validate_word_ids
from scorer import Scorer, mx, sha


def normalized(value):
    return ''.join(chr(ord(c) - 96) if 'ァ' <= c <= 'ヶ' else c
                   for c in unicodedata.normalize('NFC', value))


def neural_costs(scorer, alternatives, weights, limit=None):
    """Score the best LIMIT candidates; estimate the rest from character cost."""
    if limit is None or len(alternatives) <= limit:
        return scorer.scores([a['surface'] for a in alternatives])
    order = sorted(range(len(alternatives)), key=lambda i: (
        sum(a * b for a, b in zip(alternatives[i]['features'], weights)), alternatives[i]['surface']))[:limit]
    scored = dict(zip(order, scorer.scores([alternatives[i]['surface'] for i in order])))
    offsets = sorted(cost - alternatives[i]['features'][3] for i, cost in scored.items())
    offset = offsets[len(offsets) // 2]
    return [scored[i] if i in scored else a['features'][3] + offset for i, a in enumerate(alternatives)]


def ranked(alternatives, costs, weights, reading, orthography=None, temperature=1, consensus_configuration=None):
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
        items = compress(items, [orthography.key(surface) for surface, _ in items], temperature)
        result = [surface for surface, _ in items]
    katakana = ''.join(chr(ord(c) + 96) if 'ぁ' <= c <= 'ゖ' else c for c in reading)
    for surface, slot in [(reading, 9), (katakana, 99)]:
        if surface in result:
            if result.index(surface) <= slot:
                continue
            result.remove(surface)
        result.insert(min(slot, len(result)), surface)
    if consensus_configuration:
        from reranking import consensus
        scores = dict(items)
        fallback = max(scores.values(), default=0) + 32
        if orthography is None:
            raise ValueError('Consensus decoding requires the source morphology dictionary')
        result = consensus(result, [scores.get(s, fallback) for s in result],
                           consensus_configuration, [orthography.key(s) for s in result])
    return result[:100]


def merge_symbols(ordinary, reading, symbols, word_priority):
    if not symbols:
        return ordinary
    split = min(word_priority, len(ordinary))
    literal = [reading] if reading in symbols else []
    return list(dict.fromkeys([*ordinary[:split], *literal, *symbols, *ordinary[split:]]))[:100]


def order_names(ordinary, names):
    """Put the spellings of one name in their listed order, in the places they hold."""
    listed = iter([n for n in names if n in ordinary])
    return [next(listed) if w in names else w for w in ordinary]


def merge_emoji(ordinary, emoji):
    """Insert [words before it, emoji] pairs; the Rust worker orders them."""
    if not emoji:
        return ordinary
    known = {e for _, e in emoji}
    words = [w for w in ordinary if w not in known]
    result, following = [], 0
    for before, value in emoji:
        result += words[following:before]
        following = max(following, before)
        result.append(value)
    return (result + words[following:])[:100]


def phrase_table(alternatives):
    """Phrases of each spelling, taken from its best path."""
    table = {}
    for value in alternatives:
        if value.get('phrases'):
            table.setdefault(unicodedata.normalize('NFC', value['surface']),
                             [[count, unicodedata.normalize('NFC', text)] for count, text in value['phrases']])
    return table


def ask(worker, request):
    worker.stdin.write(json.dumps(request, ensure_ascii=False) + '\n')
    worker.stdin.flush()
    response = worker.stdout.readline()
    if not response.startswith('OREOREIME:'):
        raise RuntimeError('Rust worker disconnected')
    return response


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
    neural_limit = config.get('neural_limit')
    if neural_limit is not None and (type(neural_limit) is not int or not 32 <= neural_limit <= 8192):
        raise ValueError('Invalid neural scoring limit')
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
            among = request.get('among')
            if among is not None:
                # Comparing readings needs no ranking either.
                if not isinstance(among, list) or not 1 <= len(among) < 160 or not all(isinstance(r, str) and 1 <= len(r) <= 24 and '\0' not in r for r in among):
                    raise ValueError('Invalid comparison')
                print(ask(worker, {'reading': reading, 'limit': len(among) + 1, 'among': among}), end='', flush=True)
                continue
            if type(limit) is not int or not 1 <= limit <= 100:
                raise ValueError('Invalid candidate limit')
            if request.get('written') is True:
                # Readings of written text need no ranking: pass the answer on.
                print(ask(worker, {'reading': reading, 'limit': limit, 'written': True}), end='', flush=True)
                continue
            started, stages = time.perf_counter(), {}
            key = normalized(reading)
            if key in cache:
                result = cache.pop(key)
                cache[key] = result
            else:
                payload = json.loads(ask(worker, {'reading': reading, 'limit': 100})[10:])
                asked = time.perf_counter()
                alternatives = payload['alternatives']
                if not alternatives or len(alternatives) > 8192:
                    raise ValueError('Invalid candidate pool')
                active = long_weights if sum('ぁ' <= c <= 'ヿ' for c in key) > config['short_length'] else weights
                costs = neural_costs(scorer, alternatives, active, neural_limit)
                scored = time.perf_counter()
                result = ranked(alternatives, costs, active, key, orthography, config['orthography_temperature'],
                                None if payload.get('symbolCandidates') else config.get('consensus'))
                result = order_names(result, payload.get('nameSpellings', []))
                result = merge_symbols(result, key, payload.get('symbolCandidates', []), payload.get('symbolWordPriority', 0))
                result = merge_emoji(result, payload.get('emojiCandidates', []))
                known = phrase_table(alternatives)
                result = result, [known.get(surface) for surface in result]
                cache[key] = result
                if len(cache) > 256:
                    cache.popitem(last=False)
                search = payload.get('searchMilliseconds', 0)
                stages = {'search': search, 'searchTransport': max(0, (asked - started) * 1000 - search),
                          'neural': (scored - asked) * 1000, 'rank': (time.perf_counter() - scored) * 1000}
            answer = {'surfaces': result[0][:limit], 'phrases': result[1][:limit]}
            if request.get('timed') is True:
                answer['timings'] = {**stages, 'worker': (time.perf_counter() - started) * 1000}
            print('OREOREIME:' + json.dumps(answer, ensure_ascii=False), flush=True)
    finally:
        worker.stdin.close()
        try:
            worker.wait(timeout=5)
        except subprocess.TimeoutExpired:
            worker.kill()
            worker.wait()


if __name__ == '__main__':
    main()
