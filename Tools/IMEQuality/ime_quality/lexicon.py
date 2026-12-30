"""The dictionary of the engine, and how a spelling covers its reading."""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from functools import lru_cache
import json
from pathlib import Path
import sqlite3

from .errors import RefusedData, UnsafePath
from .model import normalized_reading
from .probe import ENGINE

#: As in `lexical` of the dictionary: smaller is more common, most lie from 0 to 26.
#: Its `prior` is 0 for the usual spelling of a reading and grows for the others.
PIECE, LITERAL, SAME = 4.0, 26.0, 1.0
LONGEST = 24


def script(text: str) -> set[str]:
    """Which kinds of characters: hiragana, katakana, long (ー), other."""
    kinds = set()
    for character in text:
        kinds.add('long' if character == 'ー' else 'hiragana' if 'ぁ' <= character <= 'ゟ' else 'katakana' if 'ァ' <= character <= 'ヿ' and character != '・' else 'other')
    return kinds


def is_kana(text: str) -> bool:
    return 'other' not in script(text)


@dataclass(frozen=True)
class Piece:
    reading: str
    surface: str
    start: int  # In the reading.
    known: bool  # A word of the dictionary; otherwise copied as it was typed.

    @property
    def end(self) -> int:
        return self.start + len(self.reading)


def configured() -> Path:
    try:
        arguments = json.loads(ENGINE.read_text())['arguments']
        profile = json.loads(Path(arguments[arguments.index('--configuration') + 1]).read_text())
        return Path(profile['dictionary']) / 'lexicon.sqlite3'
    except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
        raise UnsafePath(f'{ENGINE}: names no dictionary; build the engine first') from error


class Lexicon:
    def __init__(self, connection: sqlite3.Connection):
        self.db = connection
        self.words = lru_cache(maxsize=200_000)(self._words)
        self.loanword = lru_cache(maxsize=200_000)(self._loanword)

    @classmethod
    def open(cls, path: Path) -> Lexicon:
        if not path.is_file():
            raise UnsafePath(f'{path}: no dictionary')
        return cls(sqlite3.connect(f'{path.resolve().as_uri()}?mode=ro&immutable=1', uri=True))

    @classmethod
    def of(cls, rows: Sequence[tuple[str, str, float, float]]) -> Lexicon:
        """A small one for tests."""
        connection = sqlite3.connect(':memory:')
        connection.execute('CREATE TABLE lexicon(reading TEXT, surface TEXT, lexical REAL, prior REAL)')
        connection.executemany('INSERT INTO lexicon VALUES(?,?,?,?)', rows)
        return cls(connection)

    def close(self) -> None:
        self.db.close()

    def _words(self, reading: str) -> dict[str, float]:
        return dict(self.db.execute('SELECT surface,min(lexical) FROM lexicon WHERE reading=? GROUP BY surface', (reading,)))

    def _loanword(self, reading: str) -> str | None:
        """The katakana spelling, if a reading is nearly always written so.
        たかはし is not, and neither is めがね, which may be 目がね."""
        if len(reading) < 3:
            return None
        row = self.db.execute('SELECT surface,min(prior) FROM lexicon WHERE reading=? GROUP BY surface ORDER BY 2,1 LIMIT 1', (reading,)).fetchone()
        return row[0] if row and row[1] <= 0.3 and script(row[0]) <= {'katakana', 'long'} else None

    def align(self, reading: str, surface: str) -> tuple[Piece, ...] | None:
        """The cheapest way to cover both from left to right; None if there is none."""
        if len(reading) > 200 or len(surface) > 200:
            raise RefusedData('too long to take apart')
        best: dict[tuple[int, int], tuple[float, tuple[int, int] | None, bool]] = {(0, 0): (0.0, None, False)}
        for start in range(len(reading)):
            here = [(written, cost) for (read, written), (cost, _, _) in best.items() if read == start]
            for written, cost in here:
                def reach(end: int, to: int, price: float, known: bool) -> None:
                    if (end, to) not in best or cost + price < best[end, to][0]:
                        best[end, to] = (cost + price, (start, written), known)
                if written < len(surface):
                    typed, given = reading[start], surface[written]
                    if typed == given or normalized_reading(given) == typed:
                        reach(start + 1, written + 1, LITERAL if is_kana(typed) else SAME, False)
                    for end in range(start + 1, min(len(reading), start + LONGEST) + 1):
                        words = self.words(reading[start:end])
                        if words:
                            for to in range(written + 1, min(len(surface), written + LONGEST) + 1):
                                price = words.get(surface[written:to])
                                if price is not None:
                                    reach(end, to, PIECE + max(price, 0), True)
        state: tuple[int, int] | None = (len(reading), len(surface))
        if state not in best:
            return None
        pieces = []
        while best[state][1] is not None:
            _, before, known = best[state]
            pieces.append(Piece(reading[before[0]:state[0]], surface[before[1]:state[1]], before[0], known))
            state = before
        return tuple(reversed(pieces))
