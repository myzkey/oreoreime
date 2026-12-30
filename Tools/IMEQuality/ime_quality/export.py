"""Approved labels as files that say what they are, and the way back."""
from __future__ import annotations

from collections import Counter
import json
import os
from pathlib import Path
import shutil
import tempfile

from .errors import RefusedData, UnsafePath
from .importers import _decoded, _unique
from .model import NEGATIVE, SPLITS, canonical, digest
from .paths import read_limited, writable
from .schema import MIGRATIONS
from .store import Store

FORMAT = 1
FILES = (*(f'labels.{split}.jsonl' for split in SPLITS), 'protected.jsonl')
_PROPOSAL = ('label', 'proposer', 'proposer_version', 'reason', 'evidence', 'origins', 'confidence')


def _places(store: Store) -> dict[str, tuple[str, dict[str, bool]]]:
    """For each reading its split, and the sources with whether they may be shown."""
    found: dict[str, tuple[str, dict[str, bool]]] = {}
    for row in store.db.execute('SELECT DISTINCT key_reading AS reading,split,name,publishable FROM input_readings JOIN sources ON sources.id=source ORDER BY 1,3'):
        split, sources = found.setdefault(row['reading'], (row['split'], {}))
        if split != row['split']:
            raise RefusedData(f'{row["reading"]}: in {split} and in {row["split"]}')
        sources[row['name']] = sources.get(row['name'], True) and bool(row['publishable'])
    for row in store.db.execute('SELECT DISTINCT key_reading,current_records.name,publishable FROM current_records JOIN sources ON sources.id=source ORDER BY 1,2'):
        # What the repository holds was looked at before: never held out.
        _, sources = found.setdefault(row['key_reading'], ('train', {}))
        sources[row['name']] = sources.get(row['name'], True) and bool(row['publishable'])
    return found


def contents(store: Store) -> tuple[dict[str, bytes], dict[str, object]]:
    """The same for the same decisions, whenever and wherever it is made."""
    places = _places(store)
    lines: dict[str, list[dict[str, object]]] = {name: [] for name in FILES}
    left_out: Counter[str] = Counter()
    used: set[str] = set()
    proposers: set[tuple[str, str]] = set()
    for row in store.db.execute('SELECT * FROM approved_labels ORDER BY key_reading,key_surface').fetchall():
        reading, surface = row['key_reading'], row['key_surface']
        if reading not in places:
            left_out['without_source'] += 1
            continue
        split, sources = places[reading]
        if not all(sources.values()):
            left_out['not_publishable'] += 1
            continue
        if row['label'] in NEGATIVE and (against := store.protection(reading, surface)):
            raise RefusedData(f'{reading} → {surface}: approved as {row["label"]}, but {against}')
        proposal = store.db.execute('SELECT * FROM proposals WHERE id=?', (row['proposal'],)).fetchone()
        if proposal:
            proposers.add((proposal['proposer'], proposal['proposer_version']))
        used.update(sources)
        lines[f'labels.{split}.jsonl'].append({
            'reading': reading, 'surface': surface, 'label': row['label'], 'scope': row['scope'], 'split': split, 'sources': sorted(sources),
            'review': {name: row[name] for name in ('id', 'reviewer', 'reason', 'created')},
            'proposal': {name: json.loads(proposal[name]) if name == 'evidence' else proposal[name] for name in _PROPOSAL} if proposal else None})
    for row in store.db.execute('''SELECT DISTINCT current_records.kind,key_reading,key_surface,record,current_records.name,license,publishable FROM current_records JOIN sources ON sources.id=source
                                   WHERE current_records.kind<>'excluded' ORDER BY key_reading,key_surface,current_records.name,record''').fetchall():
        if not row['publishable']:
            left_out['protected_not_publishable'] += 1
            continue
        used.add(row['name'])
        lines['protected.jsonl'].append({'reading': row['key_reading'], 'surface': row['key_surface'], 'kind': row['kind'], 'split': places[row['key_reading']][0], 'source': row['name'], 'record': row['record']})
    data = {name: ''.join(canonical(line) + '\n' for line in items).encode() for name, items in lines.items()}
    labels = [line for name in FILES[:-1] for line in lines[name]]
    counts = lambda name: dict(sorted(Counter(str(line[name] or 'undecided') for line in labels if name != 'scope' or line['label'] in NEGATIVE).items()))
    sources = store.db.execute('SELECT name,sha256,kind,license,origin FROM sources WHERE sequence=(SELECT max(sequence) FROM sources AS other WHERE other.name=sources.name) ORDER BY name')
    manifest = {'format': FORMAT, 'schema': len(MIGRATIONS), 'files': {name: {'sha256': digest(value), 'records': len(lines[name])} for name, value in data.items()},
                'labels': counts('label'), 'scopes': counts('scope'), 'splits': counts('split'), 'left_out': dict(sorted(left_out.items())),
                'sources': [dict(row) for row in sources if row['name'] in used], 'proposers': [list(item) for item in sorted(proposers)]}
    manifest['id'] = digest(manifest)
    return data, manifest


def export(store: Store, folder: Path) -> dict[str, object]:
    """A new folder, complete or not there at all."""
    data, manifest = contents(store)
    folder = writable(folder, new=True)
    folder.parent.mkdir(parents=True, exist_ok=True)
    beside = Path(tempfile.mkdtemp(dir=folder.parent, prefix=f'.{folder.name}.'))
    try:
        for name, value in data.items():
            (beside / name).write_bytes(value)
        (beside / 'manifest.json').write_text(json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + '\n')
        if folder.exists():
            raise UnsafePath(f'{folder}: exists already and is not overwritten')
        os.rename(beside, folder)
    except BaseException:
        shutil.rmtree(beside, ignore_errors=True)
        raise
    return manifest


def read(folder: Path) -> tuple[dict[str, list[dict[str, object]]], dict[str, object]]:
    """An export whose files are all there and unchanged."""
    folder = Path(folder)
    try:
        manifest = json.loads(_decoded(read_limited(folder / 'manifest.json', 1 << 20)), object_pairs_hook=_unique)
        if manifest['format'] != FORMAT:
            raise RefusedData(f'{folder}: of another version')
        if digest({name: value for name, value in manifest.items() if name != 'id'}) != manifest['id'] or set(manifest['files']) != set(FILES):
            raise RefusedData(f'{folder}: its manifest was changed')
        lines = {}
        for name in FILES:
            data = read_limited(folder / name)
            lines[name] = [json.loads(line, object_pairs_hook=_unique) for line in _decoded(data).splitlines()]
            if manifest['files'][name] != {'sha256': digest(data), 'records': len(lines[name])}:
                raise RefusedData(f'{folder / name}: was changed')
    except (ValueError, RecursionError, KeyError, TypeError) as error:
        raise RefusedData(f'{folder}: not an export of this tool') from error
    return lines, manifest


def import_labels(store: Store, folder: Path) -> dict[str, object]:
    """Decisions made elsewhere, under the same checks as here; all or none."""
    lines, manifest = read(folder)
    added = 0
    with store.transaction():
        for name in FILES[:-1]:
            for line in lines[name]:
                try:
                    reading, surface, review, proposal = line['reading'], line['surface'], line['review'], line['proposal']
                    known = store.db.execute('SELECT * FROM reviews WHERE id=?', (review['id'],)).fetchone()
                    if known:
                        if (known['key_reading'], known['key_surface'], known['decision'], known['label'], known['scope']) != (reading, surface, 'approved', line['label'], line['scope']):
                            raise RefusedData(f'review {review["id"]}: known as something else')
                        continue
                    here = store.db.execute('SELECT label,scope FROM approved_labels WHERE key_reading=? AND key_surface=?', (reading, surface)).fetchone()
                    if here and tuple(here) != (line['label'], line['scope']):
                        raise RefusedData(f'{reading} → {surface}: decided otherwise here, as {here["label"]}')
                    identity = store.add_proposal(reading, surface, proposal['label'], proposer=proposal['proposer'], version=proposal['proposer_version'], reason=proposal['reason'],
                                                  evidence=proposal['evidence'], origins=proposal['origins'], confidence=proposal['confidence']) if proposal else None
                    added += store.add_review(review['id'], reading, surface, 'approved', line['label'], scope=line['scope'], reviewer=review['reviewer'], reason=review['reason'],
                                              proposal=identity, created=review['created'])
                except (KeyError, TypeError) as error:
                    raise RefusedData(f'{name}: not a label') from error
    return {'name': f'labels {manifest["id"][:12]}', 'records': sum(len(lines[name]) for name in FILES[:-1]), 'added': added}
