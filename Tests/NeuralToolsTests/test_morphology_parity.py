"""The Rust morphological analyser (`src/morphology`) against fugashi (MeCab).

The rule, stated before measuring (docs/rust-morphology.md): for every text, and
for both ways in which fugashi is opened today, the words, whether each is
unknown, and all of its features are the same. No difference is tolerated; one
that is found is classified, and its effect on spelling keys and validity
features is given.

The fixture is a tiny made-up dictionary, so that it can be committed:
`test_morphology_parity.py --write` makes it anew, with fugashi's answers.
With a real dictionary, by hand:

    test_morphology_parity.py --texts OUTPUT.json   # made-up texts, seed 131
    test_morphology_parity.py --candidates SET.json COUNT OUTPUT.json   # spellings the search finds
    test_morphology_parity.py --compare DICTIONARY TEXTS.json...

SET.json is a training or development set of `[reading, sentence]`, never a
hold-out one; what is written stays in build/.
"""
from collections import Counter
import json
import os
from pathlib import Path
import random
import shutil
import struct
import subprocess
import sys
import tempfile
import unicodedata
import unittest

try:
    import fugashi
except ImportError:
    fugashi = None

ROOT = Path(__file__).resolve().parents[2]
FIXTURE = ROOT / 'Tests/Fixtures/morphology'
DICTIONARY = FIXTURE / 'tiny'
LONGEST = 65535
# What today's callers pass: orthography.py, then validity.py and v2_ranking.py.
OPENINGS = ('-r /dev/null -d {0}', '-r "{0}/dicrc" -d "{0}"')

# Name, longest, grouped, always, and its characters. Later kinds win; a
# character listed twice below is of both kinds, and its words are of the later.
KINDS = [
    ('DEFAULT', 0, 1, 0, []),
    ('SPACE', 0, 1, 0, [0x20, 0x09, 0x3000]),
    ('SYMBOL', 0, 1, 0, [0x3000, 0x3001, 0x3002, 0x21]),
    ('HIRAGANA', 2, 1, 0, range(0x3041, 0x3097)),
    ('KATAKANA', 3, 1, 1, [*range(0x30a1, 0x30fb), 0x30fc]),
    ('KANJI', 2, 0, 0, range(0x4e00, 0x9fb0)),
    ('NUMBER', 0, 1, 1, [0x4e00, 0x4e8c, 0x4e09, *range(0x30, 0x3a)]),
    ('ALPHA', 4, 0, 1, range(0x61, 0x7b)),
]
RIGHTS, LEFTS = 5, 4


def double_array(words):
    """From each word (bytes) to its number, as `(base, check)` units."""
    units = {0: [1, 0]}
    taken = {0}

    def place(prefix, items):
        codes = sorted({word[len(prefix)] + 1 if len(word) > len(prefix) else 0 for word, _ in items})
        base = 1
        while base in taken or any(base + code in units for code in codes):
            base += 1
        taken.add(base)
        for code in codes:
            units[base + code] = [0, base]
        for code in codes:
            if code == 0:
                units[base][0] = -next(value for word, value in items if word == prefix) - 1
            else:
                longer = prefix + bytes([code - 1])
                units[base + code][0] = place(longer, [item for item in items if item[0].startswith(longer)])
        return base

    units[0][0] = place(b'', sorted(words.items()))
    found = [units.get(i, [0, 0]) for i in range(max(units) + 1)]
    return b''.join(struct.pack('<iI', base, check) for base, check in found)


def dictionary(kind, entries):
    """`entries` are (spelling, left, right, cost, features), in order for each spelling."""
    by_word = {}
    for entry in entries:
        by_word.setdefault(entry[0].encode(), []).append(entry)
    table, features, index = b'', b'', {}
    for word, rows in sorted(by_word.items()):
        index[word] = (len(table) // 16) << 8 | len(rows)
        for _, left, right, cost, line in rows:
            table += struct.pack('<HHHhII', left, right, 0, cost, len(features), 0)
            features += line.encode() + b'\0'
    array = double_array(index)
    size = 72 + len(array) + len(table) + len(features)
    header = struct.pack('<10I', size ^ 0xef718f77, 102, kind, len(entries), RIGHTS, LEFTS, len(array), len(table), len(features), 0)
    return header + b'UTF-8'.ljust(32, b'\0') + array + table + features


def tiny_files():
    """A dictionary of made-up words. Few different costs, so that many paths tie."""
    rng = random.Random(131)
    alphabet = 'あいうかきアイウー山川一二ab、\u3099'
    spellings = {'a', 'b', 'ab', 'あ', 'い', 'う', '山', '山川', '一', '、', '𠮷川', 'アイ', 'か\u3099'}
    while len(spellings) < 60:
        spellings.add(''.join(rng.choice(alphabet) for _ in range(rng.randint(1, 4))))
    entries = []
    for number, word in enumerate(sorted(spellings)):
        for reading in range(rng.choice([1, 1, 2, 3])):
            fields = [f'pos{rng.randint(0, 3)}', *'*****', f'lemma{number}', f'form{number}-{reading}', *['*'] * 12, f'ヨミ{number}', *['*'] * 8]
            if number % 7 == 0:
                fields[24] = '"0,1"'
            if number % 11 == 0:
                fields[25] = '"say ""x"""'
            entries.append((word, rng.randrange(LEFTS), rng.randrange(RIGHTS), rng.choice([0, 100, 200, -100]), ','.join(fields)))
    unknown = [(name, rng.randrange(LEFTS), rng.randrange(RIGHTS), rng.choice([100, 200, 300]), f'unknown,{name.lower()}{i},*,*,*,*')
               for name, *_ in KINDS for i in range(rng.choice([1, 2]))]
    table = [1 << 0 | 0 << 18 | KINDS[0][1] << 26 | KINDS[0][2] << 30 | KINDS[0][3] << 31] * 0xffff
    for number, (_, longest, grouped, always, points) in enumerate(KINDS):
        for point in points:
            shared = table[point] & 0x3ffff if table[point] & 1 == 0 else 0
            table[point] = shared | 1 << number | number << 18 | longest << 26 | grouped << 30 | always << 31
    characters = struct.pack('<I', len(KINDS)) + b''.join(k[0].encode().ljust(32, b'\0') for k in KINDS) + struct.pack(f'<{0xffff}I', *table)
    matrix = struct.pack('<HH', RIGHTS, LEFTS) + struct.pack(f'<{RIGHTS * LEFTS}h', *(rng.choice([-100, 0, 0, 100]) for _ in range(RIGHTS * LEFTS)))
    # A size of run that MeCab does not take from here, to notice if it ever did.
    settings = '; Made-up dictionary for tests\ndictionary-charset = utf8\nconfig-charset = utf8\ncost-factor = 700\nmax-grouping-size = 3\nbos-feature = BOS/EOS\n'
    return {'sys.dic': dictionary(0, entries), 'unk.dic': dictionary(2, unknown), 'char.bin': characters, 'matrix.bin': matrix,
            'dicrc': settings.encode()}


def tiny_texts():
    rng = random.Random(132)
    found = ['', ' ', '\u3000', ' \u3000、', '\u3000、あ', 'あ ', ' あ', 'あ  い', 'あ\tい\u3000', 'あ\nい', 'a\0b', '\0', '𠮷', '𠮷川𠮷',
             '😀😀', '\uffff', 'あ\uffff\uffffい', '\ufeff', 'か\u3099', 'が', '"', ',', 'ZZZ', 'é', 'e\u0301', '一山二', '山一二川',
             *(c * n for c in 'アあzQ一山、1' for n in (1, 2, 3, 4, 5, 24, 25, 26, 27, 60)), 'あいう山川ab、' * 200]
    alphabet = 'あいうかきアイウー山川一二ab、\u3099' * 3 + 'zﾊQé☃𠮷😀1\u3000 \t\n'
    return found + [''.join(rng.choice(alphabet) for _ in range(rng.randint(1, 30))) for _ in range(400)]


def edge_texts():
    """Made-up texts for a real dictionary."""
    rng = random.Random(131)
    blocks = {'hiragana': (0x3041, 0x309f), 'katakana': (0x30a0, 0x30ff), 'kanji': (0x4e00, 0x9fff), 'common': (0x4e00, 0x5fff),
              'extension': (0x3400, 0x4dbf), 'ascii': (0x20, 0x7e), 'wide': (0xff01, 0xff9f), 'symbols': (0x2000, 0x2bff), 'punctuation': (0x3000, 0x303f),
              'greek': (0x370, 0x3ff), 'cyrillic': (0x400, 0x4ff), 'latin': (0xa0, 0x24f), 'marks': (0x300, 0x36f), 'digits': (0x30, 0x39),
              'planes': (0x20000, 0x2a6df), 'emoji': (0x1f300, 0x1faff), 'spaces': (0x09, 0x0d), 'compatible': (0xf900, 0xfaff),
              'hangul': (0xac00, 0xd7a3), 'any': (0x1, 0xffff), 'numerals': None, 'voicing': None}
    lists = {'numerals': '〇一二三四五六七八九十百千万億0123456789０１２', 'voicing': 'かきはひうカハ\u3099\u309a゛゜'}

    def character(name):
        if name in lists:
            return rng.choice(lists[name])
        while True:
            point = rng.randint(*blocks[name])
            if not 0xd800 <= point <= 0xdfff:
                return chr(point)

    found = tiny_texts()
    # Every character of the basic plane, alone and twice.
    found += [chr(p) * n for p in range(0x10000) if not 0xd800 <= p <= 0xdfff for n in (1, 2)]
    names = sorted(blocks)
    for _ in range(60000):
        chosen = [rng.choice(names) for _ in range(rng.randint(1, 4))]
        found.append(''.join(character(rng.choice(chosen)) for _ in range(rng.randint(1, 24))))
    for _ in range(300):
        chosen = [rng.choice(names) for _ in range(3)]
        found.append(''.join(character(rng.choice(chosen)) for _ in range(rng.randint(200, 3000))))
    found += ['東京都に住んでいる。' * 1000, 'ア' * 20000, 'あ' * 21845, '一' * 5000, ' ' * 5000 + '猫']
    return found


def candidate_texts(path, count):
    """The sentences of a set, and every spelling that the search hands to the ranking for COUNT of them."""
    if 'holdout' in path.resolve().name:
        raise SystemExit('Hold-out sentences are not for this')
    items = json.loads(path.read_text())
    chosen = random.Random(131).sample(items, min(count, len(items)))
    profile = json.loads((ROOT / 'Data/engine-profile.json').read_text())
    requests = ''.join(json.dumps({'reading': reading, 'limit': 100}, ensure_ascii=False) + '\n' for reading, _ in chosen)
    result = subprocess.run([str(binary()), *profile['base_arguments'], '--trace'], input=requests, capture_output=True, text=True, cwd=ROOT, check=True)
    found = dict.fromkeys(sentence for _, sentence in items)
    answers = [json.loads(line[10:]) for line in result.stdout.splitlines() if line.startswith('OREOREIME:')]
    if len(answers) != len(chosen):
        raise SystemExit('The search did not answer every reading')
    for answer in answers:
        for alternative in answer['alternatives']:
            # As the callers do: orthography.py and v2_ranking.py normalize first, validity.py gets what worker.py did.
            found[alternative['surface']] = None
            found[unicodedata.normalize('NFC', alternative['surface'])] = None
    print(json.dumps({'sentences': len(items), 'searched': len(chosen), 'texts': len(found)}))
    return list(found)


def reference(tagger, text):
    return [[word.surface, word.is_unk, list(word.feature)] for word in tagger(text)]


def openings(directory):
    return [fugashi.GenericTagger(opening.format(directory)) for opening in OPENINGS]


def binary():
    configured = os.environ.get('OREOREIME_CORPUS_BINARY')
    if configured:
        return Path(configured)
    for build in ['release', 'debug']:
        path = ROOT / 'Packages/CorpusIME/target' / build / 'oreoreime-corpus'
        if path.exists():
            return path
    return None


def rust(directory, texts, *extra):
    """The analyser's answers, one at a time: there may be a great many."""
    with tempfile.TemporaryFile('w+') as given, tempfile.TemporaryFile('w+') as got:
        given.writelines(json.dumps(text, ensure_ascii=False) + '\n' for text in texts)
        given.seek(0)
        result = subprocess.run([str(binary()), 'morphemes', '--dictionary', str(directory), *extra], stdin=given, stdout=got,
                                stderr=subprocess.PIPE, text=True)
        if result.returncode:
            raise AssertionError(result.stderr)
        got.seek(0)
        for line in got:
            yield json.loads(line)


def difference(expected, got):
    """What kind of difference it is, or None."""
    if got == expected:
        return None
    if isinstance(got, dict):
        return 'refused'
    if [row[0] for row in got] != [row[0] for row in expected]:
        return 'words'
    if [row[1] for row in got] != [row[1] for row in expected]:
        return 'unknown'
    return 'features'


def compare(directory, texts, *extra):
    taggers = openings(directory)
    kinds, shown, words, unknown = Counter(), [], 0, 0
    for text, got in zip(texts, rust(directory, texts, *extra), strict=True):
        answers = [reference(tagger, text) for tagger in taggers]
        kinds['between the two openings'] += answers[0] != answers[1]
        for answer in answers:
            kind = difference(answer, got)
            kinds['same' if kind is None else kind] += 1
            if kind and len(shown) < 20:
                shown.append([kind, text[:80], [row[0] for row in answer][:20], got if isinstance(got, dict) else [row[0] for row in got][:20]])
        words += len(answers[0])
        unknown += sum(row[1] for row in answers[0])
    return {'texts': len(texts), 'words': words, 'unknown': unknown, 'comparisons': dict(kinds), 'differences': shown}


def write():
    shutil.rmtree(FIXTURE, ignore_errors=True)
    DICTIONARY.mkdir(parents=True)
    for name, data in tiny_files().items():
        (DICTIONARY / name).write_bytes(data)
    first, second = openings(DICTIONARY)
    features, rows = [], []
    for text in tiny_texts():
        answer = reference(first, text)
        if reference(second, text) != answer:
            raise SystemExit('fugashi answers differently in its two openings')
        for word in answer:
            if word[2] not in features:
                features.append(word[2])
        rows.append([text, [[surface, unknown, features.index(found)] for surface, unknown, found in answer]])
    features, rows = (',\n'.join(json.dumps(row, ensure_ascii=False) for row in part) for part in (features, rows))
    (FIXTURE / 'tiny-expected.json').write_text(f'{{"features": [\n{features}\n],\n"answers": [\n{rows}\n]}}\n')


def saved():
    """Each text of the fixture with fugashi's answer. The features are kept once each."""
    found = json.loads((FIXTURE / 'tiny-expected.json').read_text())
    return [(text, [[surface, unknown, found['features'][number]] for surface, unknown, number in answer]) for text, answer in found['answers']]


class FixtureTests(unittest.TestCase):
    def test_the_dictionary_is_the_made_up_one(self):
        for name, data in tiny_files().items():
            self.assertEqual((DICTIONARY / name).read_bytes(), data, name)
        self.assertEqual([row[0] for row in saved()], tiny_texts())

    @unittest.skipIf(binary() is None, 'Build oreoreime-corpus first')
    def test_rust_gives_the_saved_answers(self):
        rows = saved()
        for (text, expected), got in zip(rows, rust(DICTIONARY, [row[0] for row in rows]), strict=True):
            self.assertEqual(got, expected, text)

    @unittest.skipIf(fugashi is None, 'fugashi is an optional local research dependency')
    def test_the_saved_answers_are_those_of_fugashi(self):
        for tagger in openings(DICTIONARY):
            for text, expected in saved():
                self.assertEqual(reference(tagger, text), expected, text)


if __name__ == '__main__':
    if sys.argv[1:] == ['--write']:
        write()
    elif sys.argv[1:2] == ['--texts'] and len(sys.argv) == 3:
        Path(sys.argv[2]).write_text(json.dumps(edge_texts(), ensure_ascii=False))
    elif sys.argv[1:2] == ['--candidates'] and len(sys.argv) == 5:
        Path(sys.argv[4]).write_text(json.dumps(candidate_texts(Path(sys.argv[2]), int(sys.argv[3])), ensure_ascii=False))
    elif sys.argv[1:2] == ['--compare'] and len(sys.argv) > 3:
        for name in sys.argv[3:]:
            print(name, json.dumps(compare(Path(sys.argv[2]), json.loads(Path(name).read_text())), ensure_ascii=False, indent=1))
    else:
        unittest.main()
