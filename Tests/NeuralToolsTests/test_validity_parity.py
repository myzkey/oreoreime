"""The Rust validity judge (`src/validity`) against validity.py.

The rule, stated before measuring (docs/rust-validity.md): for every list,

- the features that count or tell (`EXACT`) are the same, and the others differ by 1e-12 at most;
- how much each candidate is doubted differs by 1e-9 at most;
- which candidates are judged, the order of the candidates, and the places that
  the list shown while typing leaves out are the same, without exception.

A difference that is found is classified.

The fixture is made up, so that it can be committed: it judges with the tiny
dictionary of test_morphology_parity.py. `test_validity_parity.py --write` makes
it anew, with the answers of validity.py. With the real data, by hand:

    test_validity_parity.py --edges OUTPUT.json    # made-up lists, seed 133
    test_validity_parity.py --lists CONFIGURATION SET.json COUNT OUTPUT.json    # what the worker judges
    test_validity_parity.py --compare LEXICON.bin LISTS.json...
    test_validity_parity.py --rows LEXICON.bin LABELS.tsv    # one row at a time, as for training
    test_validity_parity.py --bench LISTS.json [PASSES]    # times and memory of validity.py

CONFIGURATION is the profile that cargo xtask configure-engine writes. SET.json is
a training or development set of `[reading, sentence]`, never a hold-out one;
what is written stays in build/.
"""
from collections import Counter
import csv
import io
import json
import os
from pathlib import Path
import random
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / 'Packages/CorpusIME/Python'), str(Path(__file__).parent)]

try:
    import fugashi
    import validity
except ImportError:
    fugashi = validity = None
from test_morphology_parity import DICTIONARY, binary  # noqa: E402

FIXTURE = ROOT / 'Tests/Fixtures/validity'
PROFILE = ROOT / 'Data/engine-profile.json'
FLOATS = {'minlog', 'meanlog', 'pairs', 'kanji', 'kana', 'logrank', 'd_minlog', 'd_meanlog', 'd_pairs'}
CLOSE, SURE = 1e-12, 1e-9


# Both sides


def reference(judge, reading, surfaces):
    """What validity.py says of a list, in the words of the Rust command."""
    doubts = judge.judge(surfaces, reading)
    order = judge.reorder(surfaces, reading, doubts)
    top = validity.describe(judge.tagger, judge.words, reading, surfaces[0]) if surfaces else None
    # Some are NumPy's numbers.
    return {'features': [[float(value) for value in validity.features(judge.tagger, judge.words, reading, surface, rank, surfaces[0], top)]
                         for rank, surface in enumerate(surfaces[:judge.window], 1)],
            'doubts': [[surface, doubt] for surface, doubt in doubts.items()], 'order': order, 'doubted': judge.doubted(order, doubts)}


def rust(profile, lexicon, requests, *extra):
    with tempfile.TemporaryFile('w+') as given, tempfile.TemporaryFile('w+') as got:
        given.writelines(json.dumps(request, ensure_ascii=False) + '\n' for request in requests)
        given.seek(0)
        result = subprocess.run([str(binary()), 'validity', '--profile', str(profile), '--lexicon', str(lexicon), *extra], stdin=given, stdout=got,
                                stderr=subprocess.PIPE, text=True, cwd=ROOT)
        if result.returncode:
            raise AssertionError(result.stderr)
        got.seek(0)
        for line in got:
            yield json.loads(line)


class Differences:
    def __init__(self):
        self.kinds, self.shown = Counter(), []
        self.feature = self.doubt = 0.0
        self.inexact = Counter()

    def features(self, wanted, got):
        """The kinds of difference between two rows of features."""
        if wanted is None or got is None:
            return set() if wanted is got else {'not analysed'}
        kinds = set()
        for name, a, b in zip(validity.NAMES if validity else NAMES, wanted, got, strict=True):
            self.feature = max(self.feature, abs(a - b))
            self.inexact[name] += a != b
            if a != b if name not in FLOATS else not abs(a - b) <= CLOSE:
                kinds.add('feature ' + name)
        return kinds

    def probability(self, wanted, got):
        self.doubt = max(self.doubt, abs(wanted - got))
        self.inexact['doubt'] += wanted != got
        return set() if abs(wanted - got) <= SURE else {'doubt'}

    def listed(self, wanted, got):
        kinds = {'rows'} if len(wanted['features']) != len(got['features']) else set()
        for a, b in zip(wanted['features'], got['features']):
            kinds |= self.features(a, b)
        if [s for s, _ in wanted['doubts']] != [s for s, _ in got['doubts']]:
            kinds.add('judged')
        else:
            for (_, a), (_, b) in zip(wanted['doubts'], got['doubts']):
                kinds |= self.probability(a, b)
        return kinds | {name for name in ('order', 'doubted') if wanted[name] != got[name]}

    def add(self, kinds, what):
        self.kinds.update(kinds or {'same'})
        if kinds and len(self.shown) < 20:
            self.shown.append([sorted(kinds), what])

    def report(self):
        return {'kinds': dict(self.kinds), 'largest feature difference': self.feature, 'largest doubt difference': self.doubt,
                'not bit for bit': {k: v for k, v in self.inexact.items() if v}, 'differences': self.shown}


NAMES = ('tokens', 'unk', 'single', 'kata', 'minlog', 'meanlog', 'pairs', 'npairs', 'readok', 'trans', 'len', 'kanji', 'kana', 'ascii',
         'rank', 'logrank', 'first', 'd_minlog', 'd_meanlog', 'd_pairs', 'd_npairs', 'd_trans', 'd_single', 'd_unk', 'd_tokens')


def configured():
    return validity.Validity({name: str(ROOT / value) if isinstance(value, str) else value
                              for name, value in json.loads(PROFILE.read_text())['validity'].items()})


def compare(judge, profile, lexicon, lists, *extra):
    found, counts = Differences(), Counter()
    requests = ({'reading': reading, 'surfaces': surfaces} for reading, surfaces in lists)
    for (reading, surfaces), got in zip(lists, rust(profile, lexicon, requests, *extra), strict=True):
        wanted = reference(judge, reading, surfaces)
        counts.update(lists=1, rows=len(wanted['features']), judged=len(wanted['doubts']), moved=wanted['order'] != surfaces, left_out=len(wanted['doubted']))
        found.add(found.listed(wanted, got), [reading, surfaces[:20]])
    return {**counts, **found.report()}


def compare_rows(lexicon, path):
    """The table that train_validity.py reads."""
    judge, found = configured(), Differences()
    with path.open(newline='', encoding='utf-8') as stream:
        rows = [{'reading': r['reading'], 'surface': r['surface'], 'rank': int(r['rank']), 'first': r['first']} for r in csv.DictReader(stream, delimiter='\t')]
    for row, got in zip(rows, rust(PROFILE, lexicon, rows), strict=True):
        wanted = validity.features(judge.tagger, judge.words, *row.values())
        found.add(found.features(wanted, got['features']) | found.probability(judge.doubt(*row.values()), got['doubt']), list(row.values()))
    return {'rows': len(rows), **found.report()}


# Lists


def edge_lists():
    """Made-up lists for a real dictionary."""
    rng = random.Random(133)
    words = ['美術館', '美術', '観', '館', '一緒', '一書', '東京', '都', '設計', 'ガメン', '画面', 'データ', '猫', '々', '〆', '人々', 'を', 'が', 'に', 'の', 'する', 'した', 'です',
             'ヴ', 'ヷ', 'ー', '・', 'ｶﾅ', 'A', 'b', 'IME', 'ｋ', '１', '2', '、', '。', '「', '😀', '𠮷', '𠮷野家', 'か\u3099', '゛', 'ゝ', 'ヽ', ' ', '\u3000', '\t', '\n', '\0', '\ufeff', 'é', '㈱']
    readings = ['びじゅつかん', 'いっしょ', 'とうきょうと', 'がめんせっけい', 'か', 'かn', 'ime', 'IME', 'かn\n', 'かn\n\n', 'ゔぁ', 'ゕゖゝ', 'らーめん', '', 'あ1a', 'にほんごｋ']

    def surface():
        return ''.join(rng.choice(words) for _ in range(rng.randint(1, 6)))

    lists = [['か', surfaces] for surfaces in (
        [], ['蚊'], ['蚊', '課'], ['', '蚊', '課'], ['蚊', '', '課'], ['蚊', '蚊', '蚊', '課'], ['蚊', '課', '課', '課', '科'], ['か', 'カ', '蚊'], ['カ', 'か', 'ヵ', 'ゕ'],
        ['\0', '蚊', '蚊\0課', '課'], [' ', '\u3000', '蚊', ' 蚊 '], ['A', 'B', '😀', '。', 'ｶ', '蚊'], ['蚊'] * 30, [chr(0x4e00 + i) for i in range(120)],
        ['蚊', 'あ' * 3000, '山' * 3000, 'ア' * 3000, 'a蚊' * 1000], ['山' * 3000, '蚊', '課'])]
    # Each edge of the kinds of characters, alone and beside a word.
    edges = [chr(p + d) for p in (0x3041, 0x3096, 0x309f, 0x30a0, 0x30a1, 0x30f6, 0x30ff, 0x4e00, 0x9fff, 0x3005, 0x7f, 0x80) for d in (-1, 0, 1)]
    lists += [[reading, ['蚊', *(c for c in edges[i:i + 9]), *(c + '蚊' for c in edges[i:i + 9])]] for i in range(0, len(edges), 9) for reading in ('か', 'ゔ')]
    # The same reading in kana, at every place, with letters after it or not.
    for reading in readings:
        said = validity.katakana(reading)
        lists += [[reading, [*(surface() for _ in range(n)), reading, said, reading.rstrip('nime\n'), surface()]] for n in range(1, 6)]
    for _ in range(6000):
        found = list(dict.fromkeys(surface() for _ in range(rng.randint(1, 30))))
        lists.append([rng.choice(readings), found])
    for _ in range(1000):
        # Lists of the ranking never repeat a spelling. If one did, both should agree.
        few = [surface() for _ in range(4)]
        lists.append([rng.choice(readings), [rng.choice(few) for _ in range(rng.randint(1, 25))]])
    return lists


def worker_lists(configuration, path, count):
    """The lists that worker.py hands to validity.py for COUNT sentences of a set."""
    if 'holdout' in path.resolve().name:
        raise SystemExit('Hold-out sentences are not for this')
    import threading
    import worker
    items = json.loads(path.read_text())
    chosen = random.Random(133).sample(items, min(count, len(items)))
    lists = []

    class Recorder(validity.Validity):
        def judge(self, result, reading):
            lists.append([reading, list(result)])
            return super().judge(result, reading)

    get, put = os.pipe()

    def ask():
        with open(put, 'w') as stream:
            stream.writelines(json.dumps({'reading': reading, 'limit': 8}, ensure_ascii=False) + '\n' for reading, _ in chosen)

    requests = worker.Requests
    threading.Thread(target=ask, daemon=True).start()
    with mock.patch.object(validity, 'Validity', Recorder), mock.patch.object(worker, 'Requests', lambda _, process: requests(get, process)), \
            mock.patch.object(sys, 'argv', ['worker.py', '--worker', str(binary()), '--configuration', str(configuration)]), \
            mock.patch.object(sys, 'stdout', io.StringIO()):
        worker.main()
    print(json.dumps({'asked': len(chosen), 'lists': len(lists)}), file=sys.stderr)
    return lists


def bench(lists, passes):
    """Times of validity.py, in the words of the Rust command's --bench."""
    import resource
    begun = time.perf_counter()
    judge = configured()
    opened, reports = (time.perf_counter() - begun) * 1e3, []
    for _ in range(passes):
        times = []
        for reading, surfaces in lists:
            begun = time.perf_counter()
            doubts = judge.judge(surfaces, reading)
            judge.doubted(judge.reorder(surfaces, reading, doubts), doubts)
            times.append((time.perf_counter() - begun) * 1e6)
        ordered = sorted(times)
        reports.append({'lists': len(lists), 'total_ms': sum(times) / 1e3, 'first_us': times[0], 'p50_us': ordered[len(times) // 2],
                        'p95_us': ordered[int(len(times) * .95)], 'max_us': ordered[-1]})
    return {'open_ms': opened, 'passes': reports, 'max_rss': resource.getrusage(resource.RUSAGE_SELF).ru_maxrss}


# The fixture


def tiny_model():
    """Words of the tiny dictionary, some never found, and some pairs of them."""
    rng = random.Random(133)
    words = ['', 'あ', 'い', 'う', '山', '山川', '一', '二', '、', 'アイ', 'a', 'ab', 'か\u3099', '𠮷川', '川', 'ア', 'アイウ', 'い山', '々', 'zz']
    counts = [500, *(rng.choice([0, 1, 7, 90, 12345]) for _ in words[1:])]
    pairs = sorted({(rng.randrange(1, len(words)), rng.randrange(1, len(words))) for _ in range(120)})
    model = b'OREWORD5' + struct.pack('<II', len(words), len(pairs)) + struct.pack(f'<{len(words)}I', *counts)
    # The vocabulary has grown by one word since.
    return [*words, '川山'], model + b''.join(struct.pack('<QI', a << 32 | b, 3) for a, b in pairs)


def tiny_weights():
    rng = random.Random(134)

    def numbers(low, high):
        return [round(rng.uniform(low, high), 6) for _ in NAMES]

    return {'names': list(NAMES), 'weights': numbers(-0.8, 0.8), 'bias': 1.25, 'mean': numbers(-1, 3), 'scale': numbers(0.4, 3), 'trained': {'source': 'made up'}}


def tiny_lists():
    rng = random.Random(135)
    alphabet = ['あ', 'い', 'う', '山', '川', '一', '二', '、', 'ア', 'イ', 'ウ', 'ー', 'a', 'b', 'か\u3099', '𠮷川', '々', ' ', '\u3000', 'Q', '😀']

    def surface():
        return ''.join(rng.choice(alphabet) for _ in range(rng.randint(1, 7)))

    readings = ['よみ', 'よみ4よみ10', 'あい', 'あいa', 'あいab\n', 'ゔゖ', 'a', '']
    lists = [['あい', surfaces] for surfaces in ([], ['山'], ['山', '川'], ['山', '', '川'], ['', '山', '川'], ['あい', 'アイ', '山'], ['山', '川', '川', '一'],
                                               ['a', '😀', 'ab', '、'], ['山\0川', '山', '一'], ['山'] * 9)]
    return lists + [[rng.choice(readings), list(dict.fromkeys(surface() for _ in range(rng.randint(2, 14))))] for _ in range(80)]


def tiny_profile():
    """Read from the repository's root, as the engine's own profile."""
    return {'validity': {'weights': 'Tests/Fixtures/validity/weights.json', 'morphology': str(DICTIONARY.relative_to(ROOT)), 'threshold': 0.75, 'automatic_threshold': 0.6, 'window': 10}}


def tiny_judge(folder):
    """validity.py with the made-up files."""
    validity.make_lexicon(FIXTURE / 'vocabulary.json', FIXTURE / 'wordlm.bin', Path(folder) / 'lexicon.npz')
    settings = tiny_profile()['validity']
    return validity.Validity({**settings, 'weights': str(ROOT / settings['weights']), 'morphology': str(DICTIONARY), 'lexicon': str(Path(folder) / 'lexicon.npz')})


def make_lexicon(folder):
    output = Path(folder) / 'lexicon.bin'
    subprocess.run([str(binary()), 'validity-lexicon', '--vocabulary', str(FIXTURE / 'vocabulary.json'), '--word-model', str(FIXTURE / 'wordlm.bin'),
                    '--output', str(output)], check=True, capture_output=True, text=True)
    return output


def write():
    shutil.rmtree(FIXTURE, ignore_errors=True)
    FIXTURE.mkdir(parents=True)
    vocabulary, model = tiny_model()
    (FIXTURE / 'vocabulary.json').write_text(json.dumps(vocabulary, ensure_ascii=False) + '\n')
    (FIXTURE / 'wordlm.bin').write_bytes(model)
    (FIXTURE / 'weights.json').write_text(json.dumps(tiny_weights(), ensure_ascii=False, indent=1) + '\n')
    (FIXTURE / 'profile.json').write_text(json.dumps(tiny_profile(), indent=1) + '\n')
    with tempfile.TemporaryDirectory() as folder:
        judge = tiny_judge(folder)
        rows = [{'reading': reading, 'surfaces': surfaces, **reference(judge, reading, surfaces)} for reading, surfaces in tiny_lists()]
        shutil.copy(make_lexicon(folder), FIXTURE / 'lexicon.bin')
    (FIXTURE / 'expected.json').write_text('[\n' + ',\n'.join(json.dumps(row, ensure_ascii=False) for row in rows) + '\n]\n')


def saved():
    return json.loads((FIXTURE / 'expected.json').read_text())


class FixtureTests(unittest.TestCase):
    def test_the_files_are_the_made_up_ones(self):
        vocabulary, model = tiny_model()
        self.assertEqual(json.loads((FIXTURE / 'vocabulary.json').read_text()), vocabulary)
        self.assertEqual((FIXTURE / 'wordlm.bin').read_bytes(), model)
        self.assertEqual(json.loads((FIXTURE / 'weights.json').read_text()), tiny_weights())
        self.assertEqual(json.loads((FIXTURE / 'profile.json').read_text()), tiny_profile())
        self.assertEqual([[row['reading'], row['surfaces']] for row in saved()], tiny_lists())

    def test_the_fixture_has_every_outcome(self):
        rows = saved()
        self.assertGreater(sum(row['order'] != row['surfaces'] for row in rows), 20)
        self.assertGreater(sum(bool(row['doubted']) for row in rows), 20)
        self.assertGreater(sum(row['order'] == row['surfaces'] for row in rows), 20)

    @unittest.skipIf(binary() is None, 'Build oreoreime-corpus first')
    def test_rust_gives_the_saved_answers(self):
        rows, found = saved(), Differences()
        for row, got in zip(rows, rust(FIXTURE / 'profile.json', FIXTURE / 'lexicon.bin', rows), strict=True):
            self.assertEqual(found.listed(row, got), set(), row)

    @unittest.skipIf(binary() is None, 'Build oreoreime-corpus first')
    def test_the_lexicon_is_made_from_the_same_sources(self):
        with tempfile.TemporaryDirectory() as folder:
            made = make_lexicon(folder)
            self.assertEqual(made.read_bytes(), (FIXTURE / 'lexicon.bin').read_bytes())
            manifest = json.loads((made.parent / 'manifest.json').read_text())
            self.assertIs(manifest['external_engine_assets_used'], False)
            self.assertEqual(manifest['artifacts']['lexicon.bin']['bytes'], made.stat().st_size)
            with self.assertRaises(subprocess.CalledProcessError):
                make_lexicon(folder)

    @unittest.skipIf(validity is None, 'fugashi and numpy are optional local research dependencies')
    def test_the_saved_answers_are_those_of_validity_py(self):
        self.assertEqual(validity.NAMES, NAMES)
        found = Differences()
        with tempfile.TemporaryDirectory() as folder:
            judge = tiny_judge(folder)
            for row in saved():
                self.assertEqual(found.listed(row, reference(judge, row['reading'], row['surfaces'])), set(), row)


if __name__ == '__main__':
    command, values = (sys.argv[1] if len(sys.argv) > 1 else ''), sys.argv[2:]
    if command == '--write' and not values:
        write()
    elif command == '--edges' and len(values) == 1:
        Path(values[0]).write_text(json.dumps(edge_lists(), ensure_ascii=False))
    elif command == '--lists' and len(values) == 4:
        Path(values[3]).write_text(json.dumps(worker_lists(Path(values[0]), Path(values[1]), int(values[2])), ensure_ascii=False))
    elif command == '--compare' and len(values) > 1:
        judge = configured()
        for name in values[1:]:
            print(name, json.dumps(compare(judge, PROFILE, values[0], json.loads(Path(name).read_text())), ensure_ascii=False, indent=1))
    elif command == '--rows' and len(values) == 2:
        print(json.dumps(compare_rows(values[0], Path(values[1])), ensure_ascii=False, indent=1))
    elif command == '--bench' and len(values) in (1, 2):
        print(json.dumps(bench(json.loads(Path(values[0]).read_text()), int(values[1]) if len(values) > 1 else 1)))
    else:
        unittest.main()
