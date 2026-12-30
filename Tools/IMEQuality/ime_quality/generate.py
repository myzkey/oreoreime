"""Makes input from a vocabulary written for this project, the same each time."""
from __future__ import annotations

from collections import Counter, defaultdict
from collections.abc import Iterable, Iterator
from dataclasses import dataclass, field
import csv
import hashlib
import io
import itertools
import json
from pathlib import Path

from .errors import RefusedData
from .keys import Unit, beginnings, joined, units
from .model import MAX_RECORDS, canonical, digest, normalized_reading, number, text
from .paths import ROOT, read_limited

#: Changes whenever the same options would give something else.
VERSION = 1
VOCABULARY = Path(__file__).resolve().parents[1] / 'vocabulary.tsv'
FIXTURES = ('Tests/Fixtures/suggestion-positive-v1.json', 'Tests/Fixtures/suggestion-accepted-variants-v1.json')
SPLITS = ('train', 'development', 'holdout')
#: Of what is not the beginning of something else, in hundredths.
SHARES = {'fixture': 8, 'general': 8, 'loanword': 3, 'technical': 3, 'latin': 1, 'name': 6, 'homophone': 3, 'conversation': 2, 'compound': 14, 'sentence': 34, 'typo': 10, 'number': 7, 'symbol': 1}
PREFIX_SHARE = 30
SPLIT_SHARES = {'train': 60, 'development': 20, 'holdout': 20}

Accepted = tuple[str, ...]
# What may stand beside any word. It says nothing about a split.
_TIMES = [('きょう', ('今日', 'きょう')), ('あした', ('明日', 'あした')), ('きのう', ('昨日', 'きのう')), ('らいしゅう', ('来週',)), ('あさから', ('朝から',)), ('いっしょに', ('一緒に', 'いっしょに'))]
#: Which endings a time goes with; the others go with all.
_PAST = {'きのう': True, 'きょう': None, 'あさから': None, 'いっしょに': None}
_ENDINGS = {'stem': [('ます', ('ます',)), ('ました', ('ました',)), ('ません', ('ません',)), ('ましょう', ('ましょう',)), ('たいです', ('たいです',)), ('ますか', ('ますか',))],
            'te': [('ください', ('ください', '下さい')), ('います', ('います',)), ('もらいました', ('もらいました', '貰いました'))],
            'dictionary': [('ことができます', ('ことができます', '事ができます')), ('まえに', ('前に', 'まえに')), ('よていです', ('予定です',))]}
_SUFFIXES = {'data': ['いちらん=一覧', 'けんすう=件数', 'ばんごう=番号'], 'tool': ['はんばい=販売', 'しゅうり=修理'], 'event': ['よてい=予定', 'けっか=結果', 'ちゅうし=中止', 'たんとうしゃ=担当者'],
             'plain': ['について=について', 'とは=とは', 'のれい=の例'], 'place': ['しゅうへん=周辺', 'まで=まで', 'からくる=から来る'], 'person': ['さん=さん', 'さま=様', 'せんせい=先生', 'ぶちょう=部長'],
             'food': ['せんもんてん=専門店', 'がすきです=が好きです'], 'thing': ['うりば=売り場', 'のなか=の中'], 'verb': ['のがすきです=のが好きです', 'ことにする=ことにする'], 'adjective': []}
_PARTICLES = {'place': ('に', 'に'), 'person': ('に', 'に')}
_VOWELS = {'a': 'a', 'i': 'u', 'u': 'i', 'e': 'e', 'o': 'i'}


@dataclass(frozen=True)
class Word:
    kind: str
    types: tuple[str, ...]
    reading: str
    surfaces: Accepted
    forms: str

    @property
    def root(self) -> str:
        return f'{self.kind}/{self.reading}/{self.surfaces[0]}'


@dataclass
class Input:
    reading: str
    accepted: Accepted
    category: str
    roots: tuple[str, ...]
    source: str = 'vocabulary'
    pieces: list[Unit] | None = None
    keys: str | None = None
    unfinished: str = ''
    prefix_of: str | None = None
    split: str = ''
    family: str = ''
    id: str = field(default='')

    def record(self, seed: int) -> dict[str, object]:
        content = {'reading': self.reading, 'typed_keys': self.keys, 'unfinished': self.unfinished, 'accepted': list(self.accepted), 'category': self.category, 'family': self.family,
                   'roots': list(self.roots), 'split': self.split, 'prefix_of': self.prefix_of, 'mode': None, 'source': self.source, 'license': 'MIT'}
        return {'id': self.id or 'synthetic-' + digest(content)[:16], **content, 'seed': seed}


def skeleton(reading: str) -> str:
    """The same for readings that differ only in how they are written."""
    value = normalized_reading(reading).replace('ー', '')
    return value.translate(str.maketrans('ぁぃぅぇぉゃゅょっゎゔづぢ', 'あいうえおやゆよつわぶずじ'))


def vocabulary(data: bytes) -> list[Word]:
    rows = list(csv.DictReader(io.StringIO(data.decode()), delimiter='\t'))
    words = [Word(row['kind'], tuple(row['type'].split(',')), text(row['reading'], 'reading'), tuple(row['surfaces'].split('|')), '' if row['forms'] == '-' else row['forms']) for row in rows]
    for word in words:
        if normalized_reading(word.reading) != word.reading or not all(word.surfaces):
            raise RefusedData(f'{word.reading}: not a reading with its spellings')
    if len({word.root for word in words}) != len(words):
        raise RefusedData('a word is there twice')
    return words


def _order(seed: int, value: str) -> bytes:
    # Not random.Random: its order is not promised for other versions of Python.
    return hashlib.sha256(f'{VERSION}|{seed}|{value}'.encode()).digest()


def _together(parts: Iterable[Accepted]) -> Accepted:
    return tuple(''.join(choice) for choice in itertools.islice(itertools.product(*parts), 24))


class Splits:
    """Puts words that belong together on one side. It does not depend on the
    seed: a word that was held out once stays so in every other set."""

    def __init__(self, words: list[Word], fixtures: list[str]):
        parent = {word.root: word.root for word in words}

        def find(root: str) -> str:
            while parent[root] != root:
                root = parent[root]
            return root
        self.bones = {word.root: skeleton(word.reading) for word in words}
        texts = {word.root: [self.bones[word.root], *(skeleton(part.split('=')[0]) for part in word.forms.split(';') if '=' in part)] for word in words}
        for one, other in itertools.permutations(words, 2):
            bone = self.bones[one.root]
            # Also the same spelling: 公園 as a place and among homophones.
            if any(bone == item or len(bone) >= 3 and bone in item for item in texts[other.root]) or set(one.surfaces) & set(other.surfaces):
                first, second = sorted((find(one.root), find(other.root)))
                parent[second] = first
        self.family = {root: find(root) for root in parent}
        # The present exclusions were chosen by looking at these, so nothing about
        # them can be held out any more.
        known = {self.family[root] for root, bone in self.bones.items() if len(bone) >= 3 and any(bone in item for item in map(skeleton, fixtures))}
        self.split = {}
        for family in set(self.family.values()):
            self.split[family] = 'train' if family in known else _side(family)

    def of(self, roots: Iterable[str]) -> str | None:
        """None for words of different sides, which must not meet."""
        found = {self.split[self.family[root]] for root in roots}
        return found.pop() if len(found) == 1 else None

    def strangers(self, reading: str, split: str) -> list[str]:
        """Words of another side that the reading contains."""
        bones = skeleton(reading)
        return [root for root, bone in self.bones.items() if len(bone) >= 3 and bone in bones and self.split[self.family[root]] != split]


def _forms(word: Word) -> dict[str, tuple[str, Accepted]]:
    if word.forms == 'suru':
        return {name: (word.reading + ending, tuple(surface + ending for surface in word.surfaces)) for name, ending in (('stem', 'し'), ('te', 'して'), ('dictionary', 'する'))}
    if word.forms == 'ichidan':
        return {name: (word.reading + ending, tuple(surface + ending for surface in word.surfaces)) for name, ending in (('stem', ''), ('te', 'て'), ('dictionary', 'る'))}
    te, dictionary = (part.split('=') for part in word.forms.split(';'))
    return {'stem': (word.reading, word.surfaces), 'te': (te[0], (te[1],)), 'dictionary': (dictionary[0], (dictionary[1],))}


def _words(words: list[Word]) -> Iterator[Input]:
    for word in words:
        if word.kind in ('general', 'loanword', 'technical', 'latin', 'conversation', 'symbol', 'homophone'):
            yield Input(word.reading, word.surfaces, word.kind, (word.root,))
        elif word.kind in ('place', 'person'):
            yield Input(word.reading, word.surfaces, 'name', (word.root,))
        if word.kind == 'homophone':
            for example in word.forms.split(';'):
                reading, surfaces = example.split('=')
                yield Input(reading, tuple(surfaces.split('|')), 'homophone', (word.root,))


def _composed(words: list[Word], splits: Splits) -> Iterator[Input]:
    nouns = [word for word in words if word.kind in ('general', 'loanword', 'technical', 'place', 'person')]
    verbs = [(word, _forms(word)) for word in words if word.kind == 'verb']
    for noun in nouns:
        for suffix in _SUFFIXES[noun.types[0]]:
            reading, surface = suffix.split('=')
            category = 'name' if noun.kind in ('place', 'person') else 'compound'
            yield Input(noun.reading + reading, _together((noun.surfaces, (surface,))), category, (noun.root,))
        if noun.types[0] == 'adjective':
            for other in nouns:
                if other.types[0] in ('thing', 'place', 'food', 'tool') and other.kind != 'place' and splits.of((noun.root, other.root)):
                    yield Input(noun.reading + other.reading, _together((noun.surfaces, other.surfaces)), 'compound', (noun.root, other.root))
        for verb, forms in verbs:
            if noun.types[0] not in verb.types or not splits.of((noun.root, verb.root)):
                continue
            particle = _PARTICLES.get(noun.types[0], ('を', 'を'))
            for form, endings in _ENDINGS.items():
                reading, surfaces = forms[form]
                for ending, written in endings:
                    whole = noun.reading + particle[0] + reading + ending
                    accepted = _together((noun.surfaces, (particle[1],), surfaces, written))
                    yield Input(whole, accepted, 'sentence', (noun.root, verb.root))
                    for time, times in _TIMES:
                        if _PAST.get(time, False) not in (None, ending in ('ました', 'もらいました')):
                            continue
                        yield Input(time + whole, _together((times, accepted)), 'sentence', (noun.root, verb.root))


def _numbers() -> Iterator[Input]:
    for month, day in itertools.product(range(1, 13), range(1, 29, 3)):
        yield Input(f'{month}がつ{day}にち', (f'{month}月{day}日',), 'number', ())
    for value in range(1, 60):
        yield Input(f'{value}ふん', (f'{value}分',), 'number', ())
        yield Input(f'{value * 150}えん', (f'{value * 150}円',), 'number', ())
        yield Input(f'{value}にん', (f'{value}人',), 'number', ())
        yield Input(f'{value * 7}+{value + 3}=', (str(value * 8 + 3),), 'number', ())
        yield Input(f'{value}*{value % 9 + 2}=', (str(value * (value % 9 + 2)),), 'number', ())
    for hour, minute in itertools.product(range(0, 24), (0, 10, 15, 30, 45)):
        yield Input(f'{hour}じ' + (f'{minute}ふん' if minute else ''), (f'{hour}時' + (f'{minute}分' if minute else ''),), 'number', ())


def _mistakes(whole: Input) -> Iterator[Input]:
    """Slips that still give kana. What was meant is accepted; it may not be the
    only sensible answer."""
    pieces = whole.pieces or []
    for index, (kana, keys) in enumerate(pieces):
        changed = [pieces[:index] + pieces[index + 1:], pieces[:index] + [pieces[index]] + pieces[index:]]
        if index + 1 < len(pieces):
            changed.append(pieces[:index] + [pieces[index + 1], pieces[index]] + pieces[index + 2:])
        for other in changed:
            reading = joined(other)[0]
            if len(other) >= 3 and reading != whole.reading and units(reading) is not None:
                yield Input(reading, whole.accepted, 'typo', whole.roots, prefix_of=None)


def _fixtures(files: dict[str, bytes], words: list[Word]) -> tuple[list[Input], int]:
    found: dict[str, dict[str, None]] = {}
    held = 0
    for name, data in files.items():
        for item in json.loads(data):
            reading = normalized_reading(item['reading'])
            accepted = found.setdefault(reading, {})
            if item['category'] == 'deferred-do-not-delete':
                held += 1  # Nobody has decided yet, so it is no answer.
            else:
                accepted.update(dict.fromkeys(item['accepted']))
    bones = [(word.root, skeleton(word.reading)) for word in words]
    return [Input(reading, tuple(accepted), 'fixture', tuple(root for root, bone in bones if len(bone) >= 3 and bone in skeleton(reading)), source='fixtures') for reading, accepted in found.items()], held


def generate(count: int, seed: int, prefixes: bool) -> tuple[list[dict[str, object]], dict[str, object]]:
    number(count, 'count', 1, MAX_RECORDS)
    number(seed, 'seed', 0, (1 << 63) - 1)
    data = read_limited(VOCABULARY)
    files = {name: read_limited(ROOT / name) for name in FIXTURES}
    words = vocabulary(data)
    fixtures, held = _fixtures(files, words)
    splits = Splits(words, [item.reading for item in fixtures])
    seen: dict[tuple[str, str], Input] = {}
    sides: dict[tuple[str, str], str] = {}
    dropped: Counter[str] = Counter()

    def take(item: Input) -> bool:
        """Adds it, unless it is there or would tell one side about another."""
        item.family = item.family or (splits.family[item.roots[0]] if item.roots else f'{item.category}:{item.reading}')
        marks = [('reading', skeleton(item.reading)), *(('spelling', surface) for surface in item.accepted)]
        if (item.reading, item.unfinished) in seen:
            dropped['repeated'] += 1
            return False
        if any(sides.get(mark, item.split) != item.split for mark in marks) or splits.strangers(item.reading, item.split):
            dropped['leak'] += 1
            return False
        if item.keys is None:
            item.pieces = units(item.reading)
            item.keys = joined(item.pieces)[1] if item.pieces else None
        seen[item.reading, item.unfinished] = item
        sides.update(dict.fromkeys(marks, item.split))
        item.id = str(item.record(seed)['id'])
        return True

    pools: dict[str, dict[str, list[Input]]] = defaultdict(lambda: {split: [] for split in SPLITS})
    readings: dict[str, Input] = {}
    for item in itertools.chain(fixtures, _words(words), _composed(words, splits), _numbers()):
        # One reading, all of its spellings: 公園 the place and 講演 the homophone.
        if known := readings.get(item.reading):
            known.accepted = tuple(dict.fromkeys((*known.accepted, *item.accepted)))
        else:
            readings[item.reading] = item
            item.split = 'train' if item.source == 'fixtures' else splits.of(item.roots) or '' if item.roots else _side(item.reading)
            pools[item.category][item.split].append(item)
    whole = count if not prefixes else count - count * PREFIX_SHARE // 100
    chosen: list[Input] = []

    def fill(category: str, wanted: int) -> None:
        left = wanted
        # Each side its share, then whatever is there.
        for split, goal in [(split, wanted * share // 100) for split, share in SPLIT_SHARES.items()] + [(split, wanted) for split in SPLITS]:
            pool = pools[category][split]
            while pool and goal > 0 and left > 0:
                item = pool.pop()
                if take(item):
                    chosen.append(item)
                    goal, left = goal - 1, left - 1
    for category, sides_of in pools.items():
        for pool in sides_of.values():
            pool.sort(key=lambda item: _order(seed, f'{category}|{item.reading}'), reverse=True)
    for category, share in SHARES.items():
        if category != 'typo':
            fill(category, max(1, whole * share // 100) if whole >= len(SHARES) else 0)
    right = set(readings)
    origins = [item for item in chosen if item.category in ('general', 'loanword', 'technical', 'compound', 'sentence', 'name', 'conversation')]
    # What is a word of its own is no mistake.
    slips = sorted((slip for item in origins for slip in itertools.islice(sorted(_mistakes(item), key=lambda slip: _order(seed, slip.reading)), 3) if slip.reading not in right),
                           key=lambda item: _order(seed, f'typo|{item.reading}'), reverse=True)
    for slip in slips:
        slip.split = splits.of(slip.roots) or ''
        pools['typo'][slip.split].append(slip)
    fill('typo', whole * SHARES['typo'] // 100)
    for category in ('sentence', 'compound', 'number', 'typo', 'fixture', 'general', 'name', 'loanword', 'technical', 'homophone', 'conversation', 'latin', 'symbol'):
        fill(category, whole - len(chosen))
    if prefixes:
        pool = [Input(reading, (), item.category, item.roots, item.source, keys=keys, unfinished=unfinished, prefix_of=item.id, split=item.split, family=item.family)
                for item in chosen if item.pieces and item.category != 'typo' for reading, keys, unfinished in beginnings(item.pieces)]
        pool.sort(key=lambda item: _order(seed, f'prefix|{item.reading}|{item.unfinished}|{item.prefix_of}'), reverse=True)
        while pool and len(chosen) < count:
            item = pool.pop()
            if take(item):
                chosen.append(item)
    if len(chosen) < count:
        raise RefusedData(f'only {len(chosen)} different inputs can be made of this vocabulary, not {count}')
    records = [item.record(seed) for item in chosen]
    if found := leaks(records):
        raise RefusedData(f'the splits are not independent: {found[0]}')
    counts = lambda key: dict(sorted(Counter(str(key(record)) for record in records).items()))
    manifest = {'generator': VERSION, 'seed': seed, 'count': count, 'include_prefixes': prefixes, 'vocabulary_sha256': digest(data), 'fixtures_sha256': {name: digest(value) for name, value in files.items()},
                'license': 'MIT', 'origin': 'Written for this project; no input of users, no output of other input methods, no outside corpus',
                'categories': counts(lambda record: record['category']), 'splits': counts(lambda record: record['split']), 'prefixes': sum(record['prefix_of'] is not None for record in records),
                'unfinished': sum(bool(record['unfinished']) for record in records), 'without_answer': sum(not record['accepted'] for record in records), 'held_back_answers': held,
                'dropped': dict(sorted(dropped.items())), 'inputs_sha256': digest(encode(records))}
    return records, manifest


def _side(reading: str) -> str:
    # Fewer than are wanted for training, as what the fixtures touch is added there.
    share = int.from_bytes(hashlib.sha256(f'split|{skeleton(reading)}'.encode()).digest()[:4], 'big') % 100
    return 'train' if share < 30 else 'development' if share < 65 else 'holdout'


def encode(records: list[dict[str, object]]) -> bytes:
    return ''.join(canonical(record) + '\n' for record in records).encode()


def leaks(records: list[dict[str, object]]) -> list[str]:
    """Looks at the finished set alone, without knowing how it was made."""
    found = []
    sides: dict[tuple[str, str], str] = {}
    by_id = {record['id']: record for record in records}
    if len(by_id) != len(records):
        found.append('an id is there twice')
    roots: dict[str, set[str]] = defaultdict(set)
    for record in records:
        marks = [('reading', skeleton(record['reading'])), ('family', record['family']), *(('word', root) for root in record['roots']), *(('spelling', surface) for surface in record['accepted'])]
        for mark in marks:
            if sides.setdefault(mark, record['split']) != record['split']:
                found.append(f'{mark[0]} {mark[1]} is in {sides[mark]} and {record["split"]}')
        for root in record['roots']:
            roots[record['split']].add(skeleton(root.split('/')[1]))
        parent = record['prefix_of']
        if parent is not None and (parent not in by_id or by_id[parent]['split'] != record['split']):
            found.append(f'{record["id"]}: is not beside what it is the beginning of')
    for side, bones in roots.items():
        long = [bone for bone in bones if len(bone) >= 3]
        for record in records:
            if record['split'] != side and (bone := next((bone for bone in long if bone in skeleton(record['reading'])), None)):
                found.append(f'{record["id"]}: {record["split"]}, but contains {bone} of {side}')
    return found
