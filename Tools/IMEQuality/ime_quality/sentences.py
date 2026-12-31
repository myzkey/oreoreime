"""Conversion of whole everyday sentences, measured with the sentences that the
models never saw: one in twenty of Tatoeba (Packages/CorpusIME/Python/add_sentences.py).

A sentence may be written in more than one right way: わかりません for 分かりません.
Only the exact spelling of Tatoeba counts as right, unless a way of writing it
otherwise is in Data/orthographic-variants.tsv. Each of those is a proposal
until a person approves it, and what was proposed but not approved is counted
apart, so that it is never taken for a result. Keeps nothing but the report."""
from __future__ import annotations

from collections import Counter
from collections.abc import Iterable, Sequence
import csv
import json
from pathlib import Path
import random
import re
import unicodedata
import zlib

from .errors import RefusedData
from .paths import ROOT

VARIANTS = ROOT / 'Data/orthographic-variants.tsv'
COLUMNS = ('id', 'written', 'variant', 'guard', 'basis', 'status')
GUARDS = ('any', 'not-after-kanji')
STATUSES = ('proposed', 'approved', 'rejected')
#: The first part of the left-out sentences was looked at to find what to improve; the rest was not.
DEVELOPMENT = 1500
SHORTEST, LONGEST = 4, 16
#: The fresh hold-out set: readings the two sets above leave out, long ones up to this.
FRESH_LONGEST = 24
#: The longest reading the engine takes (worker.py).
READING_LIMIT = 256
FRESH_FORMAT = 'oreoreime-fresh-holdout-1'
_LIMIT = 512
_KANJI = re.compile('[\u3400-\u9fff\uf900-\ufaff々]')


def variants(path: Path = VARIANTS) -> list[dict[str, str]]:
    """The table, checked: each row once, every field known."""
    with path.open(newline='', encoding='utf-8') as stream:
        reader = csv.DictReader(stream, delimiter='\t')
        if tuple(reader.fieldnames or ()) != COLUMNS:
            raise RefusedData(f'{path}: the columns are not {", ".join(COLUMNS)}')
        rows, seen = list(reader), set()
    for number, row in enumerate(rows, 2):
        where = f'{path}:{number}'
        if any(not row[name] or row[name] != row[name].strip() for name in COLUMNS):
            raise RefusedData(f'{where}: an empty field, or spaces around one')
        if row['guard'] not in GUARDS or row['status'] not in STATUSES:
            raise RefusedData(f'{where}: guard must be one of {GUARDS}, status one of {STATUSES}')
        if row['written'] == row['variant'] or unicodedata.normalize('NFC', row['written']) != row['written'] or unicodedata.normalize('NFC', row['variant']) != row['variant']:
            raise RefusedData(f'{where}: the two ways of writing must differ and be in NFC')
        pair = (row['written'], row['variant'])
        if row['id'] in seen or pair in seen:
            raise RefusedData(f'{where}: {row["id"]} or the same pair is there twice')
        seen |= {row['id'], pair}
    return rows


def _places(text: str, part: str, guard: str) -> list[int]:
    found, start = [], text.find(part)
    while start >= 0:
        if guard == 'any' or start == 0 or not _KANJI.match(text[start - 1]):
            found.append(start)
        start = text.find(part, start + 1)
    return found


def spellings(text: str, rows: Iterable[dict[str, str]]) -> set[str]:
    """The ways of writing text that the rows allow, text itself included. Each
    row works both ways; the guard is for where the written side stands."""
    pairs = [(row['written'], row['variant'], row['guard']) for row in rows]
    done, todo = {text}, [text]
    while todo and len(done) < _LIMIT:
        current = todo.pop()
        for written, variant, guard in pairs:
            for old, new, rule in ((written, variant, guard), (variant, written, 'any')):
                for start in _places(current, old, rule):
                    made = current[:start] + new + current[start + len(old):]
                    if made not in done and len(done) < _LIMIT:
                        done.add(made)
                        todo.append(made)
    return done


def is_left_out(text: str) -> bool:
    """As add_sentences.py decides it: the models never saw these sentences."""
    bare = re.sub('[。、！？!?「」 ]', '', unicodedata.normalize('NFKC', text))
    return zlib.crc32(bare.encode()) % 20 == 0


def _bare(text: str) -> str:
    return re.sub('[。、！？!?「」 ]', '', unicodedata.normalize('NFKC', text))


def _reading(tagger, bare: str) -> str:
    words = tagger(bare)
    reading = ''.join(w.feature[20] if len(w.feature) > 20 and w.feature[20] not in ('*', '') else 'X' for w in words)
    return ''.join(chr(ord(c) - 96) if 'ァ' <= c <= 'ヶ' else c for c in reading)


def make_sets(archive: Path, output: Path, tagger) -> dict[str, int]:
    """Readings of the left-out sentences from the dictionary the app writes
    with, cut in two: the development part, which was already looked at, and a
    hold-out part kept for deciding whether a change is taken."""
    import bz2
    held = {}
    with bz2.open(archive, 'rt', encoding='utf-8') as stream:
        for line in stream:
            text = line.split('\t')[2]
            if not is_left_out(text):
                continue
            bare = _bare(text)
            reading = _reading(tagger, bare)
            if SHORTEST <= len(reading) <= LONGEST and re.fullmatch('[ぁ-ゖー]+', reading) and _KANJI.search(bare):
                held[reading] = bare
    keys = sorted(held)
    random.Random(1).shuffle(keys)
    output.mkdir(parents=True, exist_ok=True)
    parts = {'development': keys[:DEVELOPMENT], 'holdout': keys[DEVELOPMENT:]}
    for name, part in parts.items():
        (output / f'{name}.json').write_text(json.dumps([[key, held[key]] for key in part], ensure_ascii=False) + '\n')
    return {name: len(part) for name, part in parts.items()}


def _digest(path: Path) -> str:
    import hashlib
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def make_fresh_set(archive: Path, output: Path, tagger, used: Sequence[Path], count: int, seed: int, *, name: str = 'fresh-holdout',
                   longest: int = FRESH_LONGEST) -> dict[str, object]:
    """A hold-out set that nothing has seen yet: left-out sentences (the models
    never saw them) whose readings make_sets does not take, shorter than
    SHORTEST or from LONGEST + 1 to `longest` kana. Every set in `used`
    (the development and hold-out sets, training sets of tables) is read, and
    no reading, sentence or Tatoeba number of them may be in the new one:
    otherwise nothing is written. The short ones are all kept; `count` of the
    long ones are drawn with `seed`. A manifest beside it tells where every
    sentence comes from. Once a fresh set has been used for a decision, give
    it to `used` and make the next one under another `name`."""
    if not re.fullmatch('[a-z0-9-]{1,40}', name) or 'holdout' not in name:
        raise RefusedData(f'{name}: a fresh set is named in a-z, 0-9 and -, with holdout in it, so that nothing fits on it')
    if not LONGEST < longest <= READING_LIMIT:
        raise RefusedData(f'the longest reading must be from {LONGEST + 1} to {READING_LIMIT} kana')
    import bz2
    seen_readings, seen_sentences = set(), set()
    for path in used:
        for reading, sentence in read_set(path):
            seen_readings.add(reading)
            seen_sentences.add(_bare(sentence))
    held: dict[str, tuple[str, str]] = {}
    with bz2.open(archive, 'rt', encoding='utf-8') as stream:
        for line in stream:
            number, _, text = line.split('\t')[:3]
            if not is_left_out(text):
                continue
            bare = _bare(text)
            reading = _reading(tagger, bare)
            size = len(reading)
            if (size < SHORTEST or LONGEST < size <= longest) and re.fullmatch('[ぁ-ゖー]+', reading) and _KANJI.search(bare):
                held[reading] = (bare, number)
    # Only readings no set has; a sentence seen with another reading is left out too.
    fresh = {r: v for r, v in held.items() if r not in seen_readings and v[0] not in seen_sentences}
    short = sorted(r for r in fresh if len(r) < SHORTEST)
    long = sorted(r for r in fresh if len(r) > LONGEST)
    random.Random(seed).shuffle(long)
    keys = short + long[:count]
    items = [[key, fresh[key][0]] for key in keys]
    overlap = [key for key in keys if key in seen_readings or fresh[key][0] in seen_sentences]
    if overlap or len({fresh[key][1] for key in keys}) != len(keys):
        raise RefusedData(f'the fresh set shares {len(overlap)} readings or sentences with a used set')
    output.mkdir(parents=True, exist_ok=True)
    path = output / f'{name}.json'
    if path.exists():
        raise RefusedData(f'{path}: already there; a fresh set is made once')
    path.write_text(json.dumps(items, ensure_ascii=False) + '\n')
    lengths: Counter = Counter(len(key) for key in keys)
    manifest = {
        'format': FRESH_FORMAT,
        'description': 'Tatoeba sentences left out of the models whose readings the development and hold-out sets do not take; '
                       'kept for deciding once whether a change is taken.',
        'source': {'name': 'Tatoeba', 'license': 'CC BY 2.0 FR', 'url': 'https://tatoeba.org/', 'archive': archive.name,
                   'archive_sha256': _digest(archive)},
        'rule': {'left_out': 'zlib.crc32(bare sentence) % 20 == 0 (add_sentences.py)', 'shortest_kept': SHORTEST, 'longest_kept': LONGEST,
                 'fresh_longest': longest, 'kanji': True, 'reading': 'UniDic in build/data/engine/orthography, as make_sets'},
        'seed': seed, 'count': count,
        'excluded': [{'file': p.name, 'sha256': _digest(p)} for p in used],
        'candidates': {'short': len(short), 'long': len(long)},
        'sentences': len(items), 'lengths': dict(sorted(lengths.items())),
        'overlap': {'readings': 0, 'sentences': 0},
        'tatoeba_ids': [int(fresh[key][1]) for key in keys],
        'sha256': _digest(path),
    }
    (output / f'{name}.manifest.json').write_text(json.dumps(manifest, ensure_ascii=False, indent=1) + '\n')
    return {'sentences': len(items), 'short': len(short), 'long': min(count, len(long)), 'sha256': manifest['sha256'], 'file': str(path)}


def read_items(path: Path) -> list[dict[str, str | None]]:
    """Each reading with its spelling and, where the set says so, the family
    (words, template or conversation) it goes with and its category. The sets
    of Tatoeba are [reading, sentence] and say neither."""
    try:
        items = []
        for row in json.loads(path.read_text(encoding='utf-8')):
            if isinstance(row, dict):
                item = {'reading': row['reading'], 'surface': row['surface'], 'family': row.get('family'), 'category': row.get('category')}
                if not all(isinstance(item[name], str) and item[name] for name in ('reading', 'surface')) or not all(item[name] is None or isinstance(item[name], str) for name in item):
                    raise ValueError('a field that is no text')
            else:
                reading, surface = row
                item = {'reading': str(reading), 'surface': str(surface), 'family': None, 'category': None}
            items.append(item)
    except (OSError, ValueError, TypeError, KeyError) as error:
        raise RefusedData(f'{path}: not a list of [reading, sentence], or of reading, surface, family and category') from error
    if not items:
        raise RefusedData(f'{path}: empty')
    return items


def read_set(path: Path) -> list[tuple[str, str]]:
    return [(item['reading'], item['surface']) for item in read_items(path)]


def score(items: Sequence[tuple[str, str]], shown: Sequence[Sequence[str] | None], rows: Sequence[dict[str, str]]) -> dict[str, object]:
    """Top1 and Recall@8/@100 three ways: the exact spelling, approved variants
    also, and (for reference only) proposed ones also. A sentence that could not
    be asked counts as wrong and is reported."""
    ways = {'exact': [], 'approved': [row for row in rows if row['status'] == 'approved'],
            'proposed': [row for row in rows if row['status'] in ('approved', 'proposed')]}
    count, misses, used = Counter(), [], Counter()
    for (reading, surface), candidates in zip(items, shown, strict=True):
        if candidates is None:
            count['failed'] += 1
        for way, allowed in ways.items():
            right = spellings(surface, allowed)
            rank = next((i for i, c in enumerate(candidates or (), 1) if c in right), None)
            count[f'{way}:1'] += rank == 1
            count[f'{way}:8'] += rank is not None and rank <= 8
            count[f'{way}:100'] += rank is not None
            if way == 'proposed' and rank == 1 and candidates and candidates[0] != surface:
                for row in allowed:
                    if candidates[0] in spellings(surface, [row]):
                        used[row['id']] += 1
            if way == 'approved' and rank != 1:
                misses.append({'reading': reading, 'wanted': surface, 'first': (candidates or [None])[0], 'rank': rank})
    total = len(items)
    rate = lambda part: {'count': part, 'total': total, 'rate': round(part / total, 4)}
    return {'sentences': total, 'failed': count['failed'],
            'variants': {status: sum(row['status'] == status for row in rows) for status in STATUSES},
            **{way: {'top1': rate(count[f'{way}:1']), 'recall@8': rate(count[f'{way}:8']), 'recall@100': rate(count[f'{way}:100'])} for way in ways},
            'proposedRowsThatChangedTop1': dict(used.most_common()), 'misses': misses}


def measure(path: Path, variant_file: Path = VARIANTS, probe_factory=None) -> dict[str, object]:
    """What conversion shows first for each sentence, typed at once."""
    from .probe import Probe
    items, rows = read_set(path), variants(variant_file)
    shown: list[list[str] | None] = []
    probe = (probe_factory or Probe)()
    try:
        for number, (reading, _) in enumerate(items):
            answer = probe.ask(f's{number}', reading=reading, modes=['conversion'])
            lists = [o['candidates'] for o in answer.get('observations', []) if o.get('stage') == 'presented' and not o.get('error')]
            shown.append([c['surface'] for c in lists[0]] if lists else None)
    finally:
        probe.close()
    return {'set': path.name, **score(items, shown, rows)}


def describe(result: dict[str, object], show: int = 20) -> str:
    lines = [f'{result["sentences"]} sentences of {result.get("set", "?")}; {result["failed"]} could not be asked',
             'variants: ' + ', '.join(f'{n} {s}' for s, n in result['variants'].items())]
    for way, label in (('exact', 'exact spelling'), ('approved', 'with approved variants'), ('proposed', 'with proposed variants too (not a result)')):
        part = result[way]
        lines.append(f'{label:44} top1 {part["top1"]["count"]:5}  recall@8 {part["recall@8"]["count"]:5}  recall@100 {part["recall@100"]["count"]:5}')
    if result['proposedRowsThatChangedTop1']:
        lines.append('proposed rows that would change top1: ' + ', '.join(f'{k} {v}' for k, v in result['proposedRowsThatChangedTop1'].items()))
    for miss in result['misses'][:show]:
        lines.append(f'  {miss["reading"]}  wanted {miss["wanted"]}  first {miss["first"]}  rank {miss["rank"]}')
    return '\n'.join(lines)
