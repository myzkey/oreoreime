"""How many of the shown candidates are wrong, estimated from a random sample
that a person judged.

The labels that judge a measurement are the same as the exclusions of the
app, so what the app shows is never wrong by them. Here a person judges
candidates drawn at random from those not known yet, and the share of wrong
ones among them stands for all that are not known. These judgements are for
measuring only: they are kept in a file of their own under build/quality, and
nothing that makes the exclusions of the app reads it."""
from __future__ import annotations

import csv
import math
from pathlib import Path
import random

from .errors import RefusedData
from .evaluate import PAGE, SEEN_BY_PEOPLE, Judge, _shown, _surface

COLUMNS = ('reading', 'surface', 'label', 'note')
LABELS = ('valid', 'invalid', 'unsure')


def slots(value: dict[str, object], mode: str, judge: Judge | None = None) -> list[dict[str, object]]:
    """Each place of the first PAGE shown, with what the labels say of it."""
    if mode not in SEEN_BY_PEOPLE:
        raise RefusedData(f'{mode}: not shown to people; one of {", ".join(SEEN_BY_PEOPLE)}')
    judge = judge or Judge(value['labels'])
    found = []
    for item in value['inputs']:
        asked, seen = _shown(item, mode)
        for rank, word in enumerate((seen or [])[:PAGE] if asked else [], 1):
            reading, surface = item['words'][word] if isinstance(item['words'][word], list) else (item['reading'], _surface(item['words'][word]))
            found.append({'input': item['id'], 'reading': reading, 'surface': surface, 'rank': rank, 'known': judge(item, item['words'][word])})
    return found


def draw(value: dict[str, object], mode: str, count: int, seed: int) -> list[dict[str, str]]:
    """Candidates to judge: places not known yet, each as likely as another, so
    that a word shown often is drawn more often. Each candidate once."""
    unknown = [slot for slot in slots(value, mode) if slot['known'] is None]
    random.Random(seed).shuffle(unknown)
    chosen, seen = [], set()
    for slot in unknown:
        key = (slot['reading'], slot['surface'])
        if key not in seen and len(chosen) < count:
            seen.add(key)
            chosen.append({'reading': key[0], 'surface': key[1], 'label': '', 'note': ''})
    return chosen


def write(rows: list[dict[str, str]], path: Path) -> None:
    with path.open('x', newline='', encoding='utf-8') as stream:
        writer = csv.DictWriter(stream, COLUMNS, delimiter='\t', lineterminator='\n')
        writer.writeheader()
        writer.writerows(rows)


def read(path: Path) -> dict[tuple[str, str], str]:
    """What was judged; a row left empty was not judged."""
    with path.open(newline='', encoding='utf-8') as stream:
        reader = csv.DictReader(stream, delimiter='\t')
        if tuple(reader.fieldnames or ()) != COLUMNS:
            raise RefusedData(f'{path}: the columns are not {", ".join(COLUMNS)}')
        judged = {}
        for number, row in enumerate(reader, 2):
            label = (row['label'] or '').strip()
            if label and label not in LABELS:
                raise RefusedData(f'{path}:{number}: label must be empty or one of {", ".join(LABELS)}')
            if label:
                judged[(row['reading'], row['surface'])] = label
    return judged


def interval(part: int, whole: int, z: float = 1.96) -> tuple[float, float] | None:
    """Wilson's 95% interval of a share."""
    if not whole:
        return None
    share = part / whole
    middle, spread = share + z * z / (2 * whole), z * math.sqrt(share * (1 - share) / whole + z * z / (4 * whole * whole))
    return (max(0.0, (middle - spread) / (1 + z * z / whole)), min(1.0, (middle + spread) / (1 + z * z / whole)))


def estimate(value: dict[str, object], mode: str, judged: dict[tuple[str, str], str]) -> dict[str, object]:
    """Wrong places among the first PAGE shown: those the labels know, and for
    the rest the share found in the sample. Unsure ones are left out of the
    share and said apart."""
    places = slots(value, mode)
    known_wrong = sum(slot['known'] == 'wrong' for slot in places)
    unknown = [slot for slot in places if slot['known'] is None]
    labels = [judged[(slot['reading'], slot['surface'])] for slot in unknown if (slot['reading'], slot['surface']) in judged]
    # Counted by place, as the sample was drawn.
    wrong, right, unsure = labels.count('invalid'), labels.count('valid'), labels.count('unsure')
    share = wrong / (wrong + right) if wrong + right else None
    bounds = interval(wrong, wrong + right)
    total = len(places)
    estimated = lambda part: None if part is None or not total else (known_wrong + part * len(unknown)) / total
    return {'mode': mode, 'places': total, 'knownWrong': known_wrong, 'unknown': len(unknown),
            'sample': {'places': len(labels), 'invalid': wrong, 'valid': right, 'unsure': unsure, 'candidates': len(judged)},
            'invalidShareOfUnknown': share, 'interval': bounds,
            'invalid@8': {'estimate': estimated(share), 'low': estimated(bounds and bounds[0]), 'high': estimated(bounds and bounds[1])}}


def describe(found: dict[str, object]) -> str:
    sample = found['sample']
    lines = [f'{found["mode"]}: {found["places"]} places in the first {PAGE}; {found["knownWrong"]} known to be wrong, {found["unknown"]} not known',
             f'sample: {sample["candidates"]} candidates judged, at {sample["places"]} places: {sample["invalid"]} invalid, {sample["valid"]} valid, {sample["unsure"]} unsure']
    rate = found['invalid@8']
    if rate['estimate'] is None:
        lines.append('invalid@8: not known; judge some of the sample first')
    else:
        lines.append(f'invalid@8 estimated {rate["estimate"]:.1%} (95%: {rate["low"]:.1%} to {rate["high"]:.1%})')
    return '\n'.join(lines)
