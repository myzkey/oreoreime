import contextlib
import csv
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import sqlite3
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

ROOT=Path(__file__).resolve().parents[2]


class ModernDictionaryTests(unittest.TestCase):
    def prepare(self, root, bad_left=False):
        raw=root/'build/data/raw';raw.mkdir(parents=True)
        data=root/'Data';data.mkdir()
        old=root/'build/data/corpus-ime-v5e';old.mkdir()
        (old/'vocabulary.json').write_text(json.dumps(['','今日','unused','A']))
        features=[]
        for reading,surface in [('キョウ','今日'),('エー','Ａ')]:
            f=['*']*29
            f[0]='名詞';f[1]='普通名詞';f[6]=reading;f[7]=surface;f[8]=surface
            f[9]='キョー' if reading=='キョウ' else reading
            f[20]=reading
            out=io.StringIO();csv.writer(out,lineterminator='').writerow(f)
            features.append(out.getvalue().encode()+b'\0')
        token1=struct.pack('<HHHhII',2 if bad_left else 1,2,0,700,0,0)
        token2=struct.pack('<HHHhII',1,2,0,1400,len(features[0]),0)
        body=b''.join(features)
        header=struct.pack('<10I32s',0,102,0,2,3,2,0,32,len(body),0,b'UTF-8')
        dictionary=raw/'unidic-test.zip'
        with zipfile.ZipFile(dictionary,'w') as z:
            z.writestr('sys.dic',header+token1+token2+body)
            z.writestr('matrix.bin',struct.pack('<HH6h',3,2,0,700,1400,2100,2800,3500))
            z.writestr('README.md','Test-only dictionary fixture')
            z.writestr('license/BSD','Test-only notice')
        nwjc=raw/'nwjc-test.zip'
        with zipfile.ZipFile(nwjc,'w') as z:z.writestr('NWJC-surface-1gram.txt','今日\t100\nＡ\t2\nA\t200\n')
        def source(p):return {'id':p.stem,'file':p.name,'sha256':hashlib.sha256(p.read_bytes()).hexdigest(),'license':'fixture-only','credit':'fixture','notice_url':'https://example.invalid/fixture'}
        (data/'sources.lock.json').write_text(json.dumps({'dictionary':source(dictionary),'frequency':source(nwjc)}))
        spec=importlib.util.spec_from_file_location('modern_builder',ROOT/'Packages/CorpusIME/Python/prepare_dictionary.py')
        builder=importlib.util.module_from_spec(spec);spec.loader.exec_module(builder);builder.ROOT=root
        return builder

    def test_modern_reading_field_asymmetric_matrix_and_stable_word_ids(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);builder=self.prepare(root);output=root/'out'
            with patch.object(sys,'argv',['builder','--output',str(output),'--seed-vocabulary',str(root/'build/data/corpus-ime-v5e/vocabulary.json')]),contextlib.redirect_stdout(io.StringIO()):builder.main()
            db=sqlite3.connect(output/'lexicon.sqlite3')
            self.assertEqual(db.execute('SELECT DISTINCT reading FROM lexicon WHERE surface=?',('今日',)).fetchall(),[('きょう',)])
            self.assertIsNone(db.execute('SELECT 1 FROM lexicon WHERE reading=?',('きょー',)).fetchone())
            self.assertEqual(db.execute('SELECT word_id FROM lexicon WHERE surface=?',('A',)).fetchone()[0],3)
            row=db.execute('SELECT left_id,right_id,lexical FROM lexicon WHERE surface=?',('今日',)).fetchone()
            self.assertEqual(row,(1,2,1.0))
            db.close()
            m=json.loads((output/'manifest.json').read_text())
            self.assertEqual(m['counts']['left_contexts'],2)
            self.assertEqual(m['counts']['right_contexts'],3)
            self.assertFalse(m['external_engine_assets_used'])

    def test_context_id_must_fit_correct_matrix_axis(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);builder=self.prepare(root,bad_left=True)
            with patch.object(sys,'argv',['builder','--output',str(root/'out')]):
                with self.assertRaisesRegex(ValueError,'Invalid context'):builder.main()


if __name__=='__main__':unittest.main()
