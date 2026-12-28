import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

try:
    import mlx.core as mx
except ImportError:
    mx = None

ROOT=Path(__file__).resolve().parents[2]


def load(name):
    spec=importlib.util.spec_from_file_location(name,ROOT/'Packages/CorpusIME/Python'/name)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module


@unittest.skipIf(mx is None,'MLX is an optional local research dependency')
class NeuralContractTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import sys
        sys.path.insert(0,str(ROOT/'Packages/CorpusIME/Python'))
        mx.set_default_device(mx.cpu)
        cls.definition=load('model.py')
        cls.scoring=load('scorer.py')

    def test_causal_mask_does_not_read_future_characters(self):
        mx.random.seed(1)
        model=self.definition.CharacterTransformer(vocabulary=12,width=24,layers=1,heads=3,hidden=32)
        a=model(mx.array([[1,4,5,2,0,0,0,0]]))
        b=model(mx.array([[1,4,6,2,0,0,0,0]]))
        mx.eval(a,b)
        self.assertTrue(bool(mx.allclose(a[:,:2],b[:,:2],atol=1e-6)))
        self.assertFalse(bool(mx.allclose(a[:,2],b[:,2],atol=1e-6)))

    def test_right_padding_does_not_change_prefix_predictions(self):
        mx.random.seed(2)
        model=self.definition.CharacterTransformer(vocabulary=12,width=24,layers=1,heads=3,hidden=32)
        a=model(mx.array([[1,4,5,2]]));b=model(mx.array([[1,4,5,2,0,0,0,0]]))
        mx.eval(a,b)
        self.assertTrue(bool(mx.allclose(a,b[:,:4],atol=1e-5)))

    def test_saved_weights_scoring_batch_invariance_and_checksum(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            config=dict(vocabulary=12,width=24,layers=1,heads=3,hidden=32)
            model=self.definition.CharacterTransformer(**config)
            model.save_weights(str(root/'best.safetensors'))
            (root/'config.json').write_text(json.dumps(config))
            (root/'characters.json').write_text(json.dumps([None]*4+list('あいうえおかきく')))
            entries={p.name:{'sha256':hashlib.sha256(p.read_bytes()).hexdigest()} for p in root.iterdir()}
            manifest={'status':'complete','pretrained_weights_used':False,'external_engine_assets_used':False,'artifacts':entries}
            (root/'manifest.json').write_text(json.dumps(manifest))
            scorer=self.scoring.Scorer(root)
            a=scorer.scores(['あいう'])[0]
            b=scorer.scores(['かき','あいう','うえ'])[1]
            self.assertAlmostEqual(a,b,places=4)
            self.assertEqual(scorer.scores([]),[])
            (root/'characters.json').write_text('[]')
            with self.assertRaisesRegex(ValueError,'Model mismatch'):self.scoring.Scorer(root)


if __name__=='__main__':unittest.main()
