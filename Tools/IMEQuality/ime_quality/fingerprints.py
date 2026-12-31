"""What a result depends on. Everything is read whole: an engine is a few
gigabytes, which takes seconds."""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
import subprocess

from .errors import RefusedData
from .model import digest
from .paths import ROOT
from .probe import BINARY, ENGINE, ProbeFailed

_LOOKUPS = ('Data/postal-codes.tsv', 'Data/loanwords.tsv')
_PACKAGES = 'import importlib.metadata as m, json, sys; print(json.dumps([sys.version, sorted((d.metadata["Name"], d.version) for d in m.distributions())]))'


def _file(path: Path) -> str:
    try:
        with path.open('rb') as stream:
            return hashlib.file_digest(stream, 'sha256').hexdigest()
    except OSError as error:
        raise ProbeFailed(f'the engine is not complete: {error}') from error


def _folder(folder: Path) -> dict[str, str]:
    files = {path.relative_to(folder).as_posix(): _file(path) for path in sorted(folder.rglob('*')) if path.is_file() and 'Licenses' not in path.parts}
    if not files:
        raise ProbeFailed(f'{folder}: nothing of the engine is there')
    return files


def _output(*command: str | Path) -> str:
    try:
        return subprocess.run([str(part) for part in command], cwd=ROOT, capture_output=True, text=True, check=True, timeout=60).stdout
    except (OSError, subprocess.SubprocessError) as error:
        raise ProbeFailed(f'{Path(command[0]).name} did not say what it is') from error


def commit() -> str:
    changed = _output('git', 'diff', 'HEAD', '--', 'Packages', 'Tools', 'Data', 'Package.swift')
    return _output('git', 'rev-parse', 'HEAD').strip() + (f'+{digest(changed.encode())[:16]}' if changed else '')


def engine(configuration_file: Path = ENGINE) -> tuple[dict[str, str], dict[str, object]]:
    """One hash for each part, and what they were made of, without any path of
    this computer."""
    try:
        runtime = json.loads(configuration_file.read_text())
        arguments = runtime['arguments']
        worker, search, configuration = Path(arguments[0]), Path(arguments[arguments.index('--worker') + 1]), Path(arguments[arguments.index('--configuration') + 1])
        profile = json.loads(configuration.read_text())
        base = profile['base_arguments']
        folders = {'dictionary': Path(profile['dictionary']), 'orthography': Path(profile['orthography_model'])}
        folders |= {name.strip('-'): Path(base[base.index(name) + 1]).parent for name in ('--context-model', '--word-model', '--content-word-model')}
        model = Path(profile['model'])
    except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
        raise ProbeFailed(f'{configuration_file}: not a configuration that can be told apart') from error
    program = {'probe': _file(BINARY), 'search': _file(search), 'packages': digest(json.loads(_output(runtime['executable'], '-c', _PACKAGES))),
               **{path.name: _file(path) for path in sorted(worker.parent.glob('*.py'))}}
    data = {name: _folder(folder) for name, folder in folders.items()} | {name: _file(ROOT / name) for name in _LOOKUPS}
    named = lambda value: {key: named(item) for key, item in value.items()} if isinstance(value, dict) else [named(item) for item in value] if isinstance(value, list) \
        else '/'.join(Path(value).parts[-2:]) if isinstance(value, str) and value.startswith('/') else value
    parts = {'engine': program, 'model': _folder(model), 'dictionary': data, 'profile': named(profile)}
    return {name: digest(value) for name, value in parts.items()}, parts


def difference(one: dict[str, str], other: dict[str, str]) -> str:
    names = [name for name in one if one[name] != other[name]]
    if not names:
        raise RefusedData('nothing is different')
    return ', '.join(names)
