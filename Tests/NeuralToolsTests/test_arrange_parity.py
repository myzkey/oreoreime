"""Ranking in Rust (`src/arrange`) against worker.py and what it calls.

The rule, stated before measuring (docs/rust-arrange.md): from the same answer of
the search and the same scores of the character model, for every list,

- the whole list, the list before it was judged, and what is shown of it are the
  same, string for string and in the same order;
- the phrases, the places left out while typing (`doubted`), where each comes
  from (`origins`) and the doubts rounded to four places are the same;
- what worker.py cannot answer (it raises) is an error here too. Rust may also
  refuse a score that is NaN or infinite: Python's order then depends on how it
  sorts, or it raises.

No difference is tolerated. One that is found is classified by the first step at
which it shows. Scoring in Rust as well is compared separately, for information:
its scores differ in the last bits, so an order may too.

The fixture is made up, so that it can be committed: it uses the tiny dictionary
of test_morphology_parity.py and the judge of test_validity_parity.py.
`test_arrange_parity.py --write` makes it anew, with the answers of worker.py.
With the real data, by hand:

    test_arrange_parity.py --worker CONFIGURATION LEXICON.bin SET.json COUNT [--prefixes] [--rust-model] [--save FILE]
    test_arrange_parity.py --worker CONFIGURATION LEXICON.bin --tables COUNT
    test_arrange_parity.py --edges CONFIGURATION LEXICON.bin COUNT    # made-up lists, seed 132
    test_arrange_parity.py --bench CONFIGURATION REQUESTS.jsonl [PASSES]    # times and memory of worker.py

CONFIGURATION is the profile that cargo xtask configure-engine writes. SET.json is
a training or development set of `[reading, sentence]`, never a hold-out one;
what is written stays in build/.
"""
from collections import Counter
import io
import json
import math
import os
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import threading
import time
import types
import unicodedata
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / 'Packages/CorpusIME/Python'), str(Path(__file__).parent)]

if '--bench' in sys.argv:
    # Only ranking is measured: MLX is neither used nor counted.
    sys.modules['scorer'] = types.SimpleNamespace(Scorer=None, mx=None, sha=None)
try:
    import fugashi
    import orthography
    import validity
    import worker
except ImportError:
    fugashi = orthography = validity = worker = None
from test_morphology_parity import DICTIONARY, binary  # noqa: E402
import test_validity_parity  # noqa: E402

FIXTURE = ROOT / 'Tests/Fixtures/arrange'
JUDGE = ROOT / 'Tests/Fixtures/validity'
FIELDS = ('ranked', 'arranged', 'surfaces', 'phrases', 'origins', 'doubted', 'doubts')


# Both sides


class Reference:
    """worker.py from the scores on, without the search and the model."""

    def __init__(self, config, doubts=None):
        self.config, self.doubts = config, doubts
        self.orthography = orthography.Orthography(Path(config['orthography_model']), config['orthography_mode']) if config['orthography_temperature'] < 1 else None

    def weights(self, key):
        return self.config['long_weights' if sum('ぁ' <= c <= 'ヿ' for c in key) > self.config['short_length'] else 'short_weights']

    def answer(self, row):
        """In the words of the Rust command."""
        payload, scores, key = row['payload'], row['scores'], worker.normalized(row['reading'])
        alternatives, seen = payload['alternatives'], []
        try:
            if not alternatives or len(alternatives) > 8192:
                raise ValueError('Invalid candidate pool')
            weights = self.weights(key)
            asked = types.SimpleNamespace(scores=lambda texts, check: scores if len(texts) == len(scores) else [][0])
            costs = worker.neural_costs(asked, alternatives, weights, self.config.get('neural_limit'))
            ranked = worker.ranked

            def noted(*args):
                seen.append(ranked(*args))
                return seen[-1]

            with mock.patch.object(worker, 'ranked', noted):
                result, doubted, judged = worker.arranged(payload, costs, weights, key, self.config, self.orthography, self.doubts)
        except (ValueError, IndexError) as error:
            return {'error': str(error)}
        return written(payload, seen[-1], result, doubted, judged, row['limit'])


def written(payload, ranked, result, doubted, judged, limit):
    known, shown = worker.phrase_table(payload['alternatives']), result[:limit]
    found = {'ranked': ranked, 'arranged': result, 'surfaces': shown, 'phrases': [known.get(s) for s in shown],
             'origins': worker.origins(shown, payload['alternatives'], payload)}
    if judged is not None:
        found.update(doubted=judged.doubted(shown, doubted), doubts=[round(float(doubted[s]), 4) if s in doubted else None for s in shown])
    return json.loads(json.dumps(found))


def exact(row):
    """Numbers as strings, which Rust reads to the last bit."""
    payload = {**row['payload'], 'alternatives': [{'surface': a['surface'], 'features': [repr(float(f)) for f in a['features']], 'phrases': a.get('phrases', [])}
                                                  for a in row['payload']['alternatives']]}
    return {**row, 'payload': payload, **({'scores': [repr(float(s)) for s in row['scores']]} if 'scores' in row else {})}


class Rust:
    def __init__(self, configuration, lexicon, *extra, program=None):
        arguments = ['--lexicon', str(lexicon)] if lexicon else []
        self.process = subprocess.Popen([str(program or binary()), 'arrange', '--profile', str(configuration), *arguments, *extra],
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, cwd=ROOT)

    def answer(self, row):
        self.process.stdin.write(json.dumps(row, ensure_ascii=False) + '\n')
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.process.stdin.close()
        self.process.wait()
        self.process.stdout.close()


def difference(wanted, got):
    """The first step at which two answers differ, or None."""
    if 'error' in wanted or 'error' in got:
        return None if 'error' in wanted and 'error' in got else 'refused by Rust only' if 'error' in got else 'refused by Python only'
    if 'failed' in got:
        return 'judge failed'
    return next((name for name in FIELDS if wanted.get(name) != got.get(name)), None)


def neighbours(wanted, got):
    """Whether all that differs is that some candidates changed places with the next one."""
    wanted, place = list(wanted), 0
    while len(wanted) == len(got) and place < len(got) - 1:
        if wanted[place] != got[place]:
            wanted[place:place + 2] = wanted[place + 1], wanted[place]
            place += 1
        place += 1
    return wanted == got


class Differences:
    def __init__(self):
        self.kinds, self.counts, self.shown = Counter(), Counter(), []

    def add(self, row, wanted, got):
        kind = difference(wanted, got)
        if kind == 'refused by Rust only' and not all(math.isfinite(s) for s in row['scores']):
            kind += ': a score is NaN or infinite'
        elif kind == 'ranked' and neighbours(wanted[kind], got[kind]):
            kind += ': neighbours swapped'
        self.kinds[kind or 'same'] += 1
        payload, reading = row['payload'], worker.normalized(row['reading'])
        self.counts.update({
            'lists': 1, 'alternatives': len(payload['alternatives']), 'refused by both': 'error' in wanted and 'error' in got,
            'more than 100 spellings': len({a['surface'] for a in payload['alternatives']}) > 100, 'long weights': sum('ぁ' <= c <= 'ヿ' for c in reading) > 8,
            'symbols': bool(payload.get('symbolCandidates')), 'emoji': bool(payload.get('emojiCandidates')), 'names': bool(payload.get('nameSpellings')),
            'everyday': bool(payload.get('everydaySpelling')), 'doubted': bool(wanted.get('doubted')), 'reordered after ranking': wanted.get('ranked') != wanted.get('arranged')})
        if kind and len(self.shown) < 20:
            step = kind.split(':')[0]
            self.shown.append([kind, row['reading'], wanted.get(step), got.get(step)])

    def report(self):
        return {**self.counts, 'kinds': dict(self.kinds), 'differences': self.shown}


# Real lists


def asked_sentences(path, count, prefixes):
    if 'holdout' in path.resolve().name:
        raise SystemExit('Hold-out sentences are not for this')
    items, rng = json.loads(path.read_text()), random.Random(132)
    readings = [reading for reading, _ in rng.sample(items, min(count, len(items)))]
    return [r[:rng.randint(1, min(12, len(r)))] for r in readings] if prefixes else readings


def asked_tables(count):
    """Whole readings that have a name, an everyday spelling, symbols or emoji."""
    found = [line.split('\t')[0] for name in ('names', 'everyday', 'emoji') for line in (ROOT / f'Data/{name}.tsv').read_text().splitlines() if line and line[0] != '#']
    source = (ROOT / 'Packages/CorpusIME/src/symbols.rs').read_text().split('_ => &[]')[0]
    rng = random.Random(132)
    symbols = [json.loads(f'"{part}"') for line in source.splitlines() if '=>' in line or '|' in line for part in line.split('=>')[0].split('"')[1::2] if '\\' not in part]
    return [*dict.fromkeys(symbols), *rng.sample(sorted(set(found)), min(count, len(set(found))))]


def compare_worker(configuration, lexicon, readings, model, save):
    """What worker.py answers, against Rust from the same payload and scores."""
    rng, found, scored = random.Random(133), Differences(), Differences()
    get, put = os.pipe()
    limits = [rng.choice([8, 30, 100]) for _ in readings]

    def ask():
        with open(put, 'w') as stream:
            for reading, limit in zip(readings, limits):
                stream.write(json.dumps({'reading': reading, 'limit': limit, 'trace': True}, ensure_ascii=False) + '\n')

    noted, saved = {}, open(save, 'w') if save else None
    arranged, ranked, scores = worker.arranged, worker.ranked, worker.Scorer.scores

    def note(name, function):
        def call(*args, **more):
            noted[name] = function(*args, **more)
            if name == 'arranged':
                noted['payload'], noted['reading'] = args[0], args[3]
            return noted[name]
        return call

    class Answers(io.StringIO):
        def __init__(self):
            super().__init__()
            self.done = 0

        def write(self, text):
            if text.startswith('OREOREIME:'):
                self.compare(json.loads(text[10:]))
            return len(text)

        def compare(self, answer):
            limit = limits[self.done]
            self.done += 1
            row = {'reading': noted['reading'], 'limit': limit, 'payload': noted['payload'], 'scores': noted['scores']}
            wanted = {name: answer[name] for name in FIELDS if name in answer}
            wanted.update(ranked=noted['ranked'], arranged=noted['arranged'][0])
            sent = exact(row)
            found.add(row, wanted, rust.answer(sent))
            if own:
                scored.add(row, wanted, own.answer({k: v for k, v in sent.items() if k != 'scores'}))
            if saved:
                saved.write(json.dumps(sent, ensure_ascii=False) + '\n')
            if self.done % 1000 == 0:
                print(self.done, dict(found.kinds), dict(scored.kinds), file=sys.stderr, flush=True)

    requests, output = worker.Requests, sys.stdout
    config = json.loads(Path(configuration).read_text())
    own = Rust(configuration, lexicon, '--model', config['model'], *(['--kernel', 'accelerate'] if os.environ.get('ARRANGE_PROGRAM') else []),
               program=os.environ.get('ARRANGE_PROGRAM')) if model else None
    threading.Thread(target=ask, daemon=True).start()
    with Rust(configuration, lexicon) as rust, mock.patch.object(worker, 'arranged', note('arranged', arranged)), mock.patch.object(worker, 'ranked', note('ranked', ranked)), \
            mock.patch.object(worker.Scorer, 'scores', note('scores', scores)), mock.patch.object(worker, 'Requests', lambda _, process: requests(get, process)), \
            mock.patch.object(sys, 'argv', ['worker.py', '--worker', str(binary()), '--configuration', str(configuration)]), \
            mock.patch.object(sys, 'stdout', Answers()):
        try:
            worker.main()
        finally:
            sys.stdout = output
    if own:
        own.__exit__()
    if saved:
        saved.close()
    return {'same scores': found.report(), **({'scores of Rust': scored.report()} if own else {})}


# Made-up lists


def made_up(rng, words, readings, sizes, exact_numbers=False):
    """An answer of the search, and scores. Few different numbers, so that many tie."""
    reading, size = rng.choice(readings), rng.choice(sizes)
    key = unicodedata.normalize('NFC', reading)

    def surface():
        return ''.join(rng.choice(words) for _ in range(rng.randint(1, 5)))

    def number(high):
        if exact_numbers and rng.random() < 0.7:
            return rng.uniform(-high / 4, high)
        return rng.choice([0.0, 0.5, 1.0, 1.25, 2.0, 3.0]) if rng.random() < 0.5 else round(rng.uniform(0, high), 3)

    known = [surface() for _ in range(size)]
    kana = [reading, ''.join(chr(ord(c) + 96) if 'ぁ' <= c <= 'ゖ' else c for c in key)]
    for place in range(size):
        if rng.random() < 0.03:
            known[place] = rng.choice(kana)
        elif rng.random() < 0.05:
            known[place] = unicodedata.normalize('NFD', known[rng.randrange(size)])
    alternatives = [{'surface': s, 'features': [number(20) for _ in range(9)], 'phrases': [[len(reading), s]] if rng.random() < 0.8 else []} for s in known]
    payload = {'alternatives': alternatives}
    extra = lambda count: list(dict.fromkeys(rng.choice(known) if known and rng.random() < 0.4 else surface() for _ in range(count)))  # noqa: E731
    if rng.random() < 0.3:
        payload['nameSpellings'] = extra(rng.randint(1, 4))
    if rng.random() < 0.2:
        payload['everydaySpelling'] = extra(1)[0]
    if rng.random() < 0.2:
        payload['symbolCandidates'] = [*extra(rng.randint(1, 20)), *([reading] if rng.random() < 0.3 else [])]
        payload['symbolCandidates'] = list(dict.fromkeys(payload['symbolCandidates']))
        payload['symbolWordPriority'] = rng.choice([0, 10])
    if rng.random() < 0.3:
        emoji = list(dict.fromkeys(rng.choice(['😀', '😃', '🐱', '🎂', '❤\ufe0f', '🍣', *known[:3]]) for _ in range(rng.randint(1, 8))))
        payload['emojiCandidates'] = [[5 if i < 3 else 20, e] for i, e in enumerate(emoji)] if rng.random() < 0.8 else [[1, e] for e in emoji]
    return {'reading': reading, 'limit': rng.choice([1, 8, 30, 100]), 'payload': payload}


def with_scores(rng, row, limit, exact_numbers=False):
    count = len(row['payload']['alternatives'])
    count = count if limit is None else min(count, limit)
    scores = [rng.uniform(0, 60) if exact_numbers else rng.choice([4.0, 8.0, 8.5, round(rng.uniform(0, 40), 3)]) for _ in range(count)]
    return {**row, 'scores': scores}


REAL_WORDS = ['美術館', '美術', '観', '館', '一緒', '一書', '東京', '都', '設計', 'ガメン', '画面', 'データ', '猫', '寝子', 'ねこ', '々', '人々', 'を', 'が', 'に', 'の', 'する', 'した', 'です', '出来る', 'できる',
              '行う', '行なう', 'ヴ', 'ー', 'A', 'IME', '１', '2', '十', '、', '。', '「', '😀', '𠮷野家', 'か\u3099', 'が', '㈱', 'é', ' ', '\u3000']
REAL_READINGS = ['ねこ', 'びじゅつかん', 'とうきょうとのびじゅつかん', 'か', 'かn', 'ime', 'IME', 'ー', '12', '１２', '。', '「', 'か\u3099めん', 'ガメン', 'ゔぁゖゝ', '😀', 'あ' * 256]


def variants(config):
    """Other settings than today's, which the module must rank by too."""
    without = lambda *names, **more: {**{k: v for k, v in config.items() if k not in names}, **more}  # noqa: E731
    return {'as configured': config, 'no judge': without('validity'), 'no consensus': without('consensus'), 'all are scored': without('neural_limit'),
            'spellings stay': without('consensus', orthography_temperature=1), 'full keys': without(orthography_mode='full', orthography_temperature=0.4),
            'characters': without(consensus={'strength': 32, 'temperature': 9, 'support': 32, 'decision': 10}),
            'any kind': without(consensus={'strength': 9, 'temperature': 3.5, 'metric': 'lemma', 'support': 5, 'decision': 3})}


def compare_edges(configuration, lexicon, count):
    config, reports = json.loads(Path(configuration).read_text()), {}
    sizes = [0, 1, 2, 3, 5, 9, 10, 11, 20, 50, 97, 98, 99, 100, 101, 102, 103, 127, 128, 129, 200, 400]
    with tempfile.TemporaryDirectory() as folder:
        for name, settings in variants(config).items():
            rng, found = random.Random(132), Differences()
            profile = Path(folder) / 'profile.json'
            profile.write_text(json.dumps(settings))
            reference = Reference(settings, validity.Validity(settings['validity']) if 'validity' in settings else None)
            with Rust(profile, lexicon if 'validity' in settings else None) as rust:
                for number in range(count):
                    row = made_up(rng, REAL_WORDS, REAL_READINGS, sizes, number % 2 == 0)
                    row = with_scores(rng, row, settings.get('neural_limit'), number % 2 == 0)
                    if number % 100 == 7 and row['scores']:
                        row['scores'][0] = rng.choice([float('nan'), float('inf'), 1e308, -0.0])
                    found.add(row, reference.answer(row), rust.answer(exact(row)))
            reports[name] = found.report()
    return reports


def bench(configuration, path, passes):
    import resource
    config, begun = json.loads(Path(configuration).read_text()), time.perf_counter()
    reference = Reference(config, validity.Validity(config['validity']))
    opened, reports = (time.perf_counter() - begun) * 1e3, []
    rows = []
    for line in Path(path).open():
        row = json.loads(line)
        for a in row['payload']['alternatives']:
            a['features'] = [float(f) for f in a['features']]
        scores = [float(s) for s in row['scores']]
        key = row['reading']
        costs = worker.neural_costs(types.SimpleNamespace(scores=lambda *_: scores), row['payload']['alternatives'], reference.weights(key), config.get('neural_limit'))
        rows.append((row, key, costs))
    for _ in range(passes):
        times = []
        for row, key, costs in rows:
            begun = time.perf_counter()
            result, doubted, judged = worker.arranged(row['payload'], costs, reference.weights(key), key, config, reference.orthography, reference.doubts)
            known, shown = worker.phrase_table(row['payload']['alternatives']), result[:row['limit']]
            _ = [known.get(s) for s in shown], judged.doubted(shown, doubted)
            times.append((time.perf_counter() - begun) * 1e6)
        ordered = sorted(times)
        reports.append({'lists': len(rows), 'total_ms': sum(times) / 1e3, 'first_us': times[0], 'p50_us': ordered[len(times) // 2],
                        'p95_us': ordered[int(len(times) * .95)], 'max_us': ordered[-1]})
    return {'open_ms': opened, 'passes': reports, 'max_rss': resource.getrusage(resource.RUSAGE_SELF).ru_maxrss}


# The fixture

TINY_WORDS = ['あ', 'い', 'う', '山', '川', '山川', '一', '二', '、', 'ア', 'アイ', 'a', 'ab', 'か\u3099', '𠮷川', '々', ' ', 'Q', '😀']
TINY_READINGS = ['あい', 'やまかわ', 'あいうえおかきくけこ', 'か\u3099い', 'アイ', 'a', 'ー', 'あいab', '12', '、']


def tiny_profiles():
    """Read from the repository's root, as the engine's own profile."""
    validity_part = {**test_validity_parity.tiny_profile()['validity']}
    config = {'short_weights': [1, 1.5, 3, 1, 1, 2, -1, 0, 1, 1], 'long_weights': [0.621, 1.045, 2.64, 0.89, 0.796, 3.461, -0.561, -0.017, 0.464, 0.626], 'short_length': 8,
              'neural_limit': 32, 'orthography_temperature': 0.93, 'orthography_mode': 'lemma', 'orthography_model': validity_part['morphology'],
              'consensus': {'name': 'made up', 'strength': 4, 'temperature': 2, 'metric': 'lemma', 'support': 16, 'decision': 8, 'same_pos': True}, 'validity': validity_part}
    return variants(config)


def tiny_rows():
    rng, rows = random.Random(136), []
    for name, config in tiny_profiles().items():
        sizes = [0, 1, 2, 3, 6, 9, 14] * (4 if name == 'as configured' else 1)
        for size in [*sizes, 34, 150] if name in ('as configured', 'no judge') else sizes:
            rows.append({'profile': name, **with_scores(rng, made_up(rng, TINY_WORDS, TINY_READINGS, [size]), config.get('neural_limit'))})
    return rows


class Tiny:
    """worker.py with the made-up files."""

    def __init__(self, folder):
        self.judge = test_validity_parity.tiny_judge(folder)

    def answer(self, row):
        config = {**tiny_profiles()[row['profile']], 'orthography_model': str(DICTIONARY)}
        return Reference(config, self.judge if 'validity' in config else None).answer(row)


def write():
    FIXTURE.mkdir(parents=True, exist_ok=True)
    (FIXTURE / 'profiles.json').write_text(json.dumps(tiny_profiles(), indent=1) + '\n')
    with tempfile.TemporaryDirectory() as folder:
        tiny = Tiny(folder)
        rows = [{**row, 'answer': tiny.answer(row)} for row in tiny_rows()]
    (FIXTURE / 'expected.json').write_text('[\n' + ',\n'.join(json.dumps(row, ensure_ascii=False, separators=(',', ':')) for row in rows) + '\n]\n')


def saved():
    return json.loads((FIXTURE / 'expected.json').read_text())


class FixtureTests(unittest.TestCase):
    def test_the_files_are_the_made_up_ones(self):
        self.assertEqual(json.loads((FIXTURE / 'profiles.json').read_text()), tiny_profiles())
        self.assertEqual([{k: v for k, v in row.items() if k != 'answer'} for row in saved()], tiny_rows())

    def test_the_fixture_has_every_outcome(self):
        rows = saved()
        answers = [row['answer'] for row in rows]
        self.assertTrue(any('error' in a for a in answers))
        self.assertTrue(any(a.get('doubted') for a in answers))
        self.assertTrue(any(len(a.get('ranked', [])) == 100 for a in answers))
        for name in ('nameSpellings', 'everydaySpelling', 'symbolCandidates', 'emojiCandidates'):
            self.assertTrue(any(row['payload'].get(name) for row in rows), name)

    @unittest.skipIf(binary() is None, 'Build oreoreime-corpus first')
    def test_rust_gives_the_saved_answers(self):
        rows = saved()
        with tempfile.TemporaryDirectory() as folder:
            for name, config in tiny_profiles().items():
                profile = Path(folder) / 'profile.json'
                profile.write_text(json.dumps(config))
                with Rust(profile, JUDGE / 'lexicon.bin' if 'validity' in config else None) as rust:
                    for row in rows:
                        if row['profile'] == name:
                            for sent in (row, exact(row)):
                                self.assertIsNone(difference(row['answer'], rust.answer({k: v for k, v in sent.items() if k != 'answer'})), row)

    @unittest.skipIf(worker is None, 'MLX, fugashi and numpy are optional local research dependencies')
    def test_the_saved_answers_are_those_of_worker_py(self):
        with tempfile.TemporaryDirectory() as folder:
            tiny = Tiny(folder)
            for row in saved():
                self.assertIsNone(difference(row['answer'], tiny.answer(row)), row)


def main(command, values):
    def flag(name):
        return name in values and not values.remove(name)

    if command == '--write' and not values:
        return write()
    if command == '--worker':
        prefixes, model, save = flag('--prefixes'), flag('--rust-model'), None
        if '--save' in values:
            place = values.index('--save')
            save = values[place + 1]
            del values[place:place + 2]
        configuration, lexicon, path, count = values
        readings = asked_tables(int(count)) if path == '--tables' else asked_sentences(Path(path), int(count), prefixes)
        return print(json.dumps(compare_worker(configuration, lexicon, readings, model, save), ensure_ascii=False, indent=1))
    if command == '--edges':
        return print(json.dumps(compare_edges(values[0], values[1], int(values[2])), ensure_ascii=False, indent=1))
    if command == '--bench':
        return print(json.dumps(bench(values[0], values[1], int(values[2]) if len(values) > 2 else 1)))
    raise SystemExit(__doc__)


if __name__ == '__main__':
    if len(sys.argv) > 1:
        main(sys.argv[1], sys.argv[2:])
    else:
        unittest.main()
