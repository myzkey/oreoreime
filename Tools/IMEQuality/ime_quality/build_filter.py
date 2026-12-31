"""Adds approved candidates to the exclusions of the app. The only part of the
tool that writes into the repository, and only these two files."""
from __future__ import annotations

from collections import Counter
from dataclasses import dataclass, field
import csv
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace

from .classify import LISTS
from .errors import RefusedData
from .export import FILES, contents, read
from .model import digest, excluded, normalized_reading
from .paths import ROOT, read_limited
from .store import Store

MARK = 'ime-quality:'
#: Spellings that the tests of the app expect, whatever the database knows.
FIXTURES = ('quality-corpus.json', 'context-regression.json', 'native-scenarios-development.json', 'native-scenarios-validation.json', 'anthy-corpus-1.json',
            'suggestion-positive-v1.json', 'suggestion-accepted-variants-v1.json')
#: What a label says, and where: the scope of the row that it becomes.
WHERE = {('invalid', 'everywhere'): 'everywhere', ('invalid', 'suggestions'): 'suggestions', ('low_quality', 'suggestions'): 'suggestions'}
_WHY = {'split-loanword': '外来語「{word}」を割った表記', 'split-loanword-into-words': '外来語「{word}」を別の語に割った表記', 'number-changed': '打った数が変わる表記', 'mixed-kana': '「{word}」のかなが混ざった表記'}


_COLUMNS = ['id', 'reading', 'surface', 'match', 'reason', 'source', 'scope']


def _generated(table: str) -> str:
    """The Swift file for this table. The rules are in Tools/xtask, for the build too."""
    done = subprocess.run(['cargo', 'run', '--quiet', '--locked', '--manifest-path', str(ROOT / 'Tools/xtask/Cargo.toml'), '--', 'generate-default-exclusions', '--render'],
                          input=table.encode(), capture_output=True)
    if done.returncode:
        raise ValueError(done.stderr.decode(errors='replace').strip() or 'refused')
    return done.stdout.decode()


def _parse(table: str) -> list[dict[str, str]]:
    _generated(table)
    return list(csv.DictReader(io.StringIO(table, newline=''), delimiter='\t'))


def _table(rows: list[dict[str, str]]) -> str:
    stream = io.StringIO()
    writer = csv.DictWriter(stream, _COLUMNS, delimiter='\t', lineterminator='\n')
    writer.writeheader()
    writer.writerows(rows)
    return stream.getvalue()


def generator():
    return SimpleNamespace(COLUMNS=_COLUMNS, SOURCE=ROOT / 'Data/default-candidate-exclusions.tsv',
                           OUTPUT=ROOT / 'Packages/IMECore/Sources/Domain/DefaultCandidateExclusions.generated.swift',
                           parse=_parse, render=lambda rows: _generated(_table(rows)))


@dataclass
class Plan:
    table: bytes
    swift: bytes
    before: bytes
    added: list[dict[str, str]] = field(default_factory=list)
    removed: list[dict[str, str]] = field(default_factory=list)
    passed_over: dict[str, int] = field(default_factory=dict)
    total: int = 0

    @property
    def summary(self) -> dict[str, object]:
        return {'added': self.added, 'removed': self.removed, 'passed_over': self.passed_over, 'total': self.total, 'table_sha256': digest(self.table), 'swift_sha256': digest(self.swift)}


def protected(labels: dict[str, list[dict[str, object]]]) -> dict[tuple[str, str], str]:
    """What must stay, from the files as they are now and not as once imported."""
    found = {(line['reading'], line['surface']): f'{line["kind"]} by {line["record"]}' for line in labels['protected.jsonl']}
    for name in FIXTURES:
        for item in json.loads(read_limited(ROOT / 'Tests/Fixtures' / name)):
            for surface in item['accepted']:
                found.setdefault((normalized_reading(item['reading']), surface), f'{name}: {item["id"]}')
    for name, path in LISTS.items():
        for line in read_limited(ROOT / path).decode().splitlines():
            if line and not line.startswith('#'):
                reading, *surfaces = line.split('\t')
                for surface in surfaces:
                    found.setdefault((normalized_reading(reading), surface), f'the {name} list')
    return found


def _row(label: dict[str, object], scope: str) -> dict[str, str]:
    proposal, review = label['proposal'], label['review']
    why = str(review['reason'])
    if proposal and why.startswith('as proposed: ') and proposal['reason'] in _WHY:
        why = _WHY[proposal['reason']].format_map({'word': proposal['evidence'].get('word', '')})
    return {'id': 'quality-' + digest([label['reading'], label['surface']])[:16], 'reading': str(label['reading']), 'surface': str(label['surface']), 'match': 'exact',
            'reason': f'{why}。人が確認。完全一致のみ' + ('。入力中の候補だけ' if scope == 'suggestions' else ''), 'source': MARK + str(review['id']), 'scope': scope}


def plan(labels: dict[str, list[dict[str, object]]], store: Store | None, table: Path) -> Plan:
    """What the files would be. `store` tells which decisions were taken back."""
    tools, before = generator(), read_limited(table)
    try:
        rows = tools.parse(before.decode())
    except ValueError as error:
        raise RefusedData(f'{table}: {error}') from error
    keep, removed = [], []
    for row in rows:
        if row['source'].startswith(MARK) and store is not None and _taken_back(store, row):
            removed.append(row)
        else:
            keep.append(row)
    stay = protected(labels)
    rules = [(row['reading'], row['surface'], row['match'], row['scope']) for row in keep]
    passed: Counter[str] = Counter()
    added = []
    for name in FILES[:-1]:
        for label in labels[name]:
            key = (str(label['reading']), str(label['surface']))
            scope = WHERE.get((label['label'], label['scope']))
            if label['label'] not in ('invalid', 'low_quality') or label['label'] == 'low_quality' and label['scope'] is None:
                passed['another_label'] += 1
            elif scope is None:
                passed['scope_undecided' if label['scope'] is None else 'narrower_scope'] += 1
            elif label['split'] == 'holdout':
                passed['held_out'] += 1
            elif key in stay:
                raise RefusedData(f'{key[0]} → {key[1]}: approved as invalid, but {stay[key]}')
            elif key[0] == normalized_reading(key[1]):
                raise RefusedData(f'{key[0]} → {key[1]}: only the reading itself, which always has to stay')
            elif any(excluded(rule[:3], *key) and (rule[3] == 'everywhere' or scope == 'suggestions') for rule in rules):
                passed['excluded_already'] += 1
            else:
                added.append(_row(label, scope))
    # Those written by hand stay where they are, word for word.
    mine = sorted([*(row for row in keep if row['source'].startswith(MARK)), *added], key=lambda row: (row['reading'], row['surface']))
    final = [*(row for row in keep if not row['source'].startswith(MARK)), *mine]
    if not added and not removed:
        text = before.decode()
    else:
        text = _table(final)
    try:
        checked = tools.parse(text)
        swift = tools.render(checked)
    except ValueError as error:
        raise RefusedData(f'the new table: {error}') from error
    for row in checked:
        # Rules by hand may reach further than one candidate.
        if hit := next((f'{key[0]} → {key[1]} ({why})' for key, why in stay.items() if not why.startswith('held') and excluded((row['reading'], row['surface'], row['match']), *key)), None):
            raise RefusedData(f'{row["id"]} would take away {hit}')
    return Plan(text.encode(), swift.encode(), before, added, removed, dict(sorted(passed.items())), len(checked))


def _taken_back(store: Store, row: dict[str, str]) -> bool:
    """Only if this database knows the decision, and that it no longer stands."""
    if not store.db.execute('SELECT 1 FROM reviews WHERE id=?', (row['source'].removeprefix(MARK),)).fetchone():
        return False
    now = store.db.execute('SELECT label,scope FROM approved_labels WHERE key_reading=? AND key_surface=?', (row['reading'], row['surface'])).fetchone()
    return now is None or WHERE.get(tuple(now)) != row['scope']


def labels_of(store: Store) -> dict[str, list[dict[str, object]]]:
    return {name: [json.loads(line) for line in data.decode().splitlines()] for name, data in contents(store)[0].items()}


def labels_from(folder: Path) -> dict[str, list[dict[str, object]]]:
    return read(folder)[0]


def write(change: Plan, table: Path, swift: Path) -> None:
    """Both files or neither."""
    if table.read_bytes() != change.before:
        raise RefusedData(f'{table}: changed in the meantime')
    old = swift.read_bytes()
    ready = []
    try:
        for path, data in ((table, change.table), (swift, change.swift)):
            descriptor, name = tempfile.mkstemp(dir=path.parent, prefix=f'.{path.name}.')
            ready.append(name)
            with os.fdopen(descriptor, 'wb') as stream:
                stream.write(data)
            os.chmod(name, path.stat().st_mode & 0o777)
        os.replace(ready[0], table)
        try:
            os.replace(ready[1], swift)
        except OSError:
            table.write_bytes(change.before)
            swift.write_bytes(old)
            raise
    finally:
        for name in ready:
            Path(name).unlink(missing_ok=True)


def describe(change: Plan) -> str:
    lines = [f'{sign} {row["reading"]} → {row["surface"]}  {row["reason"]}  {row["source"]}' for sign, rows in (('+', change.added), ('-', change.removed)) for row in rows]
    lines += [f'  passed over, {name}: {count}' for name, count in change.passed_over.items()]
    return '\n'.join([*lines, f'{len(change.added)} added, {len(change.removed)} removed, {change.total} in all'])
