"""The other right ways of writing a sentence, for training: わかりません for 分かりません.
Each is a row of Data/orthographic-variants.tsv, a proposal until a person approves it.
Sentences are measured, and the sets made, by ime-quality-rs."""
from __future__ import annotations

from collections.abc import Iterable
import csv
import json
from pathlib import Path
import re
import unicodedata

from .errors import RefusedData
from .paths import ROOT

VARIANTS = ROOT / 'Data/orthographic-variants.tsv'
COLUMNS = ('id', 'written', 'variant', 'guard', 'basis', 'status')
GUARDS = ('any', 'not-after-kanji')
STATUSES = ('proposed', 'approved', 'rejected')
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


def read_set(path: Path) -> list[tuple[str, str]]:
    """Each reading with its spelling, from pairs or from rows that say more."""
    try:
        rows = [(row['reading'], row['surface']) if isinstance(row, dict) else tuple(map(str, row)) for row in json.loads(path.read_text(encoding='utf-8'))]
        if any(len(row) != 2 or not all(isinstance(part, str) for part in row) for row in rows):
            raise ValueError('not a reading and a spelling')
    except (OSError, ValueError, TypeError, KeyError) as error:
        raise RefusedData(f'{path}: not a list of [reading, sentence], or of reading, surface, family and category') from error
    if not rows:
        raise RefusedData(f'{path}: empty')
    return rows
