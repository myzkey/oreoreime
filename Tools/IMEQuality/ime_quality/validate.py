"""Looks for what is wrong, and changes nothing."""
from __future__ import annotations

from collections.abc import Iterator
from dataclasses import dataclass
import json

from .errors import QualityError
from .model import NEGATIVE, candidate_key, canonical, digest, excluded, text
from .store import Store


@dataclass(frozen=True)
class Problem:
    severity: str  # 'error' or 'warning'
    code: str
    message: str


def _schema(store: Store) -> list[tuple[object, ...]]:
    return [tuple(row) for row in store.db.execute("SELECT type,name,tbl_name,sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name")]


def problems(store: Store) -> Iterator[Problem]:
    damage = [row[0] for row in store.db.execute('PRAGMA integrity_check')]
    if damage != ['ok']:
        yield Problem('error', 'damaged', damage[0])
        return
    with Store.in_memory() as fresh:
        if _schema(fresh) != _schema(store):
            yield Problem('error', 'schema', 'the tables are not those of this version')
            return
    for row in store.db.execute('PRAGMA foreign_key_check'):
        yield Problem('error', 'reference', f'{row[0]}, row {row[1]}: refers to something in {row[2]} that is not there')
    yield from _texts(store)
    yield from _runs(store)
    yield from _collected(store)
    yield from _records(store)
    yield from _labels(store)


def _texts(store: Store) -> Iterator[Problem]:
    fields = {'sources': ('name', 'license', 'origin'), 'inputs': ('id', 'reading', 'category', 'family', 'typed_keys'), 'runs': ('id',),
              'proposals': ('key_reading', 'key_surface', 'reason', 'origins'), 'reviews': ('id', 'scope', 'key_reading', 'key_surface', 'reviewer', 'reason')}
    for table, names in fields.items():
        for row in store.db.execute(f'SELECT rowid AS number,{",".join(names)} FROM {table}'):
            for name in names:
                try:
                    if row[name] is not None:
                        text(row[name], name)
                except QualityError as error:
                    yield Problem('error', 'text', f'{table}, row {row["number"]}: {error}')
    for table in ('source_records', 'observations'):
        for row in store.db.execute(f'SELECT rowid AS number,reading,surface,key_reading,key_surface FROM {table}'):
            try:
                if candidate_key(row['reading'], row['surface']) != (row['key_reading'], row['key_surface']):
                    yield Problem('error', 'key', f'{table}, row {row["number"]}: the key does not belong to the text')
            except QualityError as error:
                yield Problem('error', 'text', f'{table}, row {row["number"]}: {error}')
    for table in ('proposals', 'reviews'):
        for row in store.db.execute(f'SELECT rowid AS number,key_reading,key_surface FROM {table}'):
            try:
                if candidate_key(row['key_reading'], row['key_surface']) != (row['key_reading'], row['key_surface']):
                    yield Problem('error', 'key', f'{table}, row {row["number"]}: not a normalized key')
            except QualityError:
                pass  # Reported above.

    for row in store.db.execute('SELECT hash,kind,content FROM manifests'):
        try:
            content = json.loads(row['content'])
            intact = canonical(content) == row['content'] and digest([row['kind'], content]) == row['hash']
        except (ValueError, RecursionError):
            intact = False
        if not intact:
            yield Problem('error', 'manifest', f'manifest {row["hash"][:12]}: was changed')


def _runs(store: Store) -> Iterator[Problem]:
    for row in store.db.execute('''SELECT retrievals.id,run,input,stage,returned,count(rank) AS found,coalesce(max(rank),0) AS last,count(DISTINCT key_reading||char(0)||key_surface) AS different
                                   FROM retrievals LEFT JOIN observations ON retrieval=retrievals.id GROUP BY retrievals.id'''):
        place = f'{row["run"]}, {row["input"]}, {row["stage"]}'
        if row['found'] != row['returned'] or row['last'] != row['returned']:
            yield Problem('error', 'ranks', f'{place}: {row["returned"]} candidates were returned, {row["found"]} are stored, up to rank {row["last"]}')
        elif row['different'] != row['found']:
            yield Problem('warning', 'repeated', f'{place}: {row["found"] - row["different"]} candidates appear again further down')


def _collected(store: Store) -> Iterator[Problem]:
    # Otherwise nobody could say whether it is held out.
    for row in store.db.execute('''SELECT DISTINCT input,key_reading FROM observations JOIN retrievals ON id=retrieval
                                   WHERE (input,key_reading) NOT IN (SELECT input,key_reading FROM input_readings)'''):
        yield Problem('error', 'reading', f'{row["input"]}: brought up {row["key_reading"]}, which is not its reading')
    for row in store.db.execute('''SELECT runs.id,json_extract(content,'$.inputs') AS wanted,(SELECT count(*) FROM collected WHERE run=runs.id) AS found
                                   FROM runs JOIN manifests ON hash=manifest WHERE status='finished' AND manifests.kind='run' '''):
        if row['wanted'] != row['found']:
            yield Problem('error', 'incomplete', f'{row["id"]}: finished with {row["found"]} of {row["wanted"]} inputs')
    for row in store.db.execute('''SELECT run,input FROM retrievals WHERE run IN (SELECT run FROM collected) GROUP BY run,input
                                   HAVING NOT EXISTS (SELECT 1 FROM collected WHERE collected.run=retrievals.run AND collected.input=retrievals.input)'''):
        yield Problem('error', 'incomplete', f'{row["run"]}, {row["input"]}: seen, but not noted as collected')


def _records(store: Store) -> Iterator[Problem]:
    records = store.db.execute('SELECT * FROM current_records').fetchall()
    rules, others = [row for row in records if row['kind'] == 'excluded'], [row for row in records if row['kind'] != 'excluded']
    seen: dict[tuple[str, str], str] = {}
    for row in rules:
        key = (row['key_reading'], row['key_surface'])
        if key in seen:
            yield Problem('error', 'duplicate', f'{row["record"]}: excludes the same as {seen[key]}')
        seen.setdefault(key, row['record'])
    broad = [row for row in rules if row['match'] == 'contains']
    for row in others:
        key = (row['key_reading'], row['key_surface'])
        blocking = seen.get(key) or next((rule['record'] for rule in broad if excluded((rule['key_reading'], rule['key_surface'], 'contains'), *key)), None)
        if blocking:
            yield Problem('error', 'conflict', f'{row["record"]}: {key[0]} → {key[1]} is {row["kind"]}, but excluded by {blocking}')
    accepted = {(row['key_reading'], row['key_surface']): row['record'] for row in others if row['kind'] != 'held'}
    for row in others:
        if row['kind'] == 'held' and (row['key_reading'], row['key_surface']) in accepted:
            yield Problem('warning', 'held', f'{row["record"]}: set aside, but accepted by {accepted[(row["key_reading"], row["key_surface"])]}')


def _labels(store: Store) -> Iterator[Problem]:
    for row in store.db.execute('SELECT reviews.id FROM reviews JOIN proposals ON proposals.id=proposal WHERE (reviews.key_reading,reviews.key_surface)<>(proposals.key_reading,proposals.key_surface)'):
        yield Problem('error', 'proposal', f'review {row["id"]}: about another candidate than its proposal')
    negative = ','.join(f"'{label}'" for label in NEGATIVE)
    for row in store.db.execute(f'''SELECT label,current_records.* FROM approved_labels JOIN current_records USING(key_reading,key_surface)
                                    WHERE label IN ({negative}) AND kind<>'excluded' OR label IN ('valid','valid_variant') AND kind='excluded' '''):
        yield Problem('warning' if row['kind'] == 'held' else 'error', 'label',
                      f'{row["key_reading"]} → {row["key_surface"]}: approved as {row["label"]}, but {row["kind"]} in {row["record"]}')
