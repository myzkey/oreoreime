#!/usr/bin/env python3
"""Write a dictionary and models of a few made-up entries, for tests on any
system. No licensed data is needed, and nothing here says how good conversion is."""
import json
from pathlib import Path
import sqlite3
import struct
import sys

WORDS = [('きょう', '今日', 1.0), ('きょう', '京', 4.0), ('きょう', '教', 5.0), ('は', 'は', 0.1), ('は', '葉', 3.0), ('は', '歯', 3.5),
         ('あめ', '雨', 1.0), ('あめ', '飴', 2.0), ('です', 'です', 0.2), ('ほし', '星', 1.0), ('かんじ', '漢字', 1.0), ('かんじ', '感じ', 1.2),
         ('か\u3099', 'が', 0.5), ('あ', '亜', 6.0), ('め', '目', 2.5), ('き', '木', 2.0), ('き', '𠮷', 7.0)]
directory = Path(sys.argv[1])
directory.mkdir(parents=True)
(directory / 'manifest.json').write_text(json.dumps({'external_engine_assets_used': False}))
costs = [0, 350, 700, 140]
(directory / 'matrix.bin').write_bytes(struct.pack('<2H4h', 2, 2, *costs))
database = sqlite3.connect(directory / 'lexicon.sqlite3')
database.execute('CREATE TABLE lexicon(reading TEXT,surface TEXT,left_id INT,right_id INT,lexical REAL,prior REAL,word_id INT,'
                 'PRIMARY KEY(reading,surface,left_id,right_id)) WITHOUT ROWID')
database.executemany('INSERT INTO lexicon VALUES(?,?,?,?,?,?,?)',
                     [(reading, surface, number % 2, number % 2, cost, 0.0, number + 1) for number, (reading, surface, cost) in enumerate(WORDS)])
database.commit()
database.close()

# Costs of characters, of pairs and of triples; 0 is the end of the text.
order = {character: number for number, character in enumerate('雨はの今日です')}
single = {0: 2.0} | {ord(character): 3.0 + number / 4 for character, number in order.items()}
pairs = {ord('今') << 21 | ord('日'): 0.3, ord('日') << 21 | ord('は'): 0.8, ord('は') << 21 | ord('雨'): 1.5}
triples = {ord('今') << 42 | ord('日') << 21 | ord('は'): 0.4}
with (directory / 'context.bin').open('wb') as file:
    file.write(b'ORELM3\0\0' + struct.pack('<3Id', len(single), len(pairs), len(triples), 9.0))
    for table in [single, pairs, triples]:
        for key in sorted(table):
            file.write(struct.pack('<Qf', key, table[key]))
# How often each word was seen, and how often two together: 今日 and 雨.
counts = [0] + [50 + number for number in range(len(WORDS))]
rain = next(number for number, word in enumerate(WORDS) if word[1] == '雨') + 1
(directory / 'words.bin').write_bytes(b'OREWORD5' + struct.pack('<2I', len(counts), 1) + struct.pack(f'<{len(counts)}I', *counts)
                                      + struct.pack('<QI', 1 << 32 | rain, 30))
