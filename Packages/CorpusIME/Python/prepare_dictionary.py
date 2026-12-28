#!/usr/bin/env python3
"""Build NWJC + official UniDic 2025.12, keeping source WordLM IDs stable."""
import argparse
import csv
import hashlib
import io
import json
import math
from pathlib import Path
import shutil
import sqlite3
import struct
import unicodedata
import zipfile

ROOT=Path(__file__).resolve().parents[3]


def sha(p):
    with p.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()


def hira(s):
    return ''.join(chr(ord(c)-96) if 'ァ'<=c<='ヶ' else c for c in unicodedata.normalize('NFC',s))


def narrow(s):
    return ''.join(chr(ord(c)-0xfee0) if '\uff01'<=c<='\uff5e' else c for c in s)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--output',type=Path,required=True)
    p.add_argument('--seed-vocabulary', type=Path)
    args=p.parse_args()
    if args.output.exists():raise SystemExit('Refusing overwrite')
    source=json.loads((ROOT/'Data/sources.lock.json').read_text())['dictionary']
    raw=ROOT/'build/data/raw'/source['file']
    if sha(raw)!=source['sha256']:raise ValueError('Official UniDic checksum mismatch')
    old=json.loads((ROOT/'Data/sources.lock.json').read_text())['frequency']
    nwjc=ROOT/'build/data/raw'/old['file']
    if sha(nwjc)!=old['sha256']:raise ValueError('NWJC checksum mismatch')
    vocab=json.loads(args.seed_vocabulary.read_text()) if args.seed_vocabulary else ['']
    ids={s:i for i,s in enumerate(vocab)}
    args.output.mkdir(parents=True)
    notices=args.output/'Licenses';notices.mkdir()
    with zipfile.ZipFile(raw) as z:
        for name in z.namelist():
            if name.startswith('license/') or name=='README.md':
                (notices/('UniDic-'+Path(name).name)).write_bytes(z.read(name))
        b=z.read('sys.dic')
        with z.open('matrix.bin') as f,(args.output/'matrix.bin').open('wb') as out:shutil.copyfileobj(f,out,1024*1024)
    h=struct.unpack_from('<10I32s',b)
    _,version,kind,count,_,_,trie_size,token_size,feature_size,_,charset=h
    if version!=102 or kind!=0 or token_size!=count*16 or not charset.startswith(b'UTF-8'):raise ValueError('Unsupported binary header')
    base=72+trie_size;features=base+token_size
    if features+feature_size!=len(b):raise ValueError('Truncated dictionary')
    with (args.output/'matrix.bin').open('rb') as f:width,height=struct.unpack('<HH',f.read(4))
    if (args.output/'matrix.bin').stat().st_size!=4+2*width*height:raise ValueError('Matrix shape mismatch')
    records={};content=set();numbers=set();counters=set();skipped=0
    for i in range(count):
        left,right,_,cost,offset,_=struct.unpack_from('<HHHhII',b,base+16*i)
        if left>=height or right>=width or offset>=feature_size:raise ValueError('Invalid context/feature bounds')
        start=features+offset;f=next(csv.reader([b[start:b.index(b'\0',start)].decode()]))
        if len(f)!=29:raise ValueError('Unexpected modern UniDic schema')
        # Modern UniDic's kanaToken is field20. Field17 is iConType, unlike
        # the old 2.1.2 binary. pron (9) is not an orthographic kana substitute.
        reading=hira(f[20]);surface=unicodedata.normalize('NFC',f[8])
        if not surface or not reading or len(reading)>64 or not all('ぁ'<=c<='ゖ' or c=='ー' for c in reading):skipped+=1;continue
        if f[0] in {'名詞','動詞','形容詞','副詞','形状詞'}:content.add(left)
        if '数詞' in f[:4]:numbers.add(left)
        if any('助数詞' in item for item in f[:4]):counters.add(left)
        spellings={surface,narrow(surface)}
        if hira(f[6])==reading:
            lemma=f[7].split('-',1)[0]
            if lemma and lemma!='*' and not any(c.isspace() for c in lemma):spellings.add(narrow(lemma))
        for s in sorted(spellings):
            key=(reading,s,left,right);records[key]=min(records.get(key,cost),cost)
    for s in sorted({k[1] for k in records}):
        if s not in ids:ids[s]=len(vocab);vocab.append(s)
    needed={k[1] for k in records};frequency={}
    with zipfile.ZipFile(nwjc) as z:
        with z.open('NWJC-surface-1gram.txt') as f:
            for line in io.TextIOWrapper(f,encoding='utf-8'):
                s,n=line.rstrip('\r\n').rsplit('\t',1);s=unicodedata.normalize('NFC',s)
                if s in needed:frequency[s]=frequency.get(s,0)+int(n)
    norms={}
    for r,s in sorted({(k[0],k[1]) for k in records}):norms[r]=norms.get(r,0)+frequency.get(s,0)+1
    db=sqlite3.connect(args.output/'lexicon.sqlite3')
    db.executescript('''PRAGMA journal_mode=OFF;PRAGMA synchronous=OFF;
      CREATE TABLE lexicon(reading TEXT NOT NULL,surface TEXT NOT NULL,left_id INTEGER NOT NULL,
      right_id INTEGER NOT NULL,lexical REAL NOT NULL,prior REAL NOT NULL,word_id INTEGER NOT NULL,
      PRIMARY KEY(reading,surface,left_id,right_id)) WITHOUT ROWID;
      CREATE TABLE metadata(key TEXT PRIMARY KEY,value TEXT NOT NULL) WITHOUT ROWID;''')
    db.executemany('INSERT INTO lexicon VALUES (?,?,?,?,?,?,?)',((*k,c/700.0,math.log(norms[k[0]]/(frequency.get(k[1],0)+1)),ids[k[1]]) for k,c in sorted(records.items())))
    db.executemany('INSERT INTO metadata VALUES (?,?)',[('format','corpus-ime-v6'),('lefts',str(height)),('rights',str(width))])
    db.commit();db.execute('VACUUM');db.close()
    (args.output/'vocabulary.json').write_text(json.dumps(vocab,ensure_ascii=False)+'\n')
    (args.output/'content-lefts.json').write_text(json.dumps(sorted(content))+'\n')
    (args.output/'number-grammar.json').write_text(json.dumps({'numbers':sorted(numbers),'counters':sorted(counters)})+'\n')
    (notices/'NWJC.txt').write_text(old['credit']+'\n'+old['license']+'\n'+old['notice_url']+'\nChanges: conditional reading/spelling frequency prior, independent dictionary format.\n')
    result={'version':6,'external_engine_assets_used':False,'sources':[source,old],'builder_sha256':sha(Path(__file__)),
      'word_id_parent_vocabulary_sha256':sha(args.seed_vocabulary) if args.seed_vocabulary else None,'scoring':'UniDic lexical and connection cost /700; separate NWJC conditional spelling prior; same-reading lemma and ASCII-width alternatives',
      'counts':{'raw_tokens':count,'skipped_tokens':skipped,'rows':len(records),'readings':len(norms),'actual_surfaces':len(needed),'vocabulary_id_slots':len(vocab),'left_contexts':height,'right_contexts':width},
      'artifacts':{f.name:{'sha256':sha(f),'bytes':f.stat().st_size} for f in args.output.iterdir() if f.is_file()}}
    (args.output/'manifest.json').write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n')
    print(result['counts'],flush=True)


if __name__=='__main__':main()
