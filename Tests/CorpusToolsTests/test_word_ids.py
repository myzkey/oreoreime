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
            for words in [prefix+['a"\\',', "'],prefix]:
                for style in [{},{'ensure_ascii':False},{'indent':1}]:
                    (dictionary/'vocabulary.json').write_text(json.dumps(words,**style))
                    self.assertTrue(ids.validate_word_ids(options))
            (dictionary/'vocabulary.json').write_text(json.dumps(prefix[:2],ensure_ascii=False))
            with self.assertRaisesRegex(ValueError,'exceeds'):ids.validate_word_ids(options)
            (dictionary/'vocabulary.json').write_text(json.dumps(['','乙','甲','丙']))
            with self.assertRaisesRegex(ValueError,'Word IDs do not match'):ids.validate_word_ids(options)

    def test_hash_is_that_of_the_words_written_alone(self):
        words=['','a"b','\\','c, "d','\\"','甲','\n']
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/'words.json';path.write_text(json.dumps(words,ensure_ascii=False)+'\n')
            for size in range(len(words)+1):
                alone=(json.dumps(words[:size],ensure_ascii=False)+'\n').encode()
                self.assertEqual(ids.vocabulary_hash(path,size),hashlib.sha256(alone).hexdigest())
            self.assertIsNone(ids.vocabulary_hash(path,len(words)+1))


if __name__=='__main__':unittest.main()
