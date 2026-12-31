import hashlib
import importlib.util
import json
import shutil
import subprocess
import sys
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


class EngineChoiceTests(unittest.TestCase):
    def test_the_search_gets_v2_only_when_the_profile_asks(self):
        # As engine_choice in Packages/IMEQuality/src/runtime.rs has it.
        arguments=load('contracts.py').engine_arguments
        base=['--dictionary','dictionary']
        for profile in ({},{'engine':'v1'}):
            self.assertEqual(arguments({'base_arguments':base,**profile}),base)
        self.assertEqual(arguments({'base_arguments':base,'engine':'v2'}),[*base,'--engine','v2'])
        self.assertEqual(base,['--dictionary','dictionary'])
        for wrong in ('v3','V2',None,2):
            with self.assertRaises(ValueError):arguments({'base_arguments':base,'engine':wrong})


@unittest.skipIf(mx is None,'MLX is an optional local research dependency')
class NeuralContractTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import sys
        sys.path.insert(0,str(ROOT/'Packages/CorpusIME/Python'))
        mx.set_default_device(mx.cpu)
        cls.definition=load('model.py')
        cls.scoring=load('scorer.py')

    def test_bundled_worker_startup_does_not_modify_signed_resources(self):
        with tempfile.TemporaryDirectory() as directory:
            engine = Path(directory) / 'Test.app/Contents/Resources/Engine'
            engine.mkdir(parents=True)
            for module in ['worker.py', 'model.py', 'scorer.py', 'orthography.py', 'contracts.py', 'reranking.py']:
                shutil.copy2(ROOT / 'Packages/CorpusIME/Python' / module, engine / module)
            before = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in engine.iterdir()}
            # -E prevents developer PYTHONDONTWRITEBYTECODE or cache-prefix
            # settings from concealing writes made by the production entrypoint.
            result = subprocess.run([sys.executable, '-E', str(engine / 'worker.py'), '--help'],
                                    capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('--configuration', result.stdout)
            self.assertEqual(list(engine.rglob('__pycache__')), [])
            after = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in engine.iterdir() if p.is_file()}
            self.assertEqual(before, after)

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
            # Batches shrink as texts get longer; costs stay the same.
            texts=['あいうえおかきく'[i%8:]*(1+i%40) for i in range(150)]
            shapes=[];cost=scorer.cost
            scorer.cost=lambda batch:(shapes.append(batch.shape),cost(batch))[1]
            small=scorer.scores(texts)
            self.assertTrue(all(rows*(width-1)<=1024 or rows==8 for rows,width in shapes))
            self.assertLess(len(set(shapes)),20)
            scorer.batch_tokens=1<<20
            for one,other in zip(small,scorer.scores(texts)):self.assertAlmostEqual(one,other,delta=1e-4*max(1,abs(other)))
            (root/'characters.json').write_text('[]')
            with self.assertRaisesRegex(ValueError,'Model mismatch'):self.scoring.Scorer(root)

    def test_symbol_variants_keep_literal_order_and_existing_words(self):
        runtime=load('worker.py')
        original=[f'word-{i}' for i in range(100)]
        unchanged=runtime.merge_symbols(original,'ほし',[],0)
        self.assertEqual(unchanged,original)
        result=runtime.merge_symbols(original,'ほし',['☆','★'],10)
        self.assertEqual(result[:10],original[:10])
        self.assertEqual(result[10:12],['☆','★'])
        self.assertEqual(len(result),100)
        bracket=runtime.merge_symbols(['「','【','other'],'「',['「','『','【'],0)
        self.assertEqual(bracket,['「','『','【','other'])

    def test_emoji_follow_the_first_words_and_appear_once(self):
        runtime=load('worker.py')
        words=[f'word-{i}' for i in range(30)]
        self.assertEqual(runtime.merge_emoji(words,[]),words)
        plan=[[5,'🐱'],[5,'🐈'],[20,'🐾']]
        result=runtime.merge_emoji([*words[:9],'🐱',*words[9:]],plan)
        self.assertEqual(result,[*words[:5],'🐱','🐈',*words[5:20],'🐾',*words[20:]])
        self.assertEqual(runtime.merge_emoji(['猫'],plan),['猫','🐱','🐈','🐾'])
        self.assertEqual(len(runtime.merge_emoji([f'w{i}' for i in range(100)],plan)),100)

    def test_giving_up_is_noted_at_once_and_passed_on(self):
        import io
        import os
        import time
        import types
        runtime=load('worker.py')
        source,writer=os.pipe()
        search=types.SimpleNamespace(stdin=io.StringIO())
        requests=runtime.Requests(source,search)
        os.write(writer,'{"id":1,"reading":"あ"}\n{"id":2,"read'.encode());os.write(writer,'ing":"い"}\n{"cancel":1}\n'.encode())
        until=time.monotonic()+5
        while requests.given_up<1 and time.monotonic()<until:time.sleep(0.001)
        with self.assertRaises(runtime.Cancelled):requests.check(1)
        requests.check(2);requests.check(0)
        self.assertEqual(search.stdin.getvalue(),'{"cancel": 1}\n')
        os.close(writer)
        self.assertEqual([r['reading'] for r in requests],['あ','い'])
        os.close(source)
        source,writer=os.pipe()
        os.write(writer,'{"id":1,"reading":"あ"}\n{"cancel":0,"forget":true}\n{"id":2,"reading":"い"}\n'.encode());os.close(writer)
        self.assertEqual([r.get('forget',False) for r in runtime.Requests(source,search)],[False,True,False])
        os.close(source)

    def test_scoring_stops_between_batches(self):
        runtime=load('worker.py')
        class Scorer:
            def scores(self,texts,check):
                check();return [0.0]*len(texts)
        def check():raise runtime.Cancelled
        pool=[{'surface':str(i),'features':[0]*9} for i in range(3)]
        for limit in (None,2):
            with self.assertRaises(runtime.Cancelled):runtime.neural_costs(Scorer(),pool,[1]*10,limit,check)

    def test_name_spellings_swap_only_the_places_they_hold(self):
        runtime=load('worker.py')
        words=['ギットハブ','Gitハブ','GitHub','ギット']
        self.assertEqual(runtime.order_names(words,['GitHub','ギットハブ']),['GitHub','Gitハブ','ギットハブ','ギット'])
        self.assertEqual(runtime.order_names(words,['GitLab','ギットハブ']),words)
        self.assertEqual(runtime.order_names(words,[]),words)

    def test_everyday_spelling_comes_first(self):
        runtime=load('worker.py')
        self.assertEqual(runtime.everyday_first(['キノ生','気のせい'],'気のせい'),['気のせい','キノ生'])
        self.assertEqual(runtime.everyday_first(['猫'],None),['猫'])

    def test_phrases_come_from_the_best_path_of_a_spelling(self):
        runtime=load('worker.py')
        table=runtime.phrase_table([{'surface':'今日は雨','phrases':[[4,'今日は'],[2,'雨']]},
            {'surface':'今日は雨','phrases':[[6,'今日は雨']]},{'surface':'きょう','phrases':[]}])
        self.assertEqual(table,{'今日は雨':[[4,'今日は'],[2,'雨']]})

    def test_neural_limit_scores_only_the_best_and_estimates_the_rest(self):
        runtime=load('worker.py')
        class Recorder:
            def __init__(self):self.requests=[]
            def scores(self,texts,check=None):
                self.requests.append(texts);return [10.0+len(self.requests[-1][i]) for i in range(len(texts))]
        # Lexical cost sets the provisional order; feature 3 is character cost.
        alternatives=[dict(surface=s,features=[lexical,0,0,character,0,0,0,0,0])
                      for s,lexical,character in [('遅い',9,5.0),('良',1,8.0),('可',2,7.0)]]
        weights=[1]+[0]*8+[1]
        recorder=Recorder()
        costs=runtime.neural_costs(recorder,alternatives,weights,2)
        self.assertEqual(recorder.requests,[['良','可']])
        # Offsets are 3 and 4; the upper median places the unscored path at 5+4.
        self.assertEqual(costs,[9.0,11.0,11.0])
        for limit in [None,3,128]:
            recorder=Recorder()
            self.assertEqual(runtime.neural_costs(recorder,alternatives,weights,limit),[12.0,11.0,11.0])
            self.assertEqual(recorder.requests,[['遅い','良','可']])

    def test_runtime_consensus_reorders_only_existing_candidates(self):
        from types import SimpleNamespace
        runtime=load('worker.py')
        surfaces=['止まります','泊まります','泊ります']
        alternatives=[dict(surface=s,features=[0]*9) for s in surfaces]
        weights=[0]*9+[1]
        def key(surface):
            if surface not in surfaces:return (('literal',surface),)
            return (('動詞','止まる' if surface==surfaces[0] else '泊まる'),('助動詞','ます'))
        morphology=SimpleNamespace(key=key)
        before=runtime.ranked(alternatives,[0,.1,.2],weights,'とまります',morphology)
        after=runtime.ranked(alternatives,[0,.1,.2],weights,'とまります',morphology,1,
                             dict(strength=4,temperature=2,metric='lemma',same_pos=True))
        self.assertEqual(before[0],'止まります')
        self.assertEqual(after[0],'泊まります')
        self.assertEqual(set(before),set(after))


    def test_how_much_is_doubted_is_only_in_a_trace(self):
        """What the comparison with the Rust worker does not count (Data/quality/rust-worker-acceptance.json)."""
        import contextlib
        import io
        import types
        from unittest import mock
        runtime=load('worker.py')
        judge=types.SimpleNamespace(judge=lambda result,_:{s:0.95 for s in result[1:]},reorder=lambda result,*_:result,doubted=lambda shown,doubts:[i for i,s in enumerate(shown) if s in doubts])
        class Requests:
            def __init__(self,*_):pass
            def check(self,_):pass
            def ask(self,request):return 'OREOREIME:'+json.dumps(dict(surfaces=['亜','伊'],alternatives=[dict(surface=s,features=[0]*9) for s in '亜伊']))
            def __iter__(self):
                for more in [{},{},{'timed':True},{'protected':True},{'trace':True}]:yield dict(reading='あ',limit=9,id=3,**more)
        scorer=types.SimpleNamespace(scores=lambda texts,_=None:[float(i) for i,_ in enumerate(texts)])
        search=types.SimpleNamespace(stdin=io.StringIO(),wait=lambda timeout=None:0)
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            (root/'manifest.json').write_text(json.dumps(dict(model_source_sha256=runtime.sha(ROOT/'Packages/CorpusIME/Python/model.py'))))
            (root/'profile.json').write_text(json.dumps(dict(base_arguments=['--dictionary',directory],short_weights=[0]*9+[1],long_weights=[0]*9+[1],short_length=8,model=directory,
                metal_cache_bytes=0,orthography_temperature=1,orthography_mode='lemma',validity={'threshold':0.9})))
            output=io.StringIO()
            with mock.patch.multiple(runtime,Scorer=lambda *_,**__:scorer,Requests=Requests,mx=mock.Mock()),mock.patch.dict(sys.modules,validity=types.SimpleNamespace(Validity=lambda _:judge)), \
                    mock.patch.object(runtime.subprocess,'Popen',lambda *_,**__:search),contextlib.redirect_stdout(output), \
                    mock.patch.object(sys,'argv',['worker.py','--worker','x','--configuration',str(root/'profile.json')]):
                runtime.main()
        found=[json.loads(line[10:]) for line in output.getvalue().splitlines()]
        plain={'surfaces','phrases','doubted','id'}
        self.assertEqual([set(f) for f in found],[plain,plain,plain|{'timings'},plain,plain|{'decoder','origins','doubts'}])
        self.assertEqual({len(f['doubted']) for f in found},{len(found[0]['surfaces'])-1})


    def test_nothing_is_kept_of_protected_and_private_input(self):
        import contextlib
        import io
        import types
        from unittest import mock
        import orthography
        runtime=load('worker.py');words=[];asked=[]
        class Words(orthography.Orthography):
            def __init__(self,*_):self.cache=runtime.OrderedDict();self.mode='lemma';self.tagger=lambda s:[types.SimpleNamespace(surface=s,feature=())];words.append(self)
        class Requests:
            def __init__(self,*_):pass
            def check(self,_):pass
            def send(self,message):self.sent.append(message)
            def ask(self,request):
                asked.append(request)
                if request.get('among') or request.get('written'):return 'OREOREIME:'+json.dumps(dict(surfaces=['亜']))
                return 'OREOREIME:'+json.dumps(dict(alternatives=[dict(surface=request['reading']+s,features=[0]*9) for s in '亜伊']))
            def __iter__(self):
                kept=[]
                for reading,mark in [('あ',{}),('あ',{}),('あ',{'protected':True}),('あ',{'private':True}),('い',{'protected':True}),('い',{'private':True}),('い',{}),('い',{})]:
                    yield dict(reading=reading,limit=9,timed=True,**mark)
                    kept.append(list(words[0].cache))
                self.kept.extend(kept)
                for more in [{'among':['い']},{'written':True}]:
                    for mark in [{},{'protected':True},{'private':True}]:yield dict(reading='あ',limit=9,**more,**mark)
                yield {'cancel':0,'forget':True}
                self.kept.append(list(words[0].cache))
                yield dict(reading='あ',limit=9,timed=True)
        Requests.kept=[];Requests.sent=[]
        scorer=types.SimpleNamespace(scores=lambda texts,_=None:[float(i) for i,_ in enumerate(texts)])
        search=types.SimpleNamespace(stdin=io.StringIO(),wait=lambda timeout=None:0)
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            (root/'manifest.json').write_text(json.dumps(dict(model_source_sha256=runtime.sha(ROOT/'Packages/CorpusIME/Python/model.py'),external_engine_assets_used=False)))
            (root/'profile.json').write_text(json.dumps(dict(base_arguments=['--dictionary',directory],short_weights=[0]*9+[1],long_weights=[0]*9+[1],short_length=8,model=directory,
                metal_cache_bytes=0,orthography_temperature=0.5,orthography_model=directory,orthography_mode='lemma')))
            output=io.StringIO()
            with mock.patch.multiple(runtime,Scorer=lambda *_,**__:scorer,Requests=Requests,mx=mock.Mock()),mock.patch.object(orthography,'Orthography',Words), \
                    mock.patch.object(runtime.subprocess,'Popen',lambda *_,**__:search),contextlib.redirect_stdout(output), \
                    mock.patch.object(sys,'argv',['worker.py','--worker','x','--configuration',str(root/'profile.json')]):
                runtime.main()
        found=[json.loads(line[10:]) for line in output.getvalue().splitlines()]
        # Only an answer from the cache was not searched for.
        self.assertEqual(['search' in f['timings'] for f in found[:8]],[True,False,True,True,True,True,True,False])
        self.assertEqual([f['surfaces'] for f in found[:8]],[found[0]['surfaces']]*4+[found[4]['surfaces']]*4)
        self.assertEqual([len(asked),len(found)],[13,15])
        # The search is told, so that it does not keep the words it looked up.
        self.assertEqual([r.get('protected') for r in asked],[None,True,True,True,True,None]+[None,True,True]*2+[None])
        # Nor is it seen from the spellings that were looked up.
        self.assertEqual(Requests.kept,[['あ亜','あ伊']]*6+[['あ亜','あ伊','い亜','い伊']]*2+[[]])
        # Told to forget, it has no answer to that, tells the search, and searches again.
        self.assertEqual(Requests.sent,[{'cancel':0,'forget':True}])
        self.assertIn('search',found[-1]['timings'])


if __name__=='__main__':unittest.main()
