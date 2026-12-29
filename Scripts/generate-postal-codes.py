#!/usr/bin/env python3
"""Build Data/postal-codes.tsv: a postal code, then its addresses, sorted by code.

The input is Japan Post's utf_ken_all.zip, which is replaced every month. To
update, download it from the URL in Data/sources.lock.json and run

    python3 Scripts/generate-postal-codes.py --archive utf_ken_all.zip --update-lock

Without --update-lock the archive must be the one the lock names.
"""
import argparse
import csv
import hashlib
import io
import json
from pathlib import Path
import re
import zipfile

ROOT = Path(__file__).resolve().parents[1]
LOCK = ROOT / 'Data/sources.lock.json'
OUTPUT = ROOT / 'Data/postal-codes.tsv'
DIGITS = str.maketrans('０１２３４５６７８９', '0123456789')


def towns(name, city):
    """The names to write after the city; notes about the area are not names."""
    # 「以下に掲載がない場合」「○○の次に番地がくる場合」
    if '場合' in name:
        return ['']
    # 「利島村一円」 is all of the village, but 「一円」 in Taga is a town.
    if name.endswith('一円') and name != '一円' and city.endswith(name[:-2]):
        return ['']
    floor = re.fullmatch(r'([^（]+)(?:（([^（）]*棟)）)?（([０-９]+階)）', name)
    if floor:
        return [''.join(part or '' for part in floor.groups()).translate(DIGITS)]
    name = re.sub(r'（.*', '', name)
    result = []
    for part in name.split('、'):
        # 「左草１地割〜左草６地割」 and lists of them share only the name.
        if '地割' in part and ('〜' in name or '、' in name):
            part = re.sub(r'(?:第)?[０-９]+地割.*', '', part)
        result.append(part.translate(DIGITS))
    return result


def table(rows):
    addresses = {}
    for row in rows:
        code, prefecture, city, town = row[2], row[6], row[7], row[8]
        if not re.fullmatch(r'\d{7}', code):
            raise ValueError(f'unexpected postal code: {code!r}')
        for name in towns(town, city):
            # A dict keeps the published order and drops repeats.
            addresses.setdefault(code, {})[prefecture + city + name] = name
    lines = []
    for code in sorted(addresses):
        found = addresses[code]
        # A bare city is of no use beside its own towns.
        cities = {address[:-len(town)] for address, town in found.items() if town}
        lines.append('\t'.join([code, *(a for a, town in found.items() if town or a not in cities)]))
    return ''.join(line + '\n' for line in lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--archive', type=Path, required=True)
    parser.add_argument('--update-lock', action='store_true')
    args = parser.parse_args()
    data = args.archive.read_bytes()
    lock = json.loads(LOCK.read_text())
    digest = hashlib.sha256(data).hexdigest()
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        entry = archive.getinfo('utf_ken_all.csv')
        if args.update_lock:
            lock['postal_codes'].update(sha256=digest, bytes=len(data), revision='%04d-%02d-%02d' % entry.date_time[:3])
        elif digest != lock['postal_codes']['sha256']:
            raise SystemExit(f'{args.archive.name} is not the archive in {LOCK.name}; pass --update-lock to accept a newer one')
        text = archive.read(entry).decode('utf-8-sig')
    result = table(csv.reader(io.StringIO(text)))
    if result.count('\n') < 100_000:
        raise SystemExit('too few postal codes; the format may have changed')
    OUTPUT.write_text(result)
    if args.update_lock:
        LOCK.write_text(json.dumps(lock, ensure_ascii=False, indent=2) + '\n')
    print(f'{OUTPUT.name}: {result.count(chr(10))} codes, {len(result.encode())} bytes')


if __name__ == '__main__':
    main()
