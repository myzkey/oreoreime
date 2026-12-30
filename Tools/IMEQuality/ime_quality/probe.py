"""Talks to Tools/QualityProbe, which puts input through the parts of the app."""
from __future__ import annotations

from collections.abc import Sequence
import json
import os
from pathlib import Path
import queue
import subprocess
import threading

from .errors import QualityError
from .model import MODES, STAGES, choice, number, text
from .paths import ROOT

PROTOCOL = 1
BINARY = ROOT / '.build/release/QualityProbe'
ENGINE = ROOT / 'build/engine/EngineRuntime.json'
_MAX_LINE = 16 << 20


class ProbeFailed(QualityError):
    """The probe is missing, ended, or answered something else."""
    exit_code = 6


class Probe:
    """One process for any number of inputs. After a failure it is gone: make a
    new one, so that no late answer is taken for another input's."""

    def __init__(self, command: Sequence[str | Path] | None = None, *, engine: Path = ENGINE, timeout: float = 60, recorded: Path | None = None):
        if command is None:
            if not BINARY.is_file():
                raise ProbeFailed(f'{BINARY}: not built; run "swift build -c release --product QualityProbe"')
            if recorded is None and not engine.is_file():
                raise ProbeFailed(f'{engine}: no engine is configured')
            # An answer of the engine that takes too long is noted as such by the probe.
            command = [BINARY, '--data', ROOT / 'Data', '--timeout', str(max(1, timeout / 3)), *(['--recorded', recorded] if recorded else [])]
        self.timeout = timeout
        self._lines: queue.Queue[bytes | None] = queue.Queue()
        try:
            self._process = subprocess.Popen([str(part) for part in command], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                             env={**os.environ, 'OREOREIME_ENGINE_CONFIG': str(engine)})
        except OSError as error:
            raise ProbeFailed(f'the probe did not start: {error}') from error
        self._reader = threading.Thread(target=self._read, daemon=True)
        self._reader.start()
        try:
            self.greeting = self._next(timeout)
            if self.greeting.get('protocol') != PROTOCOL:
                raise ProbeFailed(f'the probe speaks version {self.greeting.get("protocol")!r}, not {PROTOCOL}; build it again')
        except BaseException:
            self.close()
            raise

    def _read(self) -> None:
        with self._process.stdout as stream:
            while line := stream.readline(_MAX_LINE):
                self._lines.put(line)
                if not line.endswith(b'\n'):
                    break
        self._lines.put(None)

    def _next(self, timeout: float) -> dict[str, object]:
        try:
            line = self._lines.get(timeout=timeout)
        except queue.Empty:
            raise ProbeFailed(f'no answer within {timeout:g} seconds') from None
        try:
            if line is None or not line.endswith(b'\n'):
                raise ProbeFailed('the probe ended')
            value = json.loads(line)
        except (ValueError, RecursionError) as error:
            raise ProbeFailed('the probe answered something else than JSON') from error
        if not isinstance(value, dict):
            raise ProbeFailed('the probe answered something else than an object')
        return value

    def _send(self, value: object) -> None:
        try:
            self._process.stdin.write(json.dumps(value, ensure_ascii=False).encode() + b'\n')
            self._process.stdin.flush()
        except (OSError, ValueError) as error:
            raise ProbeFailed('the probe ended') from error

    def ask(self, identity: str, *, reading: str | None = None, keys: str | None = None, modes: Sequence[str] = MODES, limit: int = 100) -> dict[str, object]:
        """What was seen for one input; the answer has an 'error' if it could not be used."""
        request = {'id': text(identity, 'id'), 'modes': [choice(mode, 'mode', MODES) for mode in modes], 'limit': number(limit, 'limit', 1, 100)}
        request |= {name: text(value, name) for name, value in (('reading', reading), ('keys', keys)) if value is not None}
        try:
            self._send(request)
            answer = self._next(self.timeout)
            if answer.get('id') != identity:
                raise ProbeFailed('the probe answered another input')
            _check(answer)
        except BaseException as error:
            # Also when the user interrupts: what is under way ends here.
            self.close()
            if isinstance(error, (KeyError, TypeError, AttributeError)):
                raise ProbeFailed('the probe left something out') from error
            if isinstance(error, QualityError) and not isinstance(error, ProbeFailed):
                raise ProbeFailed(f'the probe answered with {error}') from error
            raise
        return answer

    def close(self) -> None:
        """Ends with its input; made to end when it does not."""
        for attempt in (self._process.stdin.close, self._process.terminate, self._process.kill):
            try:
                attempt()
            except OSError:
                pass
            try:
                self._process.wait(timeout=2)
                break
            except subprocess.TimeoutExpired:
                continue
        self._reader.join(timeout=2)

    def __enter__(self) -> Probe:
        return self

    def __exit__(self, *_: object) -> None:
        self.close()


def _check(answer: dict[str, object]) -> None:
    seen = set()
    for item in answer['observations']:
        limit = number(item['limit'], 'limit', 1, 100)
        key = (choice(item['stage'], 'stage', STAGES), choice(item['mode'], 'mode', MODES), limit)
        if key in seen:
            raise ProbeFailed(f'the probe answered twice for {", ".join(map(str, key))}')
        seen.add(key)
        for candidate in item['candidates']:
            for name in ('reading', 'surface', 'origin'):
                text(candidate[name], name)
