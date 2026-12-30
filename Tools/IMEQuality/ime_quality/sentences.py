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
            bare = re.sub('[。、！？!?「」 ]', '', unicodedata.normalize('NFKC', text))
            words = tagger(bare)
            reading = ''.join(w.feature[20] if len(w.feature) > 20 and w.feature[20] not in ('*', '') else 'X' for w in words)
            reading = ''.join(chr(ord(c) - 96) if 'ァ' <= c <= 'ヶ' else c for c in reading)
            if SHORTEST <= len(reading) <= LONGEST and re.fullmatch('[ぁ-ゖー]+', reading) and _KANJI.search(bare):
                held[reading] = bare
    keys = sorted(held)
    random.Random(1).shuffle(keys)
    output.mkdir(parents=True, exist_ok=True)
    parts = {'development': keys[:DEVELOPMENT], 'holdout': keys[DEVELOPMENT:]}
    for name, part in parts.items():
        (output / f'{name}.json').write_text(json.dumps([[key, held[key]] for key in part], ensure_ascii=False) + '\n')
    return {name: len(part) for name, part in parts.items()}


def read_set(path: Path) -> list[tuple[str, str]]:
    try:
        value = json.loads(path.read_text(encoding='utf-8'))
        items = [(str(reading), str(surface)) for reading, surface in value]
    except (OSError, ValueError, TypeError) as error:
        raise RefusedData(f'{path}: not a list of [reading, sentence]') from error
    if not items:
        raise RefusedData(f'{path}: empty')
    return items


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
