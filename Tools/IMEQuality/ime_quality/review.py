"""Decisions by people about proposals, one by one or as a table."""
from __future__ import annotations

from collections.abc import Callable
import csv
import io
import json
from pathlib import Path

from .classify import queue
from .errors import RefusedData
from .importers import _decoded
from .model import LABELS, NEGATIVE, SCOPES, choice, digest
from .paths import read_limited, writable
from .store import Store

#: What is written in the first column of a table; nothing means: not now.
ANSWERS = {'approve': 'approved', 'relabel': 'approved', 'reject': 'rejected', 'abstain': 'abstained'}
COLUMNS = ['decision', 'label', 'scope', 'reason', 'reading', 'surface', 'proposed', 'because', 'evidence', 'right', 'rank', 'inputs', 'seen_in', 'input_kinds', 'proposal', 'after']


def last(store: Store, reading: str, surface: str) -> str:
    row = store.db.execute('SELECT id FROM reviews WHERE key_reading=? AND key_surface=? ORDER BY sequence DESC LIMIT 1', (reading, surface)).fetchone()
    return row['id'] if row else ''


def waiting(store: Store, run: str, *, status: str = 'pending', sort: str = 'impact', label: str | None = None, reason: str | None = None, limit: int = 50) -> list[dict[str, object]]:
    """Proposals to decide about, with what helps to do so."""
    rows = queue(store, run, label=label, reason=reason, limit=limit, status=status)
    if sort == 'reading':
        rows.sort(key=lambda row: (row['reading'], row['label'], row['rank'] or 9999, row['surface']))
    for row in rows:
        key = (row['reading'], row['surface'])
        right = store.db.execute("SELECT DISTINCT key_surface FROM current_records WHERE key_reading=? AND kind IN ('accepted','variant') ORDER BY source,record,item LIMIT 5", key[:1])
        row['right'] = [item[0] for item in right]
        places = store.db.execute('''SELECT DISTINCT stage,retrievals.mode,category FROM observations JOIN retrievals ON retrievals.id=retrieval JOIN inputs ON inputs.id=input
                                     WHERE run=? AND key_reading=? AND key_surface=? ORDER BY 1,2,3''', (run, *key)).fetchall()
        row['seen_in'] = sorted({f'{place["mode"]}/{place["stage"]}' for place in places})
        row['input_kinds'] = sorted({place['category'] for place in places})
        row['after'] = last(store, *key)
    return rows


def decide(store: Store, row: dict[str, object], answer: str, *, reviewer: str, label: str | None = None, scope: str | None = None, reason: str = '') -> bool:
    """Notes one answer. Refused if anything was decided since the row was read;
    the same answer to the same row counts once."""
    decision = ANSWERS[choice(answer, 'decision', tuple(ANSWERS))]
    reading, surface = str(row['reading']), str(row['surface'])
    proposal = store.db.execute('SELECT * FROM proposals WHERE id=?', (row['proposal'],)).fetchone()
    if proposal is None or (proposal['key_reading'], proposal['key_surface'], proposal['label']) != (reading, surface, row['label']):
        raise RefusedData(f'{reading} → {surface}: not as it was proposed')
    if answer == 'relabel':
        if label is None or label == proposal['label']:
            raise RefusedData(f'{reading} → {surface}: relabel needs another label')
    elif label not in (None, proposal['label']):
        raise RefusedData(f'{reading} → {surface}: {answer} goes with the proposed label; use relabel for {label}')
    if answer != 'approve' and not reason:
        raise RefusedData(f'{reading} → {surface}: {answer} needs a reason')
    given = None if decision == 'abstained' else label or proposal['label']
    if scope is not None and (decision != 'approved' or given not in NEGATIVE):
        raise RefusedData(f'{reading} → {surface}: a scope is only for {" and ".join(NEGATIVE)}')
    fields = {'reading': reading, 'surface': surface, 'decision': decision, 'label': given, 'scope': scope, 'reviewer': reviewer, 'reason': reason or f'as proposed: {proposal["reason"]}', 'proposal': proposal['id']}
    identity = 'review-' + digest([fields, row['after']])[:24]
    if not store.db.execute('SELECT 1 FROM reviews WHERE id=?', (identity,)).fetchone():
        if last(store, reading, surface) != row['after']:
            raise RefusedData(f'{reading} → {surface}: somebody decided about it in the meantime')
        current = store.db.execute('SELECT id FROM current_proposals WHERE key_reading=? AND key_surface=? AND proposer=?', (reading, surface, proposal['proposer'])).fetchone()
        if current['id'] != proposal['id']:
            raise RefusedData(f'{reading} → {surface}: there is a newer proposal')
    return store.add_review(identity, reading, surface, decision, given, scope=scope, reviewer=reviewer, reason=str(fields['reason']), proposal=proposal['id'])


def withdraw(store: Store, review: str, *, reviewer: str, reason: str) -> None:
    """Takes back the newest decision about a candidate; the history stays."""
    row = store.db.execute('SELECT * FROM reviews WHERE id=?', (review,)).fetchone()
    if row is None:
        raise RefusedData(f'review {review}: unknown')
    if last(store, row['key_reading'], row['key_surface']) != review or row['decision'] == 'withdrawn':
        raise RefusedData(f'review {review}: not the newest decision about {row["key_reading"]} → {row["key_surface"]}')
    store.add_review('withdrawal-' + digest(review)[:24], row['key_reading'], row['key_surface'], 'withdrawn', None, reviewer=reviewer, reason=reason)


def history(store: Store, reading: str | None = None, surface: str | None = None, limit: int = 50) -> list[dict[str, object]]:
    rows = store.db.execute('''SELECT sequence,reviews.id,reviews.key_reading AS reading,reviews.key_surface AS surface,decision,reviews.label,scope,reviewer,reviews.reason,reviews.created,proposer,proposer_version
                               FROM reviews LEFT JOIN proposals ON proposals.id=proposal WHERE (? IS NULL OR reviews.key_reading=?) AND (? IS NULL OR reviews.key_surface=?)
                               ORDER BY sequence DESC LIMIT ?''', (reading, reading, surface, surface, limit))
    return [dict(row) for row in rows]


# A table ----------------------------------------------------------------

def _readable(evidence: str) -> str:
    return '; '.join(f'{name}: {value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)}' for name, value in json.loads(evidence).items())


def write_table(path: Path, rows: list[dict[str, object]]) -> None:
    path = writable(path, new=True)
    stream = io.StringIO()
    table = csv.writer(stream, delimiter='\t', lineterminator='\n')
    table.writerow(COLUMNS)
    for row in rows:
        shown = {**row, 'proposed': row['label'], 'because': row['reason'], 'label': '', 'reason': '', 'evidence': _readable(str(row['evidence'])), 'right': ' / '.join(row['right']), 'seen_in': ' '.join(row['seen_in']),
                 'input_kinds': ' '.join(row['input_kinds']), 'rank': row['rank'] or ''}
        table.writerow([shown.get(name, '') for name in COLUMNS])
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(stream.getvalue(), encoding='utf-8')


def read_table(store: Store, path: Path, reviewer: str) -> dict[str, int]:
    """All of the filled-in rows, or none if one of them cannot be taken."""
    try:
        rows = list(csv.reader(io.StringIO(_decoded(read_limited(path)).removeprefix('\ufeff'), newline=''), delimiter='\t', strict=True))
    except csv.Error as error:
        raise RefusedData(f'{path}: not a table: {error}') from error
    if not rows or rows[0] != COLUMNS:
        raise RefusedData(f'{path}: not a table written by review --write')
    counts = {'added': 0, 'known': 0, 'empty': 0}
    seen: set[tuple[str, str]] = set()
    with store.transaction():
        for line, cells in enumerate(rows[1:], 2):
            if len(cells) != len(COLUMNS):
                raise RefusedData(f'line {line}: {len(cells)} columns')
            row = dict(zip(COLUMNS, cells))
            answer = row['decision'].strip()
            if not answer:
                if row['label'] or row['scope'] or row['reason']:
                    raise RefusedData(f'line {line}: filled in, but without a decision')
                counts['empty'] += 1
                continue
            key = (row['reading'], row['surface'])
            if key in seen:
                raise RefusedData(f'line {line}: {key[0]} → {key[1]} is there twice')
            seen.add(key)
            try:
                added = decide(store, {**row, 'label': row['proposed']}, answer, reviewer=reviewer, label=row['label'].strip() or None, scope=row['scope'].strip() or None, reason=row['reason'].strip())
            except RefusedData as error:
                raise RefusedData(f'line {line}: {error}; nothing was taken over') from error
            counts['added' if added else 'known'] += 1
    return counts


# One by one -------------------------------------------------------------

_KEYS = 'a approve  l other label  r reject  u unsure  s skip  z undo  q quit'


def one_by_one(store: Store, rows: list[dict[str, object]], *, reviewer: str, scope: str | None, ask: Callable[[str], str], say: Callable[[str], None]) -> dict[str, int]:
    counts = {'decided': 0, 'skipped': 0, 'undone': 0}
    done: list[tuple[int, str]] = []
    index = 0

    def chosen(prompt: str, choices: tuple[str, ...], empty: str | None = None) -> str | None:
        while True:
            answer = ask(f'{prompt} [{", ".join(f"{number} {name}" for number, name in enumerate(choices, 1))}] ').strip()
            if not answer:
                return empty
            if answer in choices:
                return answer
            if answer.isdecimal() and 1 <= int(answer) <= len(choices):
                return choices[int(answer) - 1]

    def limits(label: str) -> str | None:
        return (scope or chosen('where? empty: not decided yet', SCOPES)) if label in NEGATIVE else None

    while index < len(rows):
        row = rows[index]
        say(f'\n{index + 1}/{len(rows)}  {row["reading"]} → {row["surface"]}\n  proposed: {row["label"]} ({row["reason"]}) {_readable(str(row["evidence"]))}\n'
            f'  known to be right: {" / ".join(row["right"]) or "-"}\n  best rank {row["rank"] or "-"}, {row["inputs"]} inputs ({", ".join(row["input_kinds"])}), {", ".join(row["seen_in"])}')
        try:
            answer = ask(f'{_KEYS} > ').strip()
            if answer == 'q':
                break
            if answer == 's':
                counts['skipped'] += 1
                index += 1
                continue
            if answer == 'z':
                if not done:
                    say('  nothing to undo')
                    continue
                index, review = done.pop()
                withdraw(store, review, reviewer=reviewer, reason='undone at once')
                rows[index]['after'] = last(store, str(rows[index]['reading']), str(rows[index]['surface']))
                counts['decided'] -= 1
                counts['undone'] += 1
                continue
            if answer == 'a':
                decide(store, row, 'approve', reviewer=reviewer, scope=limits(str(row['label'])))
            elif answer == 'l':
                label = chosen('label?', tuple(name for name in LABELS if name != row['label']))
                if label is None:
                    continue
                decide(store, row, 'relabel', reviewer=reviewer, label=label, scope=limits(label), reason=ask('reason? ').strip())
            elif answer in ('r', 'u'):
                decide(store, row, 'reject' if answer == 'r' else 'abstain', reviewer=reviewer, reason=ask('reason? ').strip())
            else:
                continue
        except EOFError:
            break
        except RefusedData as error:
            say(f'  not taken: {error}')
            continue
        done.append((index, last(store, str(row['reading']), str(row['surface']))))
        counts['decided'] += 1
        index += 1
    return counts
