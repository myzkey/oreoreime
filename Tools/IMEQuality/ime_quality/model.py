"""What the generator shares with the app: readings, and texts that may be stored."""
from __future__ import annotations

import hashlib
import json
import unicodedata

from .errors import RefusedData

MAX_TEXT = 1_000
MAX_FILE = 64 << 20
MAX_RECORDS = 1_000_000


def _kana(character: str) -> str:
    if character in 'ヵヶ':
        return 'か' if character == 'ヵ' else 'け'
    if 'ァ' <= character <= 'ヴ' or character in 'ヽヾ':
        return chr(ord(character) - 0x60)
    if 'ヷ' <= character <= 'ヺ':
        return 'わゐゑを'[ord(character) - ord('ヷ')] + '\u3099'
    if character in 'ゟヿ':
        return 'より' if character == 'ゟ' else 'こと'
    if '｡' <= character <= 'ﾟ':
        return ''.join(map(_kana, unicodedata.normalize('NFKC', character)))
    return character


def text(value: object, field: str, *, empty: bool = False) -> str:
    """A single line as it was written; nothing is repaired silently."""
    if not isinstance(value, str):
        raise RefusedData(f'{field}: not a text')
    if not value and not empty:
        raise RefusedData(f'{field}: empty')
    if len(value) > MAX_TEXT:
        raise RefusedData(f'{field}: longer than {MAX_TEXT} characters')
    for character in value:
        # Line breaks, control characters, lone surrogates; joiners in emoji are fine.
        if unicodedata.category(character) in ('Cc', 'Cs', 'Zl', 'Zp'):
            raise RefusedData(f'{field}: contains U+{ord(character):04X}')
    return value


def number(value: object, field: str, low: int, high: int) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or not low <= value <= high:
        raise RefusedData(f'{field}: not a whole number from {low} to {high}')
    return value


def normalized_reading(value: str) -> str:
    """As CandidateKey in Domain/Models.swift; both are tested with the same cases."""
    value = unicodedata.normalize('NFC', value)
    return unicodedata.normalize('NFC', ''.join(map(_kana, value)))


def canonical(value: object) -> str:
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(',', ':'))


def digest(value: object) -> str:
    data = value if isinstance(value, bytes) else canonical(value).encode()
    return hashlib.sha256(data).hexdigest()
