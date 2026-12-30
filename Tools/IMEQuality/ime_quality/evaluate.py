"""Measures a run against what is known, and one measurement against another.

A measurement is one file. It holds what was seen and every label that it was
judged by, so that two of them can be judged alike later."""
from __future__ import annotations

from collections import Counter
from collections.abc import Iterable
import gzip
import json
import math
import os
from pathlib import Path
import platform
import re
import subprocess

from . import generate
from .errors import RefusedData, UnsafePath
from .model import FINGERPRINTS, MAX_FILE, canonical, digest, excluded, normalized_reading
from .paths import DEFAULT_DATABASE, ROOT, readable, writable
from .store import Store

VERSION = 1
#: What the panel shows at once; as Observer.firstPage in Tools/QualityProbe.
PAGE = 8
DEEP = 100
DATASETS = ROOT / 'Tools/IMEQuality/datasets.json'
BASELINES = DEFAULT_DATABASE.parent / 'baselines'
#: `shown` is what a person gets: with corrections, where there are any.
SHOWN = 'shown'
SEEN_BY_PEOPLE = ('suggestion', 'conversion', 'handover')
MODE_NAMES = {'diagnostic': 'engine alone', 'suggestion': 'automatic', 'conversion': 'manual', 'handover': 'automatic, then manual'}
_BOUND = 1 << 30


# What is measured -------------------------------------------------------

def dataset(name: str) -> tuple[list[dict[str, object]], dict[str, object]]:
    """The inputs of a fixed dataset, made again and compared with its hash."""
    known = json.loads(DATASETS.read_text())
    if name not in known:
        raise RefusedData(f'{name}: no such dataset; there are {", ".join(known)}')
    wanted = known[name]
    records, manifest = generate.generate(wanted['count'], wanted['seed'], wanted['include_prefixes'])
    if manifest['inputs_sha256'] != wanted['inputs_sha256']:
        raise RefusedData(f'{name}: the generator or its vocabulary makes something else now; what was measured with it cannot be compared any more, so give the new one a new name in {DATASETS.name}')
    return records, {'name': name, **wanted}


def environment() -> dict[str, object]:
    """What times depend on. No name of the computer or of its user."""
    try:
        processor = subprocess.run(['/usr/sbin/sysctl', '-n', 'machdep.cpu.brand_string'], capture_output=True, text=True, timeout=10).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        processor = ''
    return {'system': f'{platform.system()} {platform.mac_ver()[0] or platform.release()}', 'processor': processor or platform.machine(), 'cores': os.cpu_count(), 'python': platform.python_version()}


def _labels(store: Store) -> dict[str, object]:
    """Everything that is known, not only about what this run brought up."""
    right = {(row[0], row[1]) for row in store.db.execute("SELECT key_reading,key_surface FROM current_records WHERE kind IN ('accepted','variant')")}
    held = {(row[0], row[1]) for row in store.db.execute("SELECT key_reading,key_surface FROM current_records WHERE kind='held'")}
    approved = {(row['key_reading'], row['key_surface']): row['label'] for row in store.db.execute('SELECT * FROM approved_labels')}
    right |= {key for key, label in approved.items() if label in ('valid', 'valid_variant')}
    rules = [tuple(row) for row in store.db.execute("SELECT key_reading,key_surface,match FROM current_records WHERE kind='excluded'")]
    wrong = {key for key, label in approved.items() if label == 'invalid'} | {rule[:2] for rule in rules if rule[2] == 'exact'}
    # Looked at by a person, who could not say that it is wrong or right.
    other = {key: label for key, label in approved.items() if label in ('low_quality', 'context_dependent')}
    wrong -= right | held
    pairs = lambda keys: [list(key) for key in sorted(keys)]
    return {'right': pairs(right - held), 'wrong': pairs(wrong), 'contains': sorted([list(rule[:2]) for rule in rules if rule[2] == 'contains']),
            'other': [[*key, label] for key, label in sorted(other.items()) if key not in right and key not in wrong]}


def measure(store: Store, run: str, name: str, only: set[str] | None = None) -> dict[str, object]:
    """Everything of a run that belongs to the dataset, or to a part of it, as one value."""
    records, described = dataset(name)
    if only is not None:
        records, described = [record for record in records if record['id'] in only], {**described, 'part': digest(sorted(only))}
    found = store.db.execute('SELECT * FROM runs WHERE id=?', (run,)).fetchone()
    if found is None:
        raise RefusedData(f'run {run}: unknown')
    states = {row['input']: row for row in store.db.execute('SELECT input,status,error FROM collected WHERE run=?', (run,))}
    missing = sum(record['id'] not in states for record in records)
    if missing:
        raise RefusedData(f'{run}: {missing} of the {len(records)} inputs of {name} were not asked; collect them first (--resume goes on with a run)')
    manifest = store.db.execute('SELECT content FROM manifests WHERE hash=?', (found['manifest'],)).fetchone()
    manifest = json.loads(manifest['content']) if manifest else {}
    inputs = []
    for record in records:
        reading = normalized_reading(record['reading'])
        words: dict[object, int] = {}
        lists: dict[str, list[int] | None] = {}
        times = None
        # The largest limit is the last thing that the app asked for.
        for row in store.db.execute('SELECT * FROM retrievals WHERE run=? AND input=? ORDER BY retrieval_limit', (run, record['id'])):
            if row['status'] == 'error':
                lists[f'{row["mode"]}/{row["stage"]}'] = None
                continue
            lists[f'{row["mode"]}/{row["stage"]}'] = [
                words.setdefault(seen['key_surface'] if seen['key_reading'] == reading else (seen['key_reading'], seen['key_surface']), len(words))
                for seen in store.db.execute('SELECT key_reading,key_surface FROM observations WHERE retrieval=? ORDER BY rank', (row['id'],))]
            if (row['mode'], row['stage']) == ('diagnostic', 'ranked'):
                times = row['milliseconds']
        inputs.append({'id': record['id'], 'reading': reading, 'category': record['category'], 'split': record['split'], 'beginning': record['prefix_of'] is not None,
                       'answers': record['accepted'], 'failed': states[record['id']]['status'] == 'failed', 'words': [list(word) if isinstance(word, tuple) else word for word in words],
                       'lists': lists, 'milliseconds': times})
    result = {'version': VERSION, 'dataset': described, 'run': {'id': run, 'status': found['status'], 'created': found['created'], 'options': manifest.get('options', {}),
                                                                 'jobs': manifest.get('jobs'), 'environment': manifest.get('environment')},
              'fingerprints': {part: found['commit_hash' if part == 'commit' else part] for part in FINGERPRINTS}, 'labels': _labels(store), 'inputs': inputs}
    return {**result, 'id': digest(result)}


# Files ------------------------------------------------------------------

def save(value: dict[str, object], path: Path) -> Path:
    path = writable(path, new=True)
    path.parent.mkdir(parents=True, exist_ok=True)
    data = gzip.compress(canonical(value).encode(), 6, mtime=0)
    if len(data) > MAX_FILE:
        raise RefusedData(f'{path}: would be larger than {MAX_FILE} bytes')
    beside = path.with_name(path.name + '.new')
    try:
        beside.write_bytes(data)
        os.replace(beside, path)
    finally:
        beside.unlink(missing_ok=True)
    return path


def load(path: Path) -> dict[str, object]:
    path = readable(path)
    try:
        with path.open('rb') as plain:
            packed = plain.read(2) == b'\x1f\x8b'
        with gzip.open(path, 'rb') if packed else path.open('rb') as stream:
            data = stream.read(_BOUND + 1)
        value = json.loads(data) if len(data) <= _BOUND else None
        same = isinstance(value, dict) and value.get('version') == VERSION and digest({name: part for name, part in value.items() if name != 'id'}) == value.get('id')
    except (OSError, EOFError, ValueError, RecursionError) as error:
        raise RefusedData(f'{path}: not a measurement') from error
    if not same:
        raise RefusedData(f'{path}: not a measurement of this version, or changed since it was written')
    return value


def baseline(name: str) -> Path:
    if not re.fullmatch(r'[a-z0-9][a-z0-9._-]{0,60}', name):
        raise RefusedData(f'{name}: only small letters, digits, dots, dashes and underscores')
    return BASELINES / f'{name}.json.gz'


def record(value: dict[str, object], name: str) -> Path:
    """Only ever by hand, and never over another one."""
    if os.environ.get('CI'):
        raise UnsafePath('a baseline is not recorded by CI; a check that writes what it is compared with finds nothing')
    if value['run']['status'] != 'finished' or any(item['failed'] for item in value['inputs']):
        raise RefusedData('a run that failed or was stopped is no baseline')
    return save(value, baseline(name))


# Judging ----------------------------------------------------------------

class Judge:
    """Says what is known about a candidate; None is not known."""

    def __init__(self, labels: dict[str, object]):
        self.right = {tuple(key) for key in labels['right']}
        self.wrong = {tuple(key) for key in labels['wrong']}
        self.contains = [(reading, surface, 'contains') for reading, surface in labels['contains']]
        self.other = {(reading, surface): label for reading, surface, label in labels['other']}

    def __call__(self, item: dict[str, object], word: object) -> str | None:
        reading, surface = word if isinstance(word, list) else (item['reading'], word)
        # A correction has the reading that was meant, and the answer is the word.
        if surface in item['answers'] or (reading, surface) in self.right:
            return 'right'
        if (reading, surface) in self.wrong or any(excluded(rule, reading, surface) for rule in self.contains):
            return 'wrong'
        return self.other.get((reading, surface))


def _shown(item: dict[str, object], mode: str) -> tuple[bool, list[int] | None]:
    """Whether it was asked for, and the list, None after an error."""
    for stage in ('corrected', 'presented'):
        if f'{mode}/{stage}' in item['lists']:
            return True, item['lists'][f'{mode}/{stage}']
    return False, None


def _places(item: dict[str, object]) -> Iterable[tuple[str, str, list[int] | None]]:
    for place, seen in item['lists'].items():
        mode, stage = place.split('/')
        yield mode, stage, seen
    for mode in SEEN_BY_PEOPLE:
        asked, seen = _shown(item, mode)
        if asked:
            yield mode, SHOWN, seen


def rate(part: int, whole: int) -> dict[str, object]:
    """Always with what it is a part of. Of nothing there is no rate."""
    return {'part': part, 'of': whole, 'rate': part / whole if whole else None}


_COUNTS = ('requests', 'errors', 'empty', 'short', 'with_answer', 'top1', 'recall8', 'recall100', 'first', 'first_judged', 'first_wrong', 'slots8', 'judged8', 'wrong8', 'inputs_wrong8', 'slots100', 'judged100', 'wrong100', 'inputs_wrong100',
           'offered_right', 'taken_right')


def _count(item: dict[str, object], mode: str, seen: list[int] | None, judged: list[str | None]) -> Counter[str]:
    count = Counter(requests=1, with_answer=bool(item['answers']))
    if seen is None:
        # Counted with the answers, so that failing never looks like an improvement.
        count['errors'] = 1
        return count
    labels = [judged[word] for word in seen]
    page = labels[:PAGE]
    count['empty'], count['short'] = not seen, 0 < len(seen) < PAGE
    if item['answers']:
        # The word itself, not just any right one: this is what the input asks for.
        hit = next((rank for rank, word in enumerate(seen, 1) if _surface(item['words'][word]) in item['answers']), None)
        for name, last in (('top1', 1), ('recall8', PAGE), ('recall100', DEEP)):
            count[name] = hit is not None and hit <= last
    count['first'], count['first_judged'], count['first_wrong'] = bool(labels), bool(labels) and labels[0] is not None, labels[:1] == ['wrong']
    count['slots8'], count['judged8'], count['wrong8'] = len(page), sum(label is not None for label in page), page.count('wrong')
    count['inputs_wrong8'] = 'wrong' in page
    deep = labels[:DEEP]
    count['slots100'], count['judged100'], count['wrong100'] = len(deep), sum(label is not None for label in deep), deep.count('wrong')
    count['inputs_wrong100'] = 'wrong' in deep
    return count


def _surface(word: object) -> str:
    return word[1] if isinstance(word, list) else word


def _rates(count: Counter[str]) -> dict[str, object]:
    answered = count['requests'] - count['errors']
    result = {'requests': count['requests'], 'errors': rate(count['errors'], count['requests']), 'empty': rate(count['empty'], answered), 'short': rate(count['short'], answered),
              'top1': rate(count['top1'], count['with_answer']), 'recall@8': rate(count['recall8'], count['with_answer']), 'recall@100': rate(count['recall100'], count['with_answer']),
              'invalid@1': {**rate(count['first_wrong'], count['first_judged']), 'unknown': count['first'] - count['first_judged']},
              'invalid@8': {**rate(count['wrong8'], count['judged8']), 'unknown': count['slots8'] - count['judged8']},
              'invalid_hit@8': rate(count['inputs_wrong8'], answered - count['empty']), 'coverage@8': rate(count['judged8'], count['slots8']),
              # Deeper than the panel: what the search keeps, which other parts may bring up.
              'invalid@100': {**rate(count['wrong100'], count['judged100']), 'unknown': count['slots100'] - count['judged100']},
              'invalid_hit@100': rate(count['inputs_wrong100'], answered - count['empty']), 'coverage@100': rate(count['judged100'], count['slots100'])}
    if count['offered_right'] or count['taken_right']:
        result['false_rejection'] = rate(count['taken_right'], count['offered_right'])
    return result


def percentile(values: list[float], part: float) -> float | None:
    """The smallest value that so many are not above."""
    return sorted(values)[max(0, math.ceil(part * len(values)) - 1)] if values else None


def metrics(value: dict[str, object], judge: Judge | None = None) -> dict[str, object]:
    judge = judge or Judge(value['labels'])
    counts: dict[tuple[str, str, str, str], Counter[str]] = {}
    for item in value['inputs']:
        judged = [judge(item, word) for word in item['words']]
        side = 'holdout' if item['split'] == 'holdout' else 'open'
        for mode, stage, seen in _places(item):
            count = _count(item, mode, seen, judged)
            if stage == SHOWN and seen is not None and item['lists'].get(f'{mode}/ranked') is not None:
                offered = {word for word in item['lists'][f'{mode}/ranked'] if judged[word] == 'right'}
                count['offered_right'], count['taken_right'] = len(offered), len(offered - set(seen))
            for group in ('all', item['category'], *(['beginnings'] if item['beginning'] else [])):
                counts.setdefault((side, mode, stage, group), Counter()).update(count)
    times = lambda side: [item['milliseconds'] for item in value['inputs'] if item['milliseconds'] is not None and (item['split'] == 'holdout') == (side == 'holdout')]
    result: dict[str, object] = {}
    for side in ('open', 'holdout'):
        places: dict[str, dict[str, object]] = {}
        for (its, mode, stage, group), count in sorted(counts.items()):
            if its == side:
                places.setdefault(f'{mode}/{stage}', {})[group] = _rates(count)
        spent = times(side)
        result[side] = {'inputs': sum((item['split'] == 'holdout') == (side == 'holdout') for item in value['inputs']),
                        'failed': sum(item['failed'] for item in value['inputs'] if (item['split'] == 'holdout') == (side == 'holdout')), 'places': places,
                        # The engine is loaded, and each reading is asked for the first time.
                        'milliseconds': {'requests': len(spent), 'p50': percentile(spent, .5), 'p95': percentile(spent, .95), 'max': max(spent, default=None)}}
    return result


# Comparing --------------------------------------------------------------

def conditions(old: dict[str, object], new: dict[str, object]) -> dict[str, object]:
    """What was changed on purpose, what makes a comparison impossible, and what
    only makes the times say nothing."""
    must = [name for name, one, other in (('dataset', old['dataset'], new['dataset']), ('options', old['run']['options'], new['run']['options'])) if one != other]
    if [item['id'] for item in old['inputs']] != [item['id'] for item in new['inputs']]:
        must.append('inputs')
    around = [name for name in ('environment', 'jobs') if old['run'][name] != new['run'][name] or old['run'][name] is None]
    return {'changed': [name for name in FINGERPRINTS if name not in ('input', 'config') and old['fingerprints'][name] != new['fingerprints'][name]],
            'impossible': must, 'times_differ_by': around, 'labels_changed': old['labels'] != new['labels']}


def _rank(item: dict[str, object], seen: list[int] | None) -> int | None:
    return next((rank for rank, word in enumerate(seen or [], 1) if _surface(item['words'][word]) in item['answers']), None)


def _differences(old: dict[str, object], new: dict[str, object], judge: Judge) -> dict[str, list[dict[str, object]]]:
    found: dict[str, list[dict[str, object]]] = {name: [] for name in ('wrong_again', 'wrong_gone', 'right_lost', 'right_lower', 'right_higher', 'unknown_new', 'moved_up', 'no_candidates')}
    for before, after in zip(old['inputs'], new['inputs']):
        for mode in SEEN_BY_PEOPLE:
            was, one = _shown(before, mode)
            has, other = _shown(after, mode)
            if not (was or has):
                continue
            place = {'id': after['id'], 'reading': after['reading'], 'category': after['category'], 'split': after['split'], 'mode': mode}
            add = lambda name, **more: found[name].append({**place, **more})
            if one and not other:
                add('no_candidates', before=len(one), after=0)
            key = lambda item, word: tuple(item['words'][word]) if isinstance(item['words'][word], list) else item['words'][word]
            ranks = [{key(item, word): rank for rank, word in reversed(list(enumerate(seen or [], 1)))} for item, seen in ((before, one), (after, other))]
            label = lambda word: judge(after, list(word) if isinstance(word, tuple) else word)
            name = lambda word: word[1] if isinstance(word, tuple) else word
            gone = [word for word, rank in ranks[0].items() if label(word) == 'wrong' and rank <= PAGE and ranks[1].get(word, PAGE + 1) > PAGE]
            for word in gone:
                add('wrong_gone', surface=name(word), before=ranks[0][word], after=ranks[1].get(word))
            for word, rank in ranks[1].items():
                earlier = ranks[0].get(word)
                if rank > PAGE or earlier is not None and earlier <= PAGE:
                    continue
                known = label(word)
                if known == 'wrong':
                    add('wrong_again', surface=name(word), before=earlier, after=rank)
                elif known is None and earlier is None:
                    add('unknown_new', surface=name(word), before=None, after=rank)
                if gone and earlier is not None:
                    add('moved_up', surface=name(word), before=earlier, after=rank)
            for word, rank in ranks[0].items():
                if label(word) == 'right' and word not in ranks[1]:
                    add('right_lost', surface=name(word), before=rank, after=None)
            first, last = _rank(before, one), _rank(after, other)
            if first and last and first != last:
                add('right_higher' if last < first else 'right_lower', surface=_surface(after['words'][other[last - 1]]), before=first, after=last)
    return found


def compare(old: dict[str, object], new: dict[str, object], labels: dict[str, object] | None = None) -> dict[str, object]:
    """Both judged by the same labels: those of the newer one, unless told otherwise."""
    under = conditions(old, new)
    if under['impossible']:
        raise RefusedData(f'not comparable: another {", ".join(under["impossible"])}')
    judge = Judge(labels or new['labels'])
    measured = metrics(old, judge), metrics(new, judge)
    found = _differences(old, new, judge)
    reasons = []
    for name, why in (('wrong_again', 'candidates known to be wrong came to the first page'), ('no_candidates', 'inputs have no candidates any more')):
        if found[name]:
            reasons.append(f'{len(found[name])} {why}')
    # The app asks for some thirty. What was at the end of them may well be just after it now.
    if gone := [row for row in found['right_lost'] if row['before'] <= PAGE]:
        reasons.append(f'{len(gone)} right candidates of the first page are gone')
    if left := [row for row in found['right_lower'] if row['before'] <= PAGE < row['after']]:
        reasons.append(f'{len(left)} answers left the first page')
    for side in ('open', 'holdout'):
        for mode in SEEN_BY_PEOPLE:
            one, other = (part[side]['places'].get(f'{mode}/{SHOWN}', {}).get('all') for part in measured)
            if one and other:
                if other['top1']['part'] < one['top1']['part']:
                    reasons.append(f'{side}, {mode}: {other["top1"]["part"]} instead of {one["top1"]["part"]} answers come first')
                if other['errors']['part'] > one['errors']['part']:
                    reasons.append(f'{side}, {mode}: {other["errors"]["part"]} errors instead of {one["errors"]["part"]}')
        if measured[1][side]['failed'] > measured[0][side]['failed']:
            reasons.append(f'{side}: {measured[1][side]["failed"]} inputs failed instead of {measured[0][side]["failed"]}')
    # What is held out is only counted: whoever saw the words could choose by them.
    shown = {name: [row for row in rows if row['split'] != 'holdout'] for name, rows in found.items()}
    return {'baseline': {'id': old['id'], 'run': old['run'], 'metrics': measured[0]}, 'measured': {'id': new['id'], 'run': new['run'], 'metrics': measured[1]}, 'conditions': under,
            'differences': shown, 'held_out': {name: len(rows) - len(shown[name]) for name, rows in found.items()}, 'regressions': reasons, 'passed': not reasons}
