"""Puts many inputs through the probe and keeps what was seen, input by input."""
from __future__ import annotations

from collections.abc import Callable
import contextlib
from dataclasses import dataclass
import os
from pathlib import Path
import queue
import threading
import time

from .errors import QualityError, RefusedData
from .model import FINGERPRINTS, MODES, SPLITS, STAGES, choice, digest, number
from .probe import Probe, ProbeFailed
from .store import Store

#: So many failures in a row are no accident of single inputs.
GIVE_UP_AFTER = 5


@dataclass(frozen=True)
class Options:
    limit: int = 100
    stages: tuple[str, ...] = STAGES
    modes: tuple[str, ...] = MODES
    splits: tuple[str, ...] = SPLITS
    retries: int = 2
    timeout: float = 60
    jobs: int = 1

    def __post_init__(self) -> None:
        number(self.limit, 'limit', 1, 100)
        number(self.retries, 'retries', 0, 10)
        # Each has an engine of its own in memory.
        number(self.jobs, 'jobs', 1, 4)
        for value, allowed in ((self.stages, STAGES), (self.modes, MODES), (self.splits, SPLITS)):
            if not value:
                raise RefusedData('nothing to look at')
            for item in value:
                choice(item, 'option', allowed)

    @property
    def shaping(self) -> dict[str, object]:
        """What changes the result; how it is gone about does not."""
        return {'limit': self.limit, 'stages': sorted(set(self.stages)), 'modes': sorted(set(self.modes)), 'splits': sorted(set(self.splits))}


class Stopped(QualityError):
    """The run stopped before its end and can go on later."""
    exit_code = 6


@contextlib.contextmanager
def _alone(database: Path):
    """One collector for one database: two would undo each other's order."""
    import fcntl  # The probe only exists for macOS, so this does too.
    path = database.with_name(database.name + '.lock')
    descriptor = os.open(path, os.O_CREAT | os.O_RDWR, 0o600)
    try:
        try:
            fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            raise RefusedData(f'{database}: something else is collecting into it') from error
        yield
    finally:
        os.close(descriptor)


def open_run(store: Store, fingerprints: dict[str, str], *, resume: bool, again: bool, seed: int | None, manifest: str) -> str:
    """A new run, or the one to go on with. Only ever with the same things."""
    base = 'run-' + digest({name: fingerprints[name] for name in FINGERPRINTS})[:12]
    same = [row['id'] for row in store.db.execute('SELECT id FROM runs WHERE id=? OR id GLOB ? ORDER BY created,rowid', (base, base + '-[0-9]*'))]
    if resume:
        if not same:
            last = store.db.execute('SELECT * FROM runs ORDER BY rowid DESC LIMIT 1').fetchone()
            if last is None:
                raise RefusedData('there is no run to go on with')
            changed = [name for name in FINGERPRINTS if last['commit_hash' if name == 'commit' else name] != fingerprints[name]]
            raise RefusedData(f'{last["id"]} cannot go on: {", ".join(changed)} changed since; start a new run without --resume')
        store.continue_run(same[-1])
        return same[-1]
    if same and not again:
        raise RefusedData(f'{same[-1]} exists with the same engine, input and options; use --resume to go on with it, or --again to do it once more')
    run = base if not same else f'{base}-{len(same) + 1}'
    store.start_run(run, fingerprints, seed=seed, manifest=manifest)
    return run


def collect(store: Store, run: str, inputs: list[dict[str, object]], options: Options, probe: Callable[[], Probe], *, progress: Callable[[int, int, int], None] = lambda *_: None) -> dict[str, int]:
    """Asks for what is not there yet. Ends the run, one way or another."""
    done = {row['input'] for row in store.db.execute("SELECT input FROM collected WHERE run=? AND status='done'", (run,))}
    waiting: queue.SimpleQueue[dict[str, object]] = queue.SimpleQueue()
    todo = [item for item in inputs if item['id'] not in done]
    for item in todo:
        waiting.put(item)
    # Bounded, so that nothing piles up when writing is slower than asking.
    answers: queue.Queue[tuple[dict[str, object], dict[str, object] | None, str | None] | BaseException | None] = queue.Queue(maxsize=8)
    stop, probes, lock = threading.Event(), set(), threading.Lock()

    def ask(current: list[Probe], item: dict[str, object]) -> dict[str, object]:
        if not current:
            started = probe()
            with lock:
                probes.add(started)
            current.append(started)
        typed = {'keys': item['typed_keys']} if item['typed_keys'] is not None else {'reading': item['reading']}
        return current[0].ask(str(item['id']), **typed, modes=options.modes, limit=options.limit)

    def put(value: object) -> None:
        while not stop.is_set():
            try:
                answers.put(value, timeout=0.2)
                return
            except queue.Full:
                pass

    def work() -> None:
        current: list[Probe] = []
        try:
            while not stop.is_set():
                try:
                    item = waiting.get_nowait()
                except queue.Empty:
                    break
                answer, error = None, None
                for _ in range(options.retries + 1):
                    try:
                        answer, error = ask(current, item), None
                    except ProbeFailed as failure:
                        # The probe is gone with it; the next attempt gets a new one.
                        error = str(failure)
                        current.clear()
                    if stop.is_set():
                        return
                    if error is None and not any(seen.get('error') for seen in answer['observations']):
                        break
                put((item, answer, error))
        except BaseException as failure:
            put(failure)
        finally:
            for started in current:
                started.close()
            put(None)

    threads = [threading.Thread(target=work, daemon=True) for _ in range(min(options.jobs, max(1, len(todo))))]
    count = failed = row = 0
    status = 'failed'
    try:
        for thread in threads:
            thread.start()
        running = len(threads)
        while running:
            value = answers.get()
            if value is None:
                running -= 1
                continue
            if isinstance(value, BaseException):
                raise value
            item, answer, error = value
            answer = answer if error is None else {'observations': [], 'reading': '', 'unfinished': ''}
            if (answer['reading'], answer['unfinished']) != (item['reading'], item['unfinished']) and not (error or answer.get('error')):
                raise RefusedData(f'{item["id"]}: the app read {answer["reading"]!r} and {answer["unfinished"]!r} instead of {item["reading"]!r} and {item["unfinished"]!r}')
            observations = [seen for seen in answer['observations'] if seen['stage'] in options.stages]
            fine = store.add_answer(run, str(item['id']), observations=observations, reading=answer['reading'], unfinished=answer['unfinished'], error=error or answer.get('error'))
            count, failed, row = count + 1, failed + (not fine), 0 if fine else row + 1
            progress(count, len(todo), failed)
            if row >= GIVE_UP_AFTER:
                raise Stopped(f'{run}: {row} inputs in a row failed, the last with "{error or answer.get("error") or "an error of the engine"}"; go on with --resume')
        status = 'finished'
    except KeyboardInterrupt:
        status = 'cancelled'
        raise
    finally:
        stop.set()
        with lock:
            left = list(probes)
        for started in left:
            started.close()
        for thread in threads:
            thread.join(timeout=15)
        store.finish_run(run, status)
    return {'asked': count, 'failed': failed, 'known': len(done)}


class Progress:
    """A line every ten seconds, for whoever waits."""

    def __init__(self, write: Callable[[str], None]):
        self.write, self.started, self.last = write, time.monotonic(), time.monotonic()

    def __call__(self, count: int, total: int, failed: int) -> None:
        now = time.monotonic()
        if now - self.last >= 10 or count == total:
            self.last = now
            left = (now - self.started) / count * (total - count)
            self.write(f'{count}/{total}, {failed} failed, about {left / 60:.0f} minutes left')


def summary(store: Store, run: str) -> dict[str, object]:
    query = lambda sql, *values: store.db.execute(sql, values).fetchall()
    found = query('SELECT * FROM runs WHERE id=?', run)
    if not found:
        raise RefusedData(f'run {run}: unknown')
    unique = '''SELECT DISTINCT key_reading,key_surface FROM observations JOIN retrievals ON id=retrieval WHERE run=?'''
    open_ones = f'''SELECT count(*) FROM ({unique}) AS seen WHERE NOT EXISTS (SELECT 1 FROM approved_labels WHERE key_reading=seen.key_reading AND key_surface=seen.key_surface)
                    AND NOT EXISTS (SELECT 1 FROM current_records WHERE key_reading=seen.key_reading AND key_surface=seen.key_surface)'''
    places = query('''SELECT mode,stage,retrieval_limit,count(*) AS requests,sum(status='empty') AS empty,sum(status='error') AS errors,sum(returned) AS candidates,avg(milliseconds) AS milliseconds
                      FROM retrievals WHERE run=? GROUP BY mode,stage,retrieval_limit ORDER BY mode,stage,retrieval_limit''', run)
    ranks = query('''SELECT CASE WHEN rank=1 THEN '1' WHEN rank<=8 THEN '2-8' WHEN rank<=30 THEN '9-30' ELSE '31-' END AS place,count(DISTINCT key_reading||char(0)||key_surface) AS different
                     FROM observations JOIN retrievals ON id=retrieval WHERE run=? AND stage='presented' GROUP BY place ORDER BY min(rank)''', run)
    categories = query('''SELECT category,count(*) AS inputs,sum(status='failed') AS failed,sum(prefix_of IS NOT NULL) AS beginnings FROM collected JOIN inputs ON inputs.id=input WHERE run=? GROUP BY category ORDER BY category''', run)
    return {'run': run, 'status': found[0]['status'], 'inputs': sum(row['inputs'] for row in categories), 'failed': sum(row['failed'] for row in categories),
            'nothing_to_ask': query('SELECT count(*) FROM collected WHERE run=? AND status=\'done\' AND NOT EXISTS (SELECT 1 FROM retrievals WHERE retrievals.run=collected.run AND retrievals.input=collected.input)', run)[0][0],
            'different_candidates': query(f'SELECT count(*) FROM ({unique})', run)[0][0], 'unclassified': query(open_ones, run)[0][0],
            'requests': [dict(row) for row in places], 'presented_by_rank': {row['place']: row['different'] for row in ranks}, 'categories': [dict(row) for row in categories],
            'errors': {row[0]: row[1] for row in query('SELECT error,count(*) FROM collected WHERE run=? AND error IS NOT NULL GROUP BY error ORDER BY count(*) DESC LIMIT 20', run)}}
