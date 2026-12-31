"""Read-only vocabulary identity checks for independent dictionary/model pairs."""
import hashlib
import json
from pathlib import Path
import re
import struct


def sha(path):
    with path.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()


def vocabulary_hash(path,size):
    """Hash of the first SIZE words as they are written in a file of their own, or
    None for a file that is written in another way or has fewer."""
    # Hundreds of thousands of strings would leave the interpreter holding over
    # 100 MB for good, so the words are counted in the file and not read.
    written=path.read_bytes()
    words=re.match(rb'\[(?:(?:, )?+"[^"\\]*+(?:\\.[^"\\]*+)*+"){%d}+'%size,written)
    if words is None:return None
    digest=hashlib.sha256(memoryview(written)[:words.end()]);digest.update(b']\n')
    return digest.hexdigest()


def validate_word_ids(options):
    if '--dictionary' not in options:raise ValueError('Dictionary argument required')
    dictionary=Path(options[options.index('--dictionary')+1])
    path_of_words=dictionary/'vocabulary.json';known={};vocabulary=None
    for flag in ['--word-model','--content-word-model','--semantic-model','--word-frequency']:
        if flag not in options:continue
        path=Path(options[options.index(flag)+1])
        manifest=json.loads((path.parent/'manifest.json').read_text())
        with path.open('rb') as f:header=f.read(16)
        magic={'--semantic-model':b'ORESEM7\0','--word-frequency':b'OREFREQ1'}.get(flag,b'OREWORD5')
        if len(header)!=16 or header[:8]!=magic:raise ValueError('Word model header mismatch')
        size=struct.unpack_from('<I',header,8)[0]
        if size not in known:known[size]=vocabulary_hash(path_of_words,size)
        if known[size]==manifest['vocabulary_sha256']:continue
        # The same words may be written in another way.
        if vocabulary is None:vocabulary=json.loads(path_of_words.read_text())
        if size>len(vocabulary):raise ValueError('Word model vocabulary exceeds dictionary')
        encoded=(json.dumps(vocabulary[:size],ensure_ascii=False)+'\n').encode()
        if hashlib.sha256(encoded).hexdigest()!=manifest['vocabulary_sha256']:
            raise ValueError('Word IDs do not match dictionary vocabulary: '+flag)
    return True


def engine_arguments(config):
    """The search program's arguments for the profile's "engine": v1 unless it
    says v2. v1 gets the arguments it always got."""
    engine=config.get('engine','v1')
    if engine not in ('v1','v2'):raise ValueError('Invalid engine')
    return [*config['base_arguments'],*(['--engine',engine] if engine!='v1' else [])]
