#!/usr/bin/env python3
"""Build Data/loanwords.tsv: a reading, then the English words it stands for.

UniDic, which the conversion dictionary is built from, records the origin of a
loanword (「ヨット-yacht」). Only its words that are English are kept: those in
the word list of macOS, in EXTRA, or made of two words of the list. Shortened
words (「バスケ」), which do not sound like the whole word, are left out, and so
are the names in Data/names.tsv.

    python3 Scripts/prepare-engine-data.py --download-only
    python3 Scripts/generate-loanwords.py
"""
import collections
import csv
import hashlib
import json
from pathlib import Path
import re
import struct
import unicodedata
import zipfile

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / 'Data/loanwords.tsv'
WORDS = Path('/usr/share/dict/words')  # Webster's Second, 1934; in the public domain
WORDS_SHA256 = 'be41ad97963bf8dabedd5871d5d691596175269d540956b0f9965a885c2bbab9'
MOST = 3
# Everyday words younger than the list.
EXTRA = set('''
aerobics airbag analog animator app audio avatar badminton barcode biotechnology blog blogger bootcamp browser byte
cafe camcorder cardigan catalog checklist cinema cliche condom cookie coordinate coordinator cosplay cursor customize cyber
database debug decor defragment demo desktop digital disco dopamine download email encoder escalator ethnic extranet
facsimile fax firewall flowchart fondue frisbee gigabyte graffiti guerrilla hardcover hologram homepage hyperlink hypertext
icon info infographic internet interface intranet jogging juicer karaoke kilobyte kilogram kiosk laptop laser latte leggings
malware marshmallow megabyte microprocessor middleware miniskirt modem mozzarella multimedia nanotechnology notebook nylon
okay online orientation outsourcing paparazzi pasta percussion pheromone phishing photogenic pilates pixel pizza planning podcast
polyester polyurethane programming prosthesis psycho radar refactoring renewable retro robot router salsa scanner screenshot
seafood server skateboard skiwear smartphone smog snowboard software sonar spaghetti spyware standby startup stroller stylist
sunscreen supercomputer superstar synthesizer telework television trendy triathlon t-shirt unisex update upload vegan video videotape
vinyl wearable webcam website widget wiki windsurfing workflow workshop workspace workstation yogurt zombie
'''.split())
# Short words that often begin or end a longer one.
SHORT = set('air big box bus car day eye hot ice key low men non off out pay pop sea set sun tea top way web'.split())
# In the word list, but not what the Japanese word comes from or means.
DROP = set('''
arbeit kop pao sel ransel these spectre lie norma gom pek capa carta dollar's fuck shit onanie rape
niger nigger negro negroid bitch faggot whore das decke gris gras
'''.split())
# Letters that are not heard come first.
CONSONANTS = [('igh', 'i'), ('ffet', 'f'), ('quet', 'k'), ('debut', 'db'), ('cht', 't'), ('tch', 'c'), ('dge', 'j'), ('sch', 'sk'), ('sce', 's'), ('sci', 's'), ('stle', 'sl'), ('sten', 'sn'), ('psy', 's'), ('kn', 'n'),
              ('gn', 'n'), ('wr', 'r'), ('rh', 'r'), ('bt', 't'), ('mb', 'm'), ('alk', 'k'), ('alm', 'm'), ('alf', 'f'), ('ould', 'd'), ('ck', 'k'),
              ('ch', 'c'), ('sh', 's'), ('th', 's'), ('ph', 'h'), ('wh', 'w'), ('gh', 'g'), ('tion', 'sn'), ('sion', 'sn'), ('x', 'ks'), ('q', 'k')]
SAME = [set(group) for group in ('kcg', 'scztj', 'tdc', 'bvp', 'hfw', 'lr', 'mn', 'jgdz', 'fp', 'wv', 'yj')]
SOUNDS = dict(zip('カキクケコガギグゲゴサシスセソザジズゼゾタチツテトダヂヅデドナニヌネノハヒフヘホバビブベボパピプペポマミムメモラリルレロンヴ',
                  'kkkkkgggggssssszjzzztctttdjzddnnnnnhhfhhbbbbbpppppmmmmmrrrrrnv'))


def spoken(kana):
    return ''.join(SOUNDS.get(c, '') for c in kana)


def written(word):
    word = re.sub('[^a-z]', '', word.lower())
    for letters, sound in CONSONANTS:
        word = word.replace(letters, sound)
    return re.sub(r'(.)\1+', r'\1', re.sub('[aeiouyw]', '', word))


def sounds_alike(kana, word):
    """Whether nearly every consonant of the spelling is heard in the kana."""
    a, b = spoken(kana), written(word)
    if not a or not b:
        return len(a) + len(b) <= 1
    # An r after a vowel is long in Japanese, so it is not missed.
    row = [0] * (len(b) + 1)
    for x in a:
        previous = row[:]
        for i, y in enumerate(b):
            same = x == y or any(x in group and y in group for group in SAME)
            row[i + 1] = max(previous[i + 1], row[i], previous[i] + same)
    heard = row[-1]
    unheard = len(b) - heard - min(b.count('r'), len(b) - heard)
    return unheard <= len(b) // 4 and len(a) - heard <= max(1, len(a) // 3) and heard > 0


def hiragana(text):
    return ''.join(chr(ord(c) - 0x60) if 'ァ' <= c <= 'ヶ' else c for c in unicodedata.normalize('NFC', text))


def english(listed):
    lower = {w for w in listed if w.islower()} | EXTRA

    def simple(word):
        return word in lower or any(word.endswith(end) and (word[:-len(end)] in lower or word[:-len(end)] + 'e' in lower) for end in ('s', 'es', 'ed', 'ing', 'er'))

    def spelling(word):
        """The word as it is written in English; None when it is not English."""
        if word.lower() in DROP:
            return None
        if simple(word.lower()):
            return word.lower()
        if word in listed:  # Sunday, American
            return word
        for cut in range(3, len(word) - 2):
            halves = word[:cut], word[cut:]
            if word.islower() and all(half in lower and (len(half) > 3 or half in SHORT) for half in halves):
                return word
        return None
    return spelling


def table(features, listed, names):
    spelling = english(listed)
    found = collections.defaultdict(dict)
    for f, cost in features:
        # 語種 is 外 for loanwords; proper nouns are left to Data/names.tsv.
        if f[12] != '外' or f[1] == '固有名詞' or '-' not in f[7]:
            continue
        kana, origin = f[7].split('-', 1)
        origin = unicodedata.normalize('NFKC', re.sub('[（(].*', '', origin)).strip()
        words = origin.split(' ')
        if not re.fullmatch(r"[A-Za-z][A-Za-z' \-]*", origin):
            continue
        parts = [spelling(w) if '-' not in w else ('-'.join(w.lower().split('-')) if all(spelling(p) for p in w.split('-')) else None) for w in words]
        if not all(parts):
            continue
        word = ' '.join(parts)
        for reading in {kana, f[20]}:
            # 「バツト」 is an old way to write 「バット」, and 「クイーンズ」 is more than a queen.
            if reading != kana and (len(reading) < 3 or any(reading.count(small) < kana.count(small) for small in 'ッャュョ')):
                continue
            if reading[-1] in 'ズツス' and kana[-1] != reading[-1]:
                continue
            reading_kana = hiragana(reading)
            if not re.fullmatch('[ぁ-ゖー]{2,}', reading_kana) or not sounds_alike(reading, word):
                continue
            if word.lower() in names.get(reading_kana, ()):
                continue
            found[reading_kana][word] = min(found[reading_kana].get(word, cost), cost)
    lines = []
    # Sorted by bytes, which is how the table is searched.
    for reading in sorted(found, key=lambda r: r.encode()):
        spellings = sorted(found[reading], key=lambda w: (found[reading][w], w))
        lines.append('\t'.join([reading, *spellings[:MOST]]))
    return ''.join(line + '\n' for line in lines)


def features(archive):
    with zipfile.ZipFile(archive) as z:
        data = z.read('sys.dic')
    header = struct.unpack_from('<10I32s', data)
    if header[1] != 102 or not header[10].startswith(b'UTF-8'):
        raise SystemExit('unsupported dictionary format')
    base = 72 + header[6]
    text = base + header[7]
    for i in range(header[3]):
        _, _, _, cost, offset, _ = struct.unpack_from('<HHHhII', data, base + 16 * i)
        start = text + offset
        line = data[start:data.index(b'\0', start)].decode()
        if '外' in line:
            yield next(csv.reader([line])), cost


def main():
    source = json.loads((ROOT / 'Data/sources.lock.json').read_text())['dictionary']
    archive = ROOT / 'build/data/raw' / source['file']
    with archive.open('rb') as stream:
        if hashlib.file_digest(stream, 'sha256').hexdigest() != source['sha256']:
            raise SystemExit(f'{archive.name} is not the archive in sources.lock.json')
    words = WORDS.read_bytes()
    if hashlib.sha256(words).hexdigest() != WORDS_SHA256:
        raise SystemExit(f'{WORDS} has changed; review the result before accepting it')
    names = {}
    for line in (ROOT / 'Data/names.tsv').read_text().splitlines():
        if not line.startswith('#'):
            reading, *spellings = line.split('\t')
            names[reading] = {s.lower() for s in spellings}
    result = table(features(archive), set(words.decode().split()), names)
    if result.count('\n') < 10_000:
        raise SystemExit('too few words; the format may have changed')
    OUTPUT.write_text(result)
    print(f'{OUTPUT.name}: {result.count(chr(10))} readings, {len(result.encode())} bytes')


if __name__ == '__main__':
    main()
