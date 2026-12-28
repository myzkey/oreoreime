import hashlib
import importlib.util
import json
from pathlib import Path
import struct
import tempfile
import unittest

ROOT=Path(__file__).resolve().parents[2]
spec=importlib.util.spec_from_file_location('ids',ROOT/'Packages/CorpusIME/Python/contracts.py')
ids=importlib.util.module_from_spec(spec);spec.loader.exec_module(ids)


class WordIdentityTests(unittest.TestCase):
    def test_extended_vocabulary_keeps_trained_word_ids(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);dictionary=root/'dictionary';model=root/'model'
            dictionary.mkdir();model.mkdir()
            prefix=['','甲','乙']
            (dictionary/'vocabulary.json').write_text(json.dumps(prefix+['丙'],ensure_ascii=False)+'\n')
            binary=model/'wordlm.bin'
            binary.write_bytes(struct.pack('<8sII3I',b'OREWORD5',3,0,0,10,20))
            digest=hashlib.sha256((json.dumps(prefix,ensure_ascii=False)+'\n').encode()).hexdigest()
            (model/'manifest.json').write_text(json.dumps({'vocabulary_sha256':digest}))
            options=['--dictionary',str(dictionary),'--word-model',str(binary)]
            self.assertTrue(ids.validate_word_ids(options))
            (dictionary/'vocabulary.json').write_text(json.dumps(['','乙','甲','丙']))
            with self.assertRaisesRegex(ValueError,'Word IDs do not match'):ids.validate_word_ids(options)


if __name__=='__main__':unittest.main()
