"""A check for every change, where there is no engine: answers that the engine
once gave go through the parts of the app, and nothing may get worse."""
from __future__ import annotations

from collections import defaultdict
from collections.abc import Callable
import json
import os
from pathlib import Path

from . import evaluate
from .collect import Options, collect
from .errors import RefusedData, UnsafePath
from .fingerprints import _file
from .importers import import_repository
from .model import FINGERPRINTS, canonical, digest
from .paths import ROOT, read_limited
from .probe import Probe
from .store import Store

FOLDER = ROOT / 'Tests/Fixtures/quality-gate'
#: The app starts with 30 candidates, and asks for more when few of them can be used.
KEPT, INPUTS = 60, 200
OPTIONS = Options(limit=KEPT, modes=('suggestion', 'conversion'), retries=0, timeout=30)


def _answers() -> Path:
    return FOLDER / 'engine.jsonl'


def _expected() -> Path:
    return FOLDER / 'expected.json'


def _choose(value: dict[str, object], whole: set[str]) -> list[dict[str, object]]:
    """First what exclusions are about, then something of every category. Nothing
    that is held out: these answers are there for everybody to see. `whole` are the
    inputs without letters left over, which would be converted by another reading."""
    judge = evaluate.Judge(value['labels'])
    groups: dict[object, list[dict[str, object]]] = defaultdict(list)
    for item in sorted(value['inputs'], key=lambda item: digest(item['id'])):
        seen = item['lists'].get('diagnostic/ranked')
        if item['split'] == 'holdout' or item['id'] not in whole or not seen:
            continue
        candidates = [item['words'][word] for word in seen[:KEPT]]
        chosen = {'id': item['id'], 'reading': item['reading'], 'candidates': candidates}
        groups['wrong' if any(judge(item, word) == 'wrong' for word in candidates) else item['category']].append(chosen)
    result, groups_left = groups.pop('wrong', [])[:INPUTS // 2], [groups[name] for name in sorted(groups, key=str)]
    while len(result) < INPUTS and any(groups_left):
        result += [group.pop(0) for group in groups_left if group][:INPUTS - len(result)]
    return result


def _read(path: Path) -> tuple[dict[str, object], dict[str, list[str]]]:
    try:
        about, *lines = map(json.loads, read_limited(path).decode().splitlines())
        found = {line['id']: line['candidates'] for line in lines}
        if about['version'] != evaluate.VERSION or not found or len(found) != len(lines) or not all(found.values()):
            raise ValueError
    except (ValueError, KeyError, TypeError, RecursionError) as error:
        raise RefusedData(f'{path.name}: damaged') from error
    return about, found


def replay(probe: Callable[[], Probe] | None = None) -> dict[str, object]:
    """What the app makes of the recorded answers now."""
    about, found = _read(_answers())
    records, _ = evaluate.dataset(about['dataset'])
    records = [record for record in records if record['id'] in found]
    if len(records) != len(found) or any(record['split'] == 'holdout' for record in records):
        raise RefusedData(f'{_answers().name}: not from {about["dataset"]}, or held out')
    fields = ('id', 'reading', 'category', 'family', 'mode', 'typed_keys', 'seed', 'unfinished', 'prefix_of', 'split', 'roots')
    prints = {**{name: 'recorded' for name in FINGERPRINTS}, 'engine': _file(_answers())}
    with Store.in_memory() as store:
        import_repository(store)
        source, _ = store.add_source('gate', prints['engine'], kind='synthetic', license='MIT', origin='benchmark', publishable=True)
        # What it is the beginning of may not be among them.
        store.add_inputs(source, ({**{name: record[name] for name in fields}, 'prefix_of': None} for record in records))
        store.start_run('gate', prints, manifest=store.add_manifest('run', {'inputs': len(records), 'options': OPTIONS.shaping}))
        collect(store, 'gate', records, OPTIONS, probe or (lambda: Probe(timeout=OPTIONS.timeout, recorded=_answers())))
        value = evaluate.measure(store, 'gate', about['dataset'], set(found))
    # The same each time, for whoever reads the difference.
    value['run'] |= {'created': ''}
    value.pop('id')
    return {**value, 'id': digest(value)}


def _together(old: dict[str, object], new: dict[str, object]) -> dict[str, object]:
    """A candidate known to be wrong stays so when its exclusion is deleted, and a
    right one when its entry is. Where both are said, it is not taken away."""
    pairs = lambda name: {tuple(row) for labels in (old, new) for row in labels[name]}
    right = pairs('right')
    wrong, contains = pairs('wrong') - right, pairs('contains')
    other = {row for row in pairs('other') if row[:2] not in right | wrong}
    return {name: [list(row) for row in sorted(rows)] for name, rows in (('right', right), ('wrong', wrong), ('contains', contains), ('other', other))}


def judge(old: dict[str, object], new: dict[str, object]) -> dict[str, object]:
    """Stricter than comparing two runs: nothing here happens by chance."""
    result = evaluate.compare(old, new, _together(old['labels'], new['labels']))
    reasons = result['regressions']
    for name, words in (('right', 'accepted'), ('wrong', 'excluded'), ('contains', 'excluded')):
        gone = [row for row in old['labels'][name] if row not in new['labels'][name]]
        # What was excluded may turn out to be right, and then says so.
        gone = [row for row in gone if name == 'right' or row not in new['labels']['right']]
        if gone:
            reasons.append(f'{len(gone)} candidates are no longer {words}: ' + ', '.join(f'{row[0]} → {row[1]}' for row in gone[:5]))
    for mode in OPTIONS.modes:
        one, other = (result[side]['metrics']['open']['places'][f'{mode}/{evaluate.SHOWN}']['all'] for side in ('baseline', 'measured'))
        for name, better in (('recall@8', 1), ('recall@100', 1), ('empty', -1), ('short', -1), ('false_rejection', -1)):
            before, after = one.get(name, {'part': 0})['part'], other.get(name, {'part': 0})['part']
            if (after - before) * better < 0:
                reasons.append(f'{mode}: {name} is {after} instead of {before}')
    result['passed'] = not reasons
    return result


def check(probe: Callable[[], Probe] | None = None) -> tuple[dict[str, object], dict[str, object]]:
    old, new = evaluate.load(_expected()), replay(probe)
    if any(item['failed'] for item in new['inputs']):
        raise RefusedData('the app gave no answer for some inputs, so nothing was checked')
    return new, judge(old, new)


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    beside = path.with_name(path.name + '.new')
    beside.write_text(text, encoding='utf-8')
    os.replace(beside, path)


def _lines(value: dict[str, object]) -> str:
    """One line for each input and each label, so that a difference can be read."""
    def block(item: object, depth: int) -> str:
        if isinstance(item, list) and item:
            return '[\n' + ',\n'.join(map(canonical, item)) + '\n]'
        if isinstance(item, dict) and item and depth:
            return '{\n' + ',\n'.join(f'{canonical(name)}: {block(part, depth - 1)}' for name, part in sorted(item.items())) + '\n}'
        return canonical(item)
    return block(value, 2) + '\n'


def record(store: Store, run: str, name: str, probe: Callable[[], Probe] | None = None) -> dict[str, object]:
    """By hand only. What is written is reviewed like any other change."""
    if os.environ.get('CI'):
        raise UnsafePath('CI does not record what it checks against')
    value = evaluate.measure(store, run, name)
    if value['run']['status'] != 'finished' or any(item['failed'] for item in value['inputs']):
        raise RefusedData(f'{run}: failed or was stopped')
    chosen = _choose(value, {item['id'] for item in evaluate.dataset(name)[0] if not item['unfinished']})
    if not chosen:
        raise RefusedData(f'{run}: has no answers of the engine alone; collect with all modes')
    about = {'version': evaluate.VERSION, 'dataset': name, 'made_by': {part: value['fingerprints'][part] for part in ('engine', 'model', 'dictionary', 'profile')}}
    _write(_answers(), '\n'.join(map(canonical, [about, *chosen])) + '\n')
    expected = replay(probe)
    if any(item['failed'] for item in expected['inputs']):
        raise RefusedData('the app gave no answer for some inputs')
    _write(_expected(), _lines(expected))
    known = evaluate.Judge(value['labels'])
    ids = {item['id']: item['candidates'] for item in chosen}
    return {'inputs': len(chosen), 'known_wrong': sum(any(known(item, word) == 'wrong' for word in ids[item['id']]) for item in value['inputs'] if item['id'] in ids)}
