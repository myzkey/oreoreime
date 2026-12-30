"""Brings in what the repository holds already, without judging it again."""
from __future__ import annotations

import csv
import io
import json
from pathlib import Path

from .errors import RefusedData
from .model import MAX_RECORDS, choice, digest, text
from .paths import ROOT, read_limited, readable
from .store import Store

KINDS = ('exclusions', 'positive', 'variants')
REPOSITORY = (('exclusions', 'Data/default-candidate-exclusions.tsv'),
              ('positive', 'Tests/Fixtures/suggestion-positive-v1.json'),
              ('variants', 'Tests/Fixtures/suggestion-accepted-variants-v1.json'))
_COLUMNS = ['id', 'reading', 'surface', 'match', 'reason', 'source']
#: Set aside until someone decides; neither right nor wrong.
_HELD = 'deferred-do-not-delete'


def _unique(pairs: list[tuple[str, object]]) -> dict[str, object]:
    if len({name for name, _ in pairs}) != len(pairs):
        raise RefusedData('a field is given twice')
    return dict(pairs)


def _decoded(data: bytes) -> str:
    try:
        return data.decode('utf-8')
    except UnicodeDecodeError as error:
        raise RefusedData('not UTF-8') from error


def _exclusions(data: bytes) -> list[dict[str, object]]:
    try:
        rows = list(csv.reader(io.StringIO(_decoded(data), newline=''), delimiter='\t', strict=True))
    except csv.Error as error:
        raise RefusedData(f'not a table: {error}') from error
    if not rows or rows[0] != _COLUMNS:
        raise RefusedData(f'the columns are not {", ".join(_COLUMNS)}')
    result = []
    for line, row in enumerate(rows[1:], 2):
        if len(row) != len(_COLUMNS):
            raise RefusedData(f'line {line}: {len(row)} columns')
        item = {name: text(value, f'line {line}, {name}') for name, value in zip(_COLUMNS, row)}
        choice(item['match'], f'line {line}, match', ('exact', 'contains'))
        result.append({'record': item['id'], 'item': 0, 'kind': 'excluded', 'category': 'default-exclusion', 'reading': item['reading'],
                       'surface': item['surface'], 'match': item['match'], 'original': '\t'.join(row)})
    return result


def _accepted(data: bytes, variants: bool) -> list[dict[str, object]]:
    try:
        items = json.loads(_decoded(data), object_pairs_hook=_unique)
    except (ValueError, RecursionError) as error:
        raise RefusedData('not JSON') from error
    if not isinstance(items, list):
        raise RefusedData('not a list')
    result = []
    for position, item in enumerate(items, 1):
        if not isinstance(item, dict) or set(item) != {'id', 'category', 'reading', 'accepted'} or not isinstance(item['accepted'], list) or not item['accepted']:
            raise RefusedData(f'entry {position}: needs id, category, reading and accepted, and nothing else')
        kind = 'accepted' if not variants else 'held' if item['category'] == _HELD else 'variant'
        result += [{'record': item['id'], 'item': index, 'kind': kind, 'category': item['category'], 'reading': item['reading'], 'surface': surface,
                    'original': json.dumps(item, ensure_ascii=False)} for index, surface in enumerate(item['accepted'])]
    return result


def import_file(store: Store, kind: str, path: Path, *, license: str | None = None, origin: str | None = None) -> dict[str, object]:
    """One file in one transaction; the same file again adds nothing."""
    choice(kind, 'kind', KINDS)
    path = readable(path)
    own = path.is_relative_to(ROOT) and not path.is_relative_to(ROOT / 'build')
    if not own and not (license and origin):
        raise RefusedData(f'{path}: files from elsewhere need --license and --origin')
    name = path.relative_to(ROOT).as_posix() if own else path.name
    data = read_limited(path)
    try:
        rows = _exclusions(data) if kind == 'exclusions' else _accepted(data, kind == 'variants')
        if len(rows) > MAX_RECORDS:
            raise RefusedData(f'more than {MAX_RECORDS} records')
        seen: set[tuple[object, object]] = set()
        for row in rows:
            if (row['record'], row['item']) in seen:
                raise RefusedData(f'{row["record"]}: is there twice')
            seen.add((row['record'], row['item']))
        with store.transaction():
            source, added = store.add_source(name, digest(data), kind='repository' if own else 'licensed', license=license or 'MIT',
                                             origin=origin or name, publishable=own)
            if added:
                for row in rows:
                    store.add_record(source, **row)
    except RefusedData as error:
        raise RefusedData(f'{name}: {error}') from error
    return {'name': name, 'records': len(rows), 'added': len(rows) if added else 0}


def import_repository(store: Store) -> list[dict[str, object]]:
    with store.transaction():
        return [import_file(store, kind, ROOT / name) for kind, name in REPOSITORY]
