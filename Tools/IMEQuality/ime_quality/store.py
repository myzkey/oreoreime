"""The working database. Everything is checked here before it is written."""
from __future__ import annotations

from collections.abc import Iterable, Iterator
from contextlib import contextmanager
from datetime import datetime, timezone
import math
import os
from pathlib import Path
import sqlite3
import tempfile

from . import schema
from .errors import RefusedData, UnsafePath, WrongVersion
from .model import (DECISIONS, FINGERPRINTS, LABELS, MAX_RECORDS, MODES, NEGATIVE, SCOPES, SPLITS, STAGES, STATUSES, candidate_key, canonical, choice, digest, excluded, number, text)
from .paths import readable, writable

SEEDS = (0, (1 << 63) - 1)


def _now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec='seconds')


def file_version(path: Path) -> int:
    """Read from the header, so that a file that is not ours is never opened."""
    with readable(path).open('rb') as stream:
        header = stream.read(100)
    if len(header) < 100 or not header.startswith(b'SQLite format 3\0') or int.from_bytes(header[68:72], 'big') != schema.APPLICATION_ID:
        raise WrongVersion(f'{path}: not a database of ime-quality')
    return int.from_bytes(header[60:64], 'big')


def _statements(script: str) -> Iterator[str]:
    # executescript() would end the transaction that a migration runs in.
    pending = ''
    for line in script.splitlines(keepends=True):
        pending += line
        if sqlite3.complete_statement(pending):
            yield pending
            pending = ''
    if pending.strip():
        yield pending


class Store:
    def __init__(self, connection: sqlite3.Connection):
        self.db = connection
        self.db.row_factory = sqlite3.Row
        self.db.execute('PRAGMA foreign_keys=ON')

    # Opening ------------------------------------------------------------

    @classmethod
    def in_memory(cls) -> Store:
        store = cls(sqlite3.connect(':memory:', isolation_level=None))
        store._upgrade(0)
        return store

    @classmethod
    def create(cls, path: Path) -> Store:
        path = writable(path, new=True)
        path.parent.mkdir(parents=True, exist_ok=True)
        # Built beside its place, so that half a database is never found there.
        handle, name = tempfile.mkstemp(prefix=path.name + '.', suffix='.new', dir=path.parent)
        os.close(handle)
        try:
            store = cls(sqlite3.connect(name, isolation_level=None))
            store._upgrade(0)
            store.close()
            _place(Path(name), path)
        finally:
            Path(name).unlink(missing_ok=True)
        return cls.open(path)

    @classmethod
    def open(cls, path: Path, *, reading: bool = False) -> Store:
        path = readable(path) if reading else writable(path)
        version = file_version(path)
        if version > len(schema.MIGRATIONS):
            raise WrongVersion(f'{path}: version {version} is newer than this tool, which knows {len(schema.MIGRATIONS)}; nothing was changed')
        if version < len(schema.MIGRATIONS):
            raise WrongVersion(f'{path}: version {version} is older than {len(schema.MIGRATIONS)}; run "ime-quality migrate"')
        return cls._connect(path, reading)

    @classmethod
    def _connect(cls, path: Path, reading: bool = False) -> Store:
        return cls(sqlite3.connect(path.as_uri() + ('?mode=ro' if reading else '?mode=rw'), uri=True, isolation_level=None, timeout=10))

    @classmethod
    def migrate(cls, path: Path) -> tuple[int, int, Path | None]:
        """The versions before and after, and where the old file was kept."""
        path = writable(path)
        before, after = file_version(path), len(schema.MIGRATIONS)
        if before > after:
            raise WrongVersion(f'{path}: version {before} is newer than this tool, which knows {after}; nothing was changed')
        if before == after:
            return before, after, None
        kept = _beside(path, f'before-version-{after}')
        store = cls._connect(path)
        try:
            store.backup(kept)
            store._upgrade(before)
        finally:
            store.close()
        return before, after, kept

    def _upgrade(self, version: int) -> None:
        with self.transaction():
            for migration in schema.MIGRATIONS[version:]:
                for statement in _statements(migration):
                    self.db.execute(statement)
            if self.db.execute('PRAGMA foreign_key_check').fetchone():
                raise RefusedData('the migration would break references')
            self.db.execute(f'PRAGMA application_id={schema.APPLICATION_ID}')
            self.db.execute(f'PRAGMA user_version={len(schema.MIGRATIONS)}')

    def close(self) -> None:
        self.db.close()

    def __enter__(self) -> Store:
        return self

    def __exit__(self, *_: object) -> None:
        self.close()

    @contextmanager
    def transaction(self) -> Iterator[None]:
        """All or nothing. May be nested; the outermost one decides."""
        if self.db.in_transaction:
            yield
            return
        self.db.execute('BEGIN IMMEDIATE')
        try:
            yield
            self.db.execute('COMMIT')
        except BaseException:
            if self.db.in_transaction:
                self.db.execute('ROLLBACK')
            raise

    # Copies -------------------------------------------------------------

    def backup(self, target: Path) -> Path:
        target = writable(target, new=True)
        target.parent.mkdir(parents=True, exist_ok=True)
        handle, name = tempfile.mkstemp(prefix=target.name + '.', suffix='.new', dir=target.parent)
        os.close(handle)
        try:
            copy = sqlite3.connect(name)
            try:
                self.db.backup(copy)
                if copy.execute('PRAGMA integrity_check').fetchone()[0] != 'ok':
                    raise RefusedData('the copy is damaged; nothing was kept')
            finally:
                copy.close()
            _place(Path(name), target)
        finally:
            Path(name).unlink(missing_ok=True)
        return target

    @classmethod
    def restore(cls, source: Path, path: Path) -> Path | None:
        """Puts a backup in place, and says where the present database went."""
        source, path = readable(source), writable(path)
        if source == path:
            raise UnsafePath(f'{path}: is the database itself')
        if path.exists():
            file_version(path)
        if any(Path(str(path) + end).exists() for end in ('-journal', '-wal')):
            raise UnsafePath(f'{path}: is in use or was cut short; open it once with "ime-quality status"')
        path.parent.mkdir(parents=True, exist_ok=True)
        with cls.open(source, reading=True) as backup:
            from .validate import problems
            errors = [item for item in problems(backup) if item.severity == 'error']
            if errors:
                raise RefusedData(f'{source}: {errors[0].message}; nothing was changed')
            incoming = backup.backup(_beside(path, 'incoming'))
        kept = None
        if path.exists():
            kept = _beside(path, 'before-restore')
            _place(path, kept)
        try:
            _place(incoming, path)
        except OSError:
            if kept:
                _place(kept, path)
            raise
        return kept

    # Sources ------------------------------------------------------------

    def add_source(self, name: str, sha256: str, *, kind: str, license: str, origin: str, publishable: bool) -> tuple[int, bool]:
        choice(kind, 'kind of source', ('synthetic', 'repository', 'licensed'))
        fields = (kind, text(license, 'license'), text(origin, 'origin'), int(publishable))
        with self.transaction():
            sequence = self.db.execute('SELECT coalesce(max(sequence),0)+1 FROM sources').fetchone()[0]
            known = self.db.execute('SELECT id,kind,license,origin,publishable FROM sources WHERE name=? AND sha256=?', (text(name, 'name'), sha256)).fetchone()
            if known:
                if tuple(known)[1:] != fields:
                    raise RefusedData(f'{name}: known with other terms of use')
                self.db.execute('UPDATE sources SET sequence=? WHERE id=?', (sequence, known['id']))
                return known['id'], False
            row = self.db.execute('INSERT INTO sources(name,sha256,kind,license,origin,publishable,imported,sequence) VALUES(?,?,?,?,?,?,?,?)', (name, sha256, *fields, _now(), sequence))
            return row.lastrowid, True

    def add_record(self, source: int, record: str, item: int, *, kind: str, category: str, reading: str, surface: str, original: str, match: str | None = None) -> None:
        key = candidate_key(reading, surface)
        self.db.execute('INSERT INTO source_records VALUES(?,?,?,?,?,?,?,?,?,?,?)',
                        (source, text(record, 'id'), item, kind, text(category, 'category'), reading, surface, *key, match, original))

    # Inputs and runs ----------------------------------------------------

    def _add(self, table: str, key: str, row: dict[str, object], ignoring: tuple[str, ...] = ()) -> bool:
        """Adds a row once. The same again changes nothing; another is refused."""
        known = self.db.execute(f'SELECT * FROM {table} WHERE {key}=?', (row[key],)).fetchone()
        if known:
            different = [name for name in row if name not in ignoring and known[name] != row[name]]
            if different:
                raise RefusedData(f'{table} {row[key]}: exists with another {", ".join(different)}')
            return False
        self.db.execute(f'INSERT INTO {table}({",".join(row)}) VALUES({",".join("?" * len(row))})', tuple(row.values()))
        return True

    def add_inputs(self, source: int, inputs: Iterable[dict[str, object]]) -> int:
        """Accepted answers are records of the source, not part of the input."""
        added = 0
        with self.transaction():
            for count, item in enumerate(inputs, 1):
                if count > MAX_RECORDS:
                    raise RefusedData(f'more than {MAX_RECORDS} inputs')
                unknown = set(item) - {'id', 'reading', 'category', 'family', 'mode', 'typed_keys', 'seed', 'unfinished', 'prefix_of', 'split', 'roots'}
                if unknown:
                    raise RefusedData(f'input: unknown fields {", ".join(sorted(unknown))}')
                mode, keys, seed, parent, roots = item.get('mode'), item.get('typed_keys'), item.get('seed'), item.get('prefix_of'), item.get('roots', [])
                if not isinstance(roots, list):
                    raise RefusedData('roots: not a list')
                added += self._add('inputs', 'id', {
                    'id': text(item.get('id'), 'id'), 'reading': text(item.get('reading'), 'reading'), 'category': text(item.get('category'), 'category'),
                    'family': text(item.get('family'), 'family'), 'mode': None if mode is None else choice(mode, 'mode', MODES[1:]),
                    'typed_keys': None if keys is None else text(keys, 'typed_keys'), 'seed': None if seed is None else number(seed, 'seed', *SEEDS), 'source': source,
                    'unfinished': text(item.get('unfinished', ''), 'unfinished', empty=True), 'prefix_of': None if parent is None else text(parent, 'prefix_of'),
                    'split': choice(item.get('split'), 'split', SPLITS), 'roots': canonical([text(root, 'root') for root in roots])}, ('seed', 'source'))
        return added

    def add_manifest(self, kind: str, content: object) -> str:
        key = digest([kind, content])
        with self.transaction():
            self._add('manifests', 'hash', {'hash': key, 'kind': text(kind, 'kind'), 'content': canonical(content), 'created': _now()}, ('created',))
        return key

    def start_run(self, run: str, fingerprints: dict[str, str], *, seed: int | None = None, manifest: str | None = None) -> bool:
        """False for a run that exists; it can only go on with the same things."""
        if set(fingerprints) != set(FINGERPRINTS):
            raise RefusedData(f'fingerprints: exactly {", ".join(FINGERPRINTS)} are needed')
        row: dict[str, object] = {('commit_hash' if name == 'commit' else name): text(value, name) for name, value in fingerprints.items()}
        with self.transaction():
            return self._add('runs', 'id', {'id': text(run, 'run'), 'created': _now(), 'status': 'running', 'seed': None if seed is None else number(seed, 'seed', *SEEDS), 'manifest': manifest, **row}, ('created', 'status'))

    def finish_run(self, run: str, status: str) -> None:
        choice(status, 'status', ('finished', 'failed', 'cancelled'))
        if self.db.execute('UPDATE runs SET status=? WHERE id=?', (status, run)).rowcount != 1:
            raise RefusedData(f'run {run}: unknown')

    def continue_run(self, run: str) -> None:
        if self.db.execute("UPDATE runs SET status='running' WHERE id=?", (run,)).rowcount != 1:
            raise RefusedData(f'run {run}: unknown')

    def add_answer(self, run: str, input: str, *, observations: list[dict[str, object]], reading: str = '', unfinished: str = '', error: str | None = None) -> bool:
        """Everything that was seen for one input, or nothing of it. True when
        there is nothing left to ask again."""
        failed = error or next((str(item['error']) for item in observations if item.get('error')), None)
        with self.transaction():
            known = self.db.execute('SELECT status,attempts FROM collected WHERE run=? AND input=?', (run, input)).fetchone()
            if known and known['status'] == 'done':
                raise RefusedData(f'{run}, {input}: collected before')
            for item in observations:
                seen = {'error': str(item['error'])[:1000]} if item.get('error') else {'candidates': item['candidates'], 'milliseconds': item.get('milliseconds')}
                self.add_retrieval(run, input, item['stage'], item['mode'], item['limit'], **seen)
            self.db.execute('INSERT OR REPLACE INTO collected VALUES(?,?,?,?,?,?,?)', (run, input, 'failed' if failed else 'done', (known['attempts'] if known else 0) + 1,
                            text(reading, 'reading', empty=True), text(unfinished, 'unfinished', empty=True), failed and failed[:1000]))
        return not failed

    def add_retrieval(self, run: str, input: str, stage: str, mode: str, limit: int, *, candidates: list[dict[str, str]] | None = None,
                      milliseconds: float | None = None, error: str | None = None) -> bool:
        """The answer to one request, in order. An answer may replace an earlier
        error; anything else that is there already has to be the same."""
        choice(stage, 'stage', STAGES)
        choice(mode, 'mode', MODES)
        number(limit, 'limit', 1, 1000)
        if (candidates is None) == (error is None):
            raise RefusedData('either candidates or an error')
        if milliseconds is not None and (isinstance(milliseconds, bool) or not isinstance(milliseconds, (int, float)) or not math.isfinite(milliseconds) or milliseconds < 0):
            raise RefusedData('milliseconds: not a duration')
        rows = [(rank, item['reading'], item['surface'], *candidate_key(item['reading'], item['surface']), text(item['origin'], 'origin')) for rank, item in enumerate(candidates or [], 1)]
        # It is what the engine was asked for. The app adds dates, corrections and more.
        if len(rows) > (limit if stage in STAGES[:2] else limit + 100):
            raise RefusedData(f'{len(rows)} candidates for a limit of {limit}')
        status = STATUSES[2] if error is not None else STATUSES[0] if rows else STATUSES[1]
        with self.transaction():
            known = self.db.execute('SELECT * FROM retrievals WHERE run=? AND input=? AND stage=? AND mode=? AND retrieval_limit=?', (run, input, stage, mode, limit)).fetchone()
            if known:
                stored = [tuple(row) for row in self.db.execute('SELECT rank,reading,surface,key_reading,key_surface,origin FROM observations WHERE retrieval=? ORDER BY rank', (known['id'],))]
                if known['status'] == status and stored == rows:
                    return False
                if known['status'] != 'error':
                    raise RefusedData(f'{run}, {input}, {stage}, {mode}, {limit}: observed before with another result')
                self.db.execute('DELETE FROM retrievals WHERE id=?', (known['id'],))
            retrieval = self.db.execute('INSERT INTO retrievals(run,input,stage,mode,retrieval_limit,status,returned,milliseconds,error) VALUES(?,?,?,?,?,?,?,?,?)',
                                        (run, input, stage, mode, limit, status, len(rows), milliseconds, None if error is None else text(error, 'error'))).lastrowid
            self.db.executemany('INSERT INTO observations VALUES(?,?,?,?,?,?,?)', [(retrieval, *row) for row in rows])
        return True

    # Labels -------------------------------------------------------------

    def add_proposal(self, reading: str, surface: str, label: str, *, proposer: str, version: str, reason: str, evidence: dict[str, object] | None = None, origins: str = '', confidence: float | None = None) -> str:
        key = candidate_key(reading, surface)
        if confidence is not None and (isinstance(confidence, bool) or not isinstance(confidence, (int, float)) or not 0 <= confidence <= 1):
            raise RefusedData('confidence: not from 0 to 1')
        row = {'key_reading': key[0], 'key_surface': key[1], 'label': choice(label, 'label', LABELS), 'proposer': text(proposer, 'proposer'),
               'proposer_version': text(version, 'version'), 'reason': text(reason, 'reason'), 'evidence': canonical(evidence or {}), 'origins': text(origins, 'origins', empty=True), 'confidence': confidence}
        identity = digest(row)
        with self.transaction():
            self._add('proposals', 'id', {'id': identity, **row, 'created': _now()}, ('created',))
        return identity

    def add_review(self, review: str, reading: str, surface: str, decision: str, label: str | None, *, reviewer: str, reason: str, proposal: str | None = None,
                   scope: str | None = None, created: str | None = None) -> bool:
        """`review` is chosen by the caller, so that sending it twice adds it once."""
        key = candidate_key(reading, surface)
        choice(decision, 'decision', DECISIONS)
        if (decision in ('withdrawn', 'abstained')) != (label is None):
            raise RefusedData('a label is needed, except to withdraw or to abstain')
        if scope is not None and (choice(scope, 'scope', SCOPES), decision, label in NEGATIVE)[1:] != ('approved', True):
            raise RefusedData('a scope is only for a negative label that is approved')
        if label is not None:
            choice(label, 'label', LABELS)
        if '@' in text(reviewer, 'reviewer'):
            raise RefusedData('reviewer: a short name, not an address')
        with self.transaction():
            if proposal is not None:
                row = self.db.execute('SELECT key_reading,key_surface FROM proposals WHERE id=?', (proposal,)).fetchone()
                if row is None or tuple(row) != key:
                    raise RefusedData('the proposal is unknown or about another candidate')
            if decision == 'approved' and label in NEGATIVE:
                if against := self.protection(*key):
                    raise RefusedData(f'{key[0]} → {key[1]}: {against}')
            if decision == 'approved' and label in ('valid', 'valid_variant'):
                for rule in self.db.execute("SELECT key_reading,key_surface,match,record FROM current_records WHERE kind='excluded'"):
                    if excluded(tuple(rule)[:3], *key):
                        raise RefusedData(f'{key[0]} → {key[1]}: excluded by {rule["record"]}; change that first')
            if decision == 'abstained' and self.approved(*key):
                raise RefusedData(f'{key[0]} → {key[1]}: approved already; withdraw that first')
            return self._add('reviews', 'id', {'id': text(review, 'id'), 'key_reading': key[0], 'key_surface': key[1], 'decision': decision, 'label': label, 'scope': scope,
                                               'proposal': proposal, 'reviewer': reviewer, 'reason': text(reason, 'reason'), 'created': text(created, 'created') if created else _now()}, ('created',))

    def protection(self, reading: str, surface: str) -> str | None:
        """Why a candidate may not be taken away."""
        row = self.db.execute("SELECT kind,name,record FROM current_records WHERE key_reading=? AND key_surface=? AND kind<>'excluded' ORDER BY kind LIMIT 1", (reading, surface)).fetchone()
        return row and f'{"set aside" if row["kind"] == "held" else "accepted"} by {row["name"]}, {row["record"]}'

    def approved(self, reading: str, surface: str) -> str | None:
        row = self.db.execute('SELECT label FROM approved_labels WHERE key_reading=? AND key_surface=?', candidate_key(reading, surface)).fetchone()
        return row and row['label']

    def counts(self) -> dict[str, int]:
        return {table: self.db.execute(f'SELECT count(*) FROM {table}').fetchone()[0]
                for table in ('sources', 'source_records', 'inputs', 'runs', 'collected', 'retrievals', 'observations', 'proposals', 'reviews', 'approved_labels', 'manifests')}


def _beside(path: Path, purpose: str) -> Path:
    stamp = datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S%f')
    return path.with_name(f'{path.stem}.{purpose}-{stamp}{path.suffix}')


def _place(source: Path, target: Path) -> None:
    """Moves a finished file to a name that nothing has yet."""
    if target.exists():
        raise UnsafePath(f'{target}: exists already and is not overwritten')
    os.replace(source, target)
