import importlib.util
from pathlib import Path
import unittest

PATH=Path(__file__).resolve().parents[2]/'Packages/CorpusIME/Python/reranking.py'
spec=importlib.util.spec_from_file_location('reranking',PATH)
ranking=importlib.util.module_from_spec(spec);spec.loader.exec_module(ranking)


class ConsensusTests(unittest.TestCase):
    def test_consensus_can_reject_an_isolated_outlier_without_losing_candidates(self):
        text=['全く別の候補','写真を撮る','写真を撮ります','写真を撮りました']
        result=ranking.consensus(text,[0,.1,.2,.3],dict(strength=4,temperature=2))
        self.assertNotEqual(result[0],text[0])
        self.assertEqual(set(result),set(text))

    def test_zero_strength_identity_confident_winner_and_top_ten_preservation(self):
        text=[f'候補{i}' for i in range(100)]
        self.assertEqual(ranking.consensus(text,list(range(100)),dict(strength=0,temperature=1)),text)
        result=ranking.consensus(text,[0]+[100]*99,dict(strength=8,temperature=3))
        self.assertEqual(result,text)
        result=ranking.consensus(text,[0]*100,dict(strength=8,temperature=3))
        self.assertEqual(set(result[:10]),set(text[:10]))
        self.assertEqual(result[10:],text[10:])

    def test_lemma_equivalence_and_invalid_configurations(self):
        text=['別','撮る','とる','撮ります']
        result=ranking.consensus(text,[0,.1,.2,.3],dict(strength=4,temperature=2,metric='lemma'),['a','b','b','b'])
        self.assertEqual(result[0],'撮る')
        for config in [dict(strength=-1,temperature=1),dict(strength=1,temperature=0),dict(strength=1,temperature=1,decision=11)]:
            with self.assertRaises(ValueError):ranking.consensus(text,[0,.1,.2,.3],config)
        with self.assertRaises(ValueError):ranking.consensus(text,[0]*3,dict(strength=1,temperature=1))

    def test_zero_overlap_lemmas_do_not_invent_consensus(self):
        texts=['漢字','感じ','幹事','監事']
        result=ranking.consensus(texts,[0,.1,.2,.3],dict(strength=4,temperature=2,metric='lemma'),['one','two','three','four'])
        self.assertEqual(result,texts)

    def test_finite_scores_and_candidate_retention_over_many_distributions(self):
        import random
        rng=random.Random(20261228)
        texts=[f'候補{n}' for n in range(100)]
        for _ in range(30):
            scores=[rng.uniform(-100,100) for _ in texts]
            result=ranking.consensus(texts,scores,dict(strength=8,temperature=3))
            self.assertEqual(set(result[:10]),set(texts[:10]))
            self.assertEqual(result[10:],texts[10:])
        for bad in [float('nan'),float('inf')]:
            with self.assertRaises(ValueError):ranking.consensus(['a','b'],[0,bad],dict(strength=4,temperature=2))

    def test_evaluation_corpus_cannot_be_used_for_parameter_selection(self):
        import argparse
        import json
        import tempfile
        benchmark_spec=importlib.util.spec_from_file_location('benchmark',PATH.with_name('benchmark.py'))
        benchmark=importlib.util.module_from_spec(benchmark_spec);benchmark_spec.loader.exec_module(benchmark)
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);capture=root/'evaluation.jsonl';plan=root/'plan.json'
            capture.with_suffix('.meta.json').write_text(json.dumps({'corpus_sha256':'evaluation'}))
            plan.write_text(json.dumps({'corpora_sha256':{'native-scenarios-development':'development'}}))
            with self.assertRaisesRegex(ValueError,'Only the declared development'):
                benchmark.screen(argparse.Namespace(plan=plan,capture=capture,output=root/'out.json'))

    def test_pos_constraint_blocks_changed_syntax_but_keeps_lexical_improvements(self):
        cfg=dict(strength=4,temperature=2,metric='lemma',same_pos=True)
        texts=['original','variant-a','variant-b']
        changed=[[['名詞','one'],['助動詞','だ']],[['名詞','two']],[['名詞','two']]]
        self.assertEqual(ranking.consensus(texts,[0,.1,.2],cfg,changed),texts)
        same=[[['動詞','one']],[['動詞','two']],[['動詞','two']]]
        self.assertEqual(ranking.consensus(texts,[0,.1,.2],cfg,same)[0],'variant-a')


if __name__=='__main__':unittest.main()
