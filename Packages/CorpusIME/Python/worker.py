#!/usr/bin/env python3
"""Own Rust search and source-trained character-model ranking over JSON lines."""
import argparse
from collections import OrderedDict
import copy
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import threading
import time
import unicodedata

# Runtime imports live inside the signed application bundle. Never create
# bytecode beside them, even when the invoking Python has its default settings.
sys.dont_write_bytecode = True

from contracts import engine_arguments, validate_word_ids
from scorer import Scorer, mx, sha


def normalized(value):
    return ''.join(chr(ord(c) - 96) if 'ァ' <= c <= 'ヶ' else c
                   for c in unicodedata.normalize('NFC', value))


def neural_costs(scorer, alternatives, weights, limit=None, check=lambda: None):
    """Score the best LIMIT candidates; estimate the rest from character cost."""
    if limit is None or len(alternatives) <= limit:
        return scorer.scores([a['surface'] for a in alternatives], check)
    order = sorted(range(len(alternatives)), key=lambda i: (
        sum(a * b for a, b in zip(alternatives[i]['features'], weights)), alternatives[i]['surface']))[:limit]
    scored = dict(zip(order, scorer.scores([alternatives[i]['surface'] for i in order], check)))
    offsets = sorted(cost - alternatives[i]['features'][3] for i, cost in scored.items())
    offset = offsets[len(offsets) // 2]
    return [scored[i] if i in scored else a['features'][3] + offset for i, a in enumerate(alternatives)]


def ranked(alternatives, costs, weights, reading, orthography=None, temperature=1, consensus_configuration=None, totals=None):
    """TOTALS, one for each alternative, stand for the weighted sum when given:
    v2's ranking stage gives them."""
    if totals is None:
        totals = [sum(a * b for a, b in zip([*value['features'], cost], weights)) for value, cost in zip(alternatives, costs)]
    values = sorted(zip(alternatives, totals), key=lambda pair: (pair[1], pair[0]['surface']))
    result, seen, items = [], set(), []
    for value, total in values:
        surface = unicodedata.normalize('NFC', value['surface'])
        if surface not in seen:
            result.append(surface)
            seen.add(surface)
            items.append((surface, total))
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


def everyday_first(ordinary, spelling):
    """What is usually meant by the whole reading; the Rust worker knows it."""
    return [spelling, *(w for w in ordinary if w != spelling)] if spelling else ordinary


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


def arranged(payload, costs, weights, key, config, orthography=None, doubts=None, totals=None, judge=None, rules=None):
    """The whole list of an answer of the search, what is doubted in it, and by
    whom: by JUDGE and RULES of v2's ranking stage when given, else by DOUBTS."""
    result = ranked(payload['alternatives'], costs, weights, key, orthography, config['orthography_temperature'],
                    None if payload.get('symbolCandidates') else config.get('consensus'), totals)
    doubted, judged = {}, doubts
    if judge is not None:
        doubted, judged = judge(result), rules
        result = rules.reorder(result, doubted)
    elif doubts is not None:
        doubted = doubts.judge(result, key)
        result = doubts.reorder(result, key, doubted)
    result = order_names(result, payload.get('nameSpellings', []))
    result = everyday_first(result, payload.get('everydaySpelling'))
    result = merge_symbols(result, key, payload.get('symbolCandidates', []), payload.get('symbolWordPriority', 0))
    return merge_emoji(result, payload.get('emojiCandidates', [])), doubted, judged


def origins(result, alternatives, payload):
    """Where each candidate comes from, for development tools."""
    found = {unicodedata.normalize('NFC', a['surface']) for a in alternatives}
    symbols, emoji = set(payload.get('symbolCandidates', [])), {e for _, e in payload.get('emojiCandidates', [])}
    return ['search' if s in found else 'symbol' if s in symbols else 'emoji' if s in emoji else 'kana' for s in result]


def phrase_table(alternatives):
    """Phrases of each spelling, taken from its best path."""
    table = {}
    for value in alternatives:
        if value.get('phrases'):
            table.setdefault(unicodedata.normalize('NFC', value['surface']),
                             [[count, unicodedata.normalize('NFC', text)] for count, text in value['phrases']])
    return table


class Cancelled(Exception):
    """The request was given up. Not a failure."""


class Requests:
    """Requests in order. One that is given up is noted, and passed on to the
    search, while it is being answered. They are numbered upwards."""

    def __init__(self, source, worker):
        self.worker, self.given_up = worker, 0
        self.waiting, self.writing = queue.Queue(), threading.Lock()
        threading.Thread(target=self.read, args=(source,), daemon=True).start()

    def read(self, source):
        # Not through sys.stdin: a thread waiting on its lock would keep the
        # process from ending after an error.
        rest = b''
        while chunk := os.read(source, 65536):
            *lines, rest = (rest + chunk).split(b'\n')
            for line in lines:
                self.receive(line)
        self.waiting.put(None)

    def receive(self, line):
        try:
            message = json.loads(line)
        except ValueError as error:
            message = error
        if isinstance(message, dict) and type(message.get('cancel')) is int:
            self.given_up = max(self.given_up, message['cancel'])
            try:
                self.send({'cancel': message['cancel']})
            except (OSError, ValueError):
                pass  # The search has ended; whoever waits for it finds out.
            if message.get('forget') is True:
                self.waiting.put(message)  # In its turn, after what was asked before.
        else:
            self.waiting.put(message)

    def send(self, message):
        with self.writing:
            self.worker.stdin.write(json.dumps(message, ensure_ascii=False) + '\n')
            self.worker.stdin.flush()

    def ask(self, request):
        self.send(request)
        response = self.worker.stdout.readline()
        if not response.startswith('OREOREIME:'):
            raise RuntimeError('Rust worker disconnected')
        return response

    def check(self, identity):
        if identity and self.given_up >= identity:
            raise Cancelled

    def __iter__(self):
        while (message := self.waiting.get()) is not None:
            if not isinstance(message, dict):
                raise ValueError('Invalid request')
            yield message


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
    batch_tokens = config.get('neural_batch_tokens', 1024)
    if type(batch_tokens) is not int or not 256 <= batch_tokens <= 8192:
        raise ValueError('Invalid neural batch size')
    scorer = Scorer(model, batch_tokens=batch_tokens)
    mx.set_cache_limit(config['metal_cache_bytes'])
    orthography = None
    if config['orthography_temperature'] < 1:
        from orthography import Orthography
        directory = Path(config['orthography_model'])
        if json.loads((directory / 'manifest.json').read_text())['external_engine_assets_used'] is not False:
            raise ValueError('Independent morphology dictionary required')
        orthography = Orthography(directory, config['orthography_mode'])
    doubts = None
    if config.get('validity'):
        from validity import Validity
        doubts = Validity(config['validity'])
    # v2's ranking stage (v2_ranking.py), only when the profile chooses v2.
    stage = stage_doubts = None
    if config.get('engine') == 'v2' and config.get('v2_ranking'):
        import v2_ranking
        if doubts is None:
            raise ValueError('The v2 ranking needs the validity settings')
        stage = v2_ranking.Stage(config['v2_ranking'], config['validity'], scorer)
        stage_doubts = v2_ranking.Doubts(stage.model)
    cache = OrderedDict()
    worker = subprocess.Popen([str(args.worker), *engine_arguments(config), '--trace'], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=sys.stderr, text=True, bufsize=1)
    requests = Requests(0, worker)

    def answer(request, identity):
        def check():
            requests.check(identity)
        check()
        reading, limit = request['reading'], request['limit']
        if not isinstance(reading, str) or not 1 <= len(reading) <= 256 or '\0' in reading:
            raise ValueError('Invalid reading')
        # Protected and private input: no context, and nothing kept, not even in the caches.
        # The search is told, for the words it looks up.
        hidden = request.get('protected') is True or request.get('private') is True
        mark = {'protected': True} if hidden else {}
        among = request.get('among')
        if among is not None:
            # Comparing readings needs no ranking.
            if not isinstance(among, list) or not 1 <= len(among) < 160 or not all(isinstance(r, str) and 1 <= len(r) <= 24 and '\0' not in r for r in among):
                raise ValueError('Invalid comparison')
            return json.loads(requests.ask({'reading': reading, 'limit': len(among) + 1, 'among': among, 'id': identity, **mark})[10:])
        if type(limit) is not int or not 1 <= limit <= 100:
            raise ValueError('Invalid candidate limit')
        if request.get('written') is True:
            # Readings of written text need no ranking either.
            return json.loads(requests.ask({'reading': reading, 'limit': limit, 'written': True, 'id': identity, **mark})[10:])
        started, stages = time.perf_counter(), {}
        key = normalized(reading)
        context, cached, spelling = None, key, orthography
        if stage is not None:
            mode = request.get('mode', 'automatic')
            if mode not in ('automatic', 'manual', 'reconversion'):
                raise ValueError('Invalid mode')
            context = v2_ranking.usable_context(request.get('context'), hidden, hidden)
            cached = stage.key(key, mode, context)
        if hidden:
            cached = None
            if orthography is not None:
                spelling = copy.copy(orthography)
                spelling.cache = OrderedDict()
        # What the search found is not kept, so it is asked again.
        traced = {} if request.get('trace') is True else None
        if cached is not None and cached in cache and traced is None:
            result = cache.pop(cached)
            cache[cached] = result
        else:
            payload = json.loads(requests.ask({'reading': reading, 'limit': 100, 'id': identity, **mark})[10:])
            asked = time.perf_counter()
            if payload.get('cancelled'):
                raise Cancelled
            alternatives = payload['alternatives']
            if not alternatives or len(alternatives) > 8192:
                raise ValueError('Invalid candidate pool')
            active = long_weights if sum('ぁ' <= c <= 'ヿ' for c in key) > config['short_length'] else weights
            costs = neural_costs(scorer, alternatives, active, neural_limit, check)
            scored = time.perf_counter()
            check()
            totals = judge = fallback = None
            if stage is not None:
                try:
                    totals, judge = stage.run(alternatives, costs, active, key, context, check)
                except Cancelled:
                    raise
                except v2_ranking.Timeout:
                    fallback = 'timeout'
                except Exception as error:  # the present ranking answers instead
                    fallback = 'error'
                    print(f'v2 ranking failed: {type(error).__name__}', file=sys.stderr, flush=True)
            present = payload, costs, active, key, config, spelling, doubts
            if totals is None:
                result, doubted, judged = arranged(*present)
            else:
                try:
                    result, doubted, judged = arranged(*present, totals, judge, stage_doubts)
                except Cancelled:
                    raise
                except Exception as error:
                    fallback = 'timeout' if isinstance(error, v2_ranking.Timeout) else 'error'
                    result, doubted, judged = arranged(*present, totals)
                # What is shown is decided without the stage; the stage decides its order.
                result = v2_ranking.keep(result, arranged(*present)[0])
            if traced is not None:
                traced = {'decoder': payload['surfaces'][:limit], 'origins': origins(result[:limit], alternatives, payload)}
                if stage is not None:
                    traced['ranking'] = fallback or 'v2'
            known = phrase_table(alternatives)
            result = result, [known.get(surface) for surface in result], doubted, judged
            if cached is not None and fallback is None:
                cache[cached] = result
                if len(cache) > 256:
                    cache.popitem(last=False)
            search = payload.get('searchMilliseconds', 0)
            stages = {'search': search, 'searchTransport': max(0, (asked - started) * 1000 - search),
                      'neural': (scored - asked) * 1000, 'rank': (time.perf_counter() - scored) * 1000}
        found = {'surfaces': result[0][:limit], 'phrases': result[1][:limit], **(traced or {})}
        if result[3] is not None:
            # What the list shown while typing leaves out; conversion shows it all.
            found['doubted'] = result[3].doubted(found['surfaces'], result[2])
            if traced is not None:
                found['doubts'] = [round(result[2][s], 4) if s in result[2] else None for s in found['surfaces']]
        if request.get('timed') is True:
            found['timings'] = {**stages, 'worker': (time.perf_counter() - started) * 1000}
        return found

    try:
        for request in requests:
            if request.get('forget') is True and 'cancel' in request:
                # What was just typed turned out to be protected or private. No answer.
                cache.clear()
                if orthography is not None:
                    orthography.cache.clear()
                requests.send({'cancel': 0, 'forget': True})
                continue
            identity = request.get('id', 0)
            if type(identity) is not int or identity < 0:
                raise ValueError('Invalid request number')
            try:
                found = answer(request, identity)
            except Cancelled:
                found = {'surfaces': [], 'cancelled': True}
            if identity:
                found['id'] = identity
            print('OREOREIME:' + json.dumps(found, ensure_ascii=False), flush=True)
    finally:
        worker.stdin.close()
        try:
            worker.wait(timeout=5)
        except subprocess.TimeoutExpired:
            worker.kill()
            worker.wait()


if __name__ == '__main__':
    main()
