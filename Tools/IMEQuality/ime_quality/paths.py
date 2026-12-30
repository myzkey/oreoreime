"""Where the tool may read and write."""
from __future__ import annotations

import os
from pathlib import Path

from .errors import RefusedData, UnsafePath
from .model import MAX_FILE

ROOT = Path(__file__).resolve().parents[3]
DEFAULT_DATABASE = ROOT / 'build/quality/quality.sqlite3'


def _personal() -> list[Path]:
    # What applications keep about the user, the input method's own data included.
    places = [Path.home() / 'Library']
    places += [Path(os.environ[name]) for name in ('APPDATA', 'LOCALAPPDATA') if os.environ.get(name)]
    return [place.resolve() for place in places]


def _inside(path: Path, folder: Path) -> bool:
    # The usual file systems of macOS and Windows ignore case.
    parts, prefix = [p.casefold() for p in path.parts], [p.casefold() for p in folder.parts]
    return parts[:len(prefix)] == prefix


def _checked(path: Path) -> Path:
    resolved = Path(path).expanduser().resolve()
    temporary = [Path(os.environ[name]).resolve() for name in ('TMPDIR', 'TEMP', 'TMP') if os.environ.get(name)]
    if any(_inside(resolved, place) for place in _personal()) and not any(_inside(resolved, place) for place in temporary):
        raise UnsafePath(f'{resolved}: applications keep personal data here; it is neither read nor written')
    return resolved


def readable(path: Path) -> Path:
    resolved = _checked(path)
    if not resolved.is_file():
        raise RefusedData(f'{resolved}: no such file')
    return resolved


def writable(path: Path, *, new: bool = False) -> Path:
    if Path(path).expanduser().is_symlink():
        raise UnsafePath(f'{path}: a link, which could lead anywhere')
    resolved = _checked(path)
    if _inside(resolved, ROOT) and not _inside(resolved, ROOT / 'build'):
        raise UnsafePath(f'{resolved}: inside of the repository only build/ is for working data')
    if new and resolved.exists():
        raise UnsafePath(f'{resolved}: exists already and is not overwritten')
    if resolved.exists() and not resolved.is_file():
        raise UnsafePath(f'{resolved}: not a file')
    return resolved


def read_limited(path: Path, limit: int = MAX_FILE) -> bytes:
    path = readable(path)
    with path.open('rb') as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise RefusedData(f'{path}: larger than {limit} bytes')
    return data
