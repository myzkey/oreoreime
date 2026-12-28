"""Read-only vocabulary identity checks for independent dictionary/model pairs."""
import hashlib
import json
from pathlib import Path
import struct


def sha(path):
    with path.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()


def validate_word_ids(options):
    if '--dictionary' not in options:raise ValueError('Dictionary argument required')
    dictionary=Path(options[options.index('--dictionary')+1])
    vocabulary=json.loads((dictionary/'vocabulary.json').read_text())
    for flag in ['--word-model','--content-word-model','--semantic-model']:
        if flag not in options:continue
        path=Path(options[options.index(flag)+1])
        manifest=json.loads((path.parent/'manifest.json').read_text())
        with path.open('rb') as f:header=f.read(16)
        magic=b'ORESEM7\0' if flag=='--semantic-model' else b'OREWORD5'
        if len(header)!=16 or header[:8]!=magic:raise ValueError('Word model header mismatch')
        size=struct.unpack_from('<I',header,8)[0]
        if size>len(vocabulary):raise ValueError('Word model vocabulary exceeds dictionary')
        encoded=(json.dumps(vocabulary[:size],ensure_ascii=False)+'\n').encode()
        if hashlib.sha256(encoded).hexdigest()!=manifest['vocabulary_sha256']:
            raise ValueError('Word IDs do not match dictionary vocabulary: '+flag)
    return True
