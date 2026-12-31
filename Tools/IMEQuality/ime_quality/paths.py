"""The files of this repository that the generator reads."""
from __future__ import annotations

from pathlib import Path

from .errors import RefusedData
from .model import MAX_FILE

ROOT = Path(__file__).resolve().parents[3]


def read_limited(path: Path, limit: int = MAX_FILE) -> bytes:
    with path.open('rb') as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise RefusedData(f'{path}: larger than {limit} bytes')
    return data
