"""Which keys give a reading, unit by unit, with the app's ordinary table."""
from __future__ import annotations

_ROWS = {'': 'あいうえお', 'k': 'かきくけこ', 'g': 'がぎぐげご', 's': 'さしすせそ', 'z': 'ざじずぜぞ', 't': 'たちつてと', 'd': 'だぢづでど', 'n': 'なにぬねの',
         'h': 'はひふへほ', 'b': 'ばびぶべぼ', 'p': 'ぱぴぷぺぽ', 'm': 'まみむめも', 'r': 'らりるれろ'}
_GLIDES = {'ky': 'き', 'gy': 'ぎ', 'sh': 'し', 'j': 'じ', 'ch': 'ち', 'ny': 'に', 'hy': 'ひ', 'by': 'び', 'py': 'ぴ', 'my': 'み', 'ry': 'り'}
_OTHERS = {'や': 'ya', 'ゆ': 'yu', 'よ': 'yo', 'わ': 'wa', 'を': 'wo', 'ふぁ': 'fa', 'ふぃ': 'fi', 'ふぇ': 'fe', 'ふぉ': 'fo', 'てぃ': 'thi', 'でぃ': 'dhi', 'でゅ': 'dhu',
           'うぃ': 'wi', 'うぇ': 'we', 'うぉ': 'uxo', 'しぇ': 'she', 'じぇ': 'je', 'ちぇ': 'che', 'つぁ': 'tsa', 'ふゅ': 'fyu', 'ゔ': 'vu', 'ゔぁ': 'va', 'ゔぃ': 'vi', 'ゔぇ': 've', 'ゔぉ': 'vo',
           'どぅ': 'dwu', 'とぅ': 'twu', 'ぁ': 'xa', 'ぃ': 'xi', 'ぅ': 'xu', 'ぇ': 'xe', 'ぉ': 'xo', 'ゃ': 'xya', 'ゅ': 'xyu', 'ょ': 'xyo',
           'ー': '-', '、': ',', '。': '.', '？': '?', '！': '!', '「': '[', '」': ']', '・': 'z/', '…': 'z.', '→': 'zl', '←': 'zh', '↑': 'zk', '↓': 'zj', '〜': 'z-', '『': 'z[', '』': 'z]'}
TABLE: dict[str, str] = {kana: consonant + vowel for consonant, row in _ROWS.items() for kana, vowel in zip(row, 'aiueo')}
TABLE |= {base + small: keys + vowel for keys, base in _GLIDES.items() for small, vowel in zip('ゃゅょ', 'auo')}
TABLE |= _OTHERS
TABLE |= {character: character for character in '0123456789+*/=()'}

Unit = tuple[str, str]


def units(reading: str) -> list[Unit] | None:
    """Pieces of the reading with their keys; None when it cannot be typed so."""
    result: list[Unit] = []
    position, doubled = 0, False
    while position < len(reading):
        if reading[position] == 'っ' and not doubled:
            position, doubled = position + 1, True
            continue
        kana = next((reading[position:position + length] for length in (2, 1) if reading[position:position + length] in TABLE), None)
        if doubled:
            doubled = False
            if kana is None or TABLE[kana][0] not in 'kgsztdhbpmrjcfw':
                result.append(('っ', 'xtu'))
            else:
                result.append(('っ' + kana, TABLE[kana][0] + TABLE[kana]))
                position += len(kana)
            continue
        if reading[position] == 'ん':
            following = reading[position + 1:position + 2]
            # The app takes n' for ん wherever another n or a vowel would join it.
            alone = following and following not in 'あいうえおなにぬねのやゆよん'
            result.append(('ん', 'n' if alone else "n'"))
            position += 1
            continue
        if kana is None:
            return None
        result.append((kana, TABLE[kana]))
        position += len(kana)
    if doubled:
        result.append(('っ', 'xtu'))
    return result


def joined(pieces: list[Unit]) -> tuple[str, str]:
    return ''.join(kana for kana, _ in pieces), ''.join(keys for _, keys in pieces)


def beginnings(pieces: list[Unit]) -> list[tuple[str, str, str]]:
    """Every point before the end where typing may stop: the reading so far, the
    keys so far and those of them that are not kana yet."""
    result = []
    for index, (_, keys) in enumerate(pieces):
        reading, before = joined(pieces[:index])
        if index:
            result.append((reading, before, ''))
            # A single n would count as ん, and ' alone says nothing.
            if not keys.startswith('n') and keys[0].isalpha() and not before.endswith('n'):
                result += [(reading, before + keys[:length], keys[:length]) for length in range(1, len(keys))]
    return result
