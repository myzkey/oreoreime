"""The engine's stages one by one, for a diagnosis: run by the Python of the
engine (Packages/CorpusIME/Python/worker.py and its models), not by the tool.

It starts the search program with a trace, asks it to explain the spelling that
is wanted, and then ranks what it found the way worker.py does, step by step,
with worker.py's own functions: the order of the features and weights alone,
with the neural cost, with the orthography and consensus, with the validity
check, and with names, symbols and emoji. Each step is told apart, so that the
step that moved a spelling can be named. Whether the steps add up to what the
worker answers is for the caller to check. Reads one JSON request a line,
answers one a line; keeps nothing.

    python stages.py --worker-script worker.py --worker oreoreime-corpus --configuration profile.json
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import unicodedata

sys.dont_write_bytecode = True
_PREFIX = 'OREOREIME:'
#: The ranker's weights are the search's features, then the neural cost.
NAMES = ('lexical', 'connection', 'spelling', 'characters', 'words', 'tokens', 'kanji', 'unknownKana', 'content', 'neural')


def nfc(text):
    return unicodedata.normalize('NFC', text)


def rank_of(items, surface):
    return items.index(surface) + 1 if surface in items else None


def ranker_score(features, neural, weights):
    return sum(a * b for a, b in zip([*features, neural], weights))


def contributions(features, neural, weights):
    return {name: value * weight for name, value, weight in zip(NAMES, [*features, neural], weights)}


class Stages:
    def __init__(self, worker_script, program, configuration):
        sys.path.insert(0, str(Path(worker_script).resolve().parent))
        import worker
        from scorer import Scorer, mx
        self.worker = worker
        config = json.loads(Path(configuration).read_text())
        self.config = config
        worker.validate_word_ids(config['base_arguments'])
        self.short, self.long = config['short_weights'], config['long_weights']
        self.scorer = Scorer(Path(config['model']), batch_tokens=config.get('neural_batch_tokens', 1024))
        mx.set_cache_limit(config['metal_cache_bytes'])
        self.orthography = None
        if config['orthography_temperature'] < 1:
            from orthography import Orthography
            self.orthography = Orthography(Path(config['orthography_model']), config['orthography_mode'])
        self.doubts = None
        if config.get('validity'):
            from validity import Validity
            self.doubts = Validity(config['validity'])
        self.tagger = None
        try:
            import fugashi
            folder = config['orthography_model']
            self.tagger = fugashi.GenericTagger(f'-r "{folder}/dicrc" -d "{folder}"')
        except Exception:  # The parts of speech are a help, not a need.
            self.tagger = None
        self.search = subprocess.Popen([str(program), *worker.engine_arguments(config), '--trace'], stdin=subprocess.PIPE,
                                       stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, bufsize=1)

    def ask(self, request):
        self.search.stdin.write(json.dumps(request, ensure_ascii=False) + '\n')
        self.search.stdin.flush()
        while True:
            line = self.search.stdout.readline()
            if not line:
                raise RuntimeError('the search ended')
            if line.startswith(_PREFIX):
                answer = json.loads(line[len(_PREFIX):])
                if answer.get('error'):
                    raise RuntimeError(answer['error'])
                return answer

    def parts_of_speech(self, path):
        """The part of speech of each word of a path, as the morphology dictionary
        reads the whole spelling; of the word alone where the two cut otherwise."""
        if self.tagger is None:
            return [None] * len(path)
        pos = lambda word: '-'.join(part for part in word.feature[:2] if part and part != '*') or None
        spans, start = {}, 0
        for word in self.tagger(''.join(piece['surface'] for piece in path)):
            start += len(word.white_space)
            spans.setdefault(start, pos(word))
            start += len(word.surface)
        found, start = [], 0
        for piece in path:
            alone = self.tagger(piece['surface'])
            found.append(spans.get(start) if start in spans else (pos(alone[0]) if len(alone) == 1 else None))
            start += len(piece['surface'])
        return found

    def label(self, explained):
        for held in (explained.get('reference'), explained.get('first')):
            path = (held or {}).get('path') or []
            for piece, pos in zip(path, self.parts_of_speech(path)):
                piece['pos'] = pos if piece['origin'] == 'dictionary' else None

    def run(self, reading, wanted, budget):
        worker, config = self.worker, self.config
        payload = self.ask({'reading': reading, 'limit': 100, 'explain': wanted, 'budget': budget})
        explained = payload['explanation']
        self.label(explained)
        alternatives = payload['alternatives']
        key = worker.normalized(reading)
        long = sum('ぁ' <= c <= 'ヿ' for c in key) > config['short_length']
        weights = self.long if long else self.short
        result = {'search': explained, 'weights': weights, 'weightsFor': 'long' if long else 'short', 'names': NAMES,
                  'limits': {'neural': config.get('neural_limit')}, 'stages': {}, 'origins': {}}
        if not alternatives:
            return result
        costs = worker.neural_costs(self.scorer, alternatives, weights, config.get('neural_limit'))
        # Which costs were measured, and which were guessed from the characters.
        limit = config.get('neural_limit')
        measured = set(range(len(alternatives))) if limit is None or len(alternatives) <= limit else set(sorted(
            range(len(alternatives)), key=lambda i: (sum(a * b for a, b in zip(alternatives[i]['features'], weights)), alternatives[i]['surface']))[:limit])
        stages = result['stages']
        unique = lambda items: list(dict.fromkeys(nfc(a) for a in items))
        # All that the search keeps, in its own order; the ranker looks at all of them.
        stages['search'] = unique(a['surface'] for a in alternatives)
        stages['features'] = unique(a['surface'] for a in sorted(alternatives, key=lambda a: (sum(x * y for x, y in zip(a['features'], weights)), a['surface'])))[:100]
        stages['neural'] = worker.ranked(alternatives, costs, weights, key)
        stages['orthography'] = worker.ranked(alternatives, costs, weights, key, self.orthography, config['orthography_temperature'])
        consensus = None if payload.get('symbolCandidates') else config.get('consensus')
        ordered = worker.ranked(alternatives, costs, weights, key, self.orthography, config['orthography_temperature'], consensus)
        stages['consensus'] = ordered
        if self.doubts is not None:
            ordered = self.doubts.reorder(ordered, key)
        stages['validity'] = ordered
        ordered = worker.order_names(ordered, payload.get('nameSpellings', []))
        ordered = worker.everyday_first(ordered, payload.get('everydaySpelling'))
        ordered = worker.merge_symbols(ordered, key, payload.get('symbolCandidates', []), payload.get('symbolWordPriority', 0))
        ordered = worker.merge_emoji(ordered, payload.get('emojiCandidates', []))
        stages['worker'] = ordered
        result['origins'] = dict(zip(ordered, worker.origins(ordered, alternatives, payload)))
        # The ranker's view of each spelling of interest: its features, its neural cost, and their sum.
        best = {}
        for index, (alternative, cost) in enumerate(zip(alternatives, costs)):
            surface = nfc(alternative['surface'])
            score = ranker_score(alternative['features'], cost, weights)
            if surface not in best or score < best[surface]['score']:
                best[surface] = {'score': score, 'neural': cost, 'neuralMeasured': index in measured,
                                 'contributions': contributions(alternative['features'], cost, weights)}
        wanted = nfc(wanted)
        reference = explained.get('reference') or {}
        if wanted not in best and reference.get('reached'):
            # Not among what was found: what the ranker would make of it, had it been.
            cost = self.scorer.scores([wanted])[0]
            best[wanted] = {'score': ranker_score(reference['features'], cost, weights), 'neural': cost, 'neuralMeasured': True,
                            'contributions': contributions(reference['features'], cost, weights), 'notFound': True}
        shown_first = ordered[0] if ordered else None
        result['ranker'] = {surface: best[surface] for surface in {wanted, shown_first, *(items[0] for items in stages.values() if items)} if surface in best}
        if shown_first and shown_first not in (wanted, (explained.get('first') or {}).get('surface')) and result['origins'].get(shown_first) == 'search':
            # How the first that is shown is made, when the search did not put it first.
            other = self.ask({'reading': reading, 'limit': 100, 'explain': shown_first, 'budget': budget})['explanation']
            self.label(other)
            result['shownFirst'] = other.get('reference')
        return result

    def close(self):
        self.search.stdin.close()
        try:
            self.search.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.search.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--worker-script', type=Path, required=True)
    parser.add_argument('--worker', type=Path, required=True)
    parser.add_argument('--configuration', type=Path, required=True)
    args = parser.parse_args()
    stages = Stages(args.worker_script, args.worker, args.configuration)
    try:
        print(_PREFIX + json.dumps({'ready': True}), flush=True)
        for line in sys.stdin:
            request = json.loads(line)
            try:
                answer = stages.run(request['reading'], request['expect'], request.get('budget'))
            except Exception as error:  # One input fails; the next is asked.
                answer = {'error': f'{type(error).__name__}: {error}'}
            print(_PREFIX + json.dumps(answer, ensure_ascii=False), flush=True)
    finally:
        stages.close()


if __name__ == '__main__':
    main()
