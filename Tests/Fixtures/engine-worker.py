#!/usr/bin/env python3
"""Fixed protocol faults for EngineAdapter tests; no user data or network access."""
import json
import os
from pathlib import Path
import sys
import time

scenario = sys.argv[1]
state = Path(sys.argv[2])
first = not state.exists()
state.write_text('started')
if scenario in ('cancellable', 'ignores-cancel'):
    # One line at a time: a request waits until it is given up, `はやい` does not.
    # What arrives is written down, and the process keeps one identity throughout.
    log = state.with_name('log')
    def note(text):
        with log.open('a') as file:
            file.write(text + '\n')
    note('start')
    while line := sys.stdin.readline():
        request = json.loads(line)
        if 'cancel' in request:
            note('late cancel'); continue
        note(request['reading'])
        answer = {'id': request['id'], 'surfaces': [request['reading'] + '候補']}
        if request['reading'] != 'はやい':
            given_up = json.loads(sys.stdin.readline())
            assert given_up == {'cancel': request['id']}
            note('cancelled')
            if scenario == 'cancellable':
                answer = {'id': request['id'], 'surfaces': [], 'cancelled': True}
        # An answer to an earlier request must be passed over.
        os.write(1, b'OREOREIME:{"id":0,"surfaces":["stale"]}\n')
        os.write(1, b'OREOREIME:' + json.dumps(answer, ensure_ascii=False).encode() + b'\n')
    raise SystemExit
for line in sys.stdin:
    request = json.loads(line)
    answer = {'surfaces': [request['reading'] + '候補']}
    if scenario == 'echo':
        count = 1 + len(request.get('among', []))
        answer = {'surfaces': [json.dumps(request, ensure_ascii=False, sort_keys=True)] * count, 'costs': [0] * count}
    if scenario == 'phrases':
        answer = {'surfaces': ['今日は雨', '京は雨', '教派雨', 'きょうはあめ', '今日は飴'],
                  'phrases': [[[4, '今日は'], [2, '雨']], [[9, '京は'], [2, '雨']], [[4, '違う'], [2, '雨']], None,
                              [[-1, '今日は'], [7, '飴']]]}
    payload = b'OREOREIME:' + json.dumps(answer, ensure_ascii=False).encode() + b'\n'
    if first and scenario == 'crash':
        os._exit(7)
    if first and scenario == 'partial-eof':
        os.write(1, payload[:15]); os._exit(0)
    if first and scenario == 'malformed':
        os.write(1, b'OREOREIME:{not-json}\n'); continue
    if first and scenario == 'empty-surface':
        os.write(1, b'OREOREIME:{"surfaces":[""]}\n'); continue
    if first and scenario == 'wrong-type':
        os.write(1, b'OREOREIME:{"surfaces":42}\n'); continue
    if first and scenario == 'too-many':
        os.write(1, b'OREOREIME:' + json.dumps({'surfaces':['x'] * 101}).encode() + b'\n'); continue
    if first and scenario == 'oversized':
        block = b'x' * 65536
        for _ in range(65):
            os.write(1, block)
        continue
    if first and scenario == 'timeout':
        time.sleep(3); continue
    if first and scenario == 'slow-drip':
        for _ in range(30):
            os.write(1, b'x'); time.sleep(0.04)
        continue
    if scenario == 'fragmented-debug':
        os.write(1, b'fixed upstream debug')
        time.sleep(0.01)
        os.write(1, b' line\n' + payload[:4])
        time.sleep(0.01)
        os.write(1, payload[4:])
    elif scenario == 'coalesced-debug':
        os.write(1, b'first fixed debug line\nsecond fixed debug line\n' + payload)
    elif scenario == 'large-debug-line':
        for _ in range(32):
            os.write(1, b'x' * 65536)
        os.write(1, b'\n' + payload)
    elif scenario == 'fragmented':
        for chunk in (payload[:4], payload[4:13], payload[13:-2], payload[-2:]):
            os.write(1, chunk); time.sleep(0.01)
    else:
        if scenario == 'debug-prefix':
            os.write(1, b'fixed upstream debug line\n')
        os.write(1, payload)
