#!/usr/bin/env python3
"""Score saved candidate strings with the source-trained character transformer.

This does not generate candidates or use accepted answers. A fixed-pool score
screen is not an end-to-end conversion result; the runtime must be replayed.
"""
import argparse
import hashlib
import json
from pathlib import Path
import time
import numpy as np
import mlx.core as mx
import mlx.nn as nn
from model import CharacterTransformer


def sha(p):
    with p.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()


class Scorer:
    # Every token needs a probability for each of 8192 characters, so this and
    # not the size of the model decides how much memory scoring takes.
    def __init__(self,path,bucketed=True,batch_tokens=1024):
        manifest=json.loads((path/'manifest.json').read_text())
        if manifest.get('status')!='complete' or manifest['pretrained_weights_used'] is not False or manifest['external_engine_assets_used'] is not False:raise ValueError('Complete source-only model required')
        for name in ['best.safetensors','characters.json','config.json']:
            if sha(path/name)!=manifest['artifacts'][name]['sha256']:raise ValueError('Model mismatch')
        self.model=CharacterTransformer(**json.loads((path/'config.json').read_text()))
        self.bucketed=bucketed;self.batch_tokens=batch_tokens
        self.model.load_weights(str(path/'best.safetensors'));self.model.eval()
        self.ids={c:i for i,c in enumerate(json.loads((path/'characters.json').read_text())) if c is not None}
        mx.eval(self.model.parameters())
        @mx.compile
        def cost(batch):
            target=batch[:,1:]
            losses=nn.losses.cross_entropy(self.model(batch[:,:-1]).astype(mx.float32),target,reduction='none')
            # An unseen glyph is not a cheap substitute for an actual character.
            losses=mx.where(target==3,mx.maximum(losses,16.0),losses)
            return (losses*(target!=0)).sum(axis=1)
        self.cost=cost

    def scores(self,texts,check=lambda:None):
        # One batch is the most that is computed after a request was given up.
        chunks=[];owners=[]
        for i,text in enumerate(texts):
            for start in range(0,max(1,len(text)),127):
                values=[1]+[self.ids.get(c,3) for c in text[start:start+127]]+[2]
                chunks.append(values);owners.append(i)
        result=[0.0]*len(texts)
        if self.bucketed:
            indices=sorted(range(len(chunks)),key=lambda i:len(chunks[i]))
            chunks=[chunks[i] for i in indices];owners=[owners[i] for i in indices]
        def width_of(row):
            return 1+min(128,8*((len(row)-1+7)//8)) if self.bucketed else 129
        start=0
        while start<len(chunks):
            check()
            # Few different shapes: each one is compiled once.
            rows=64
            while rows>8 and rows*(max(map(width_of,chunks[start:start+rows]))-1)>self.batch_tokens:rows//=2
            batch=chunks[start:start+rows];count=len(batch);width=max(map(width_of,batch))
            batch=[row+[0]*(width-len(row)) for row in batch]
            batch += [[0]*width]*(rows-count)
            values=self.cost(mx.array(np.asarray(batch,dtype=np.int32)));mx.eval(values)
            for owner,value in zip(owners[start:start+count],values.tolist()):result[owner]+=value
            start+=count
        return result


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('capture',type=Path)
    p.add_argument('--model',type=Path,required=True)
    p.add_argument('--output',type=Path,required=True)
    args=p.parse_args()
    if args.output.exists():raise SystemExit('Refusing overwrite')
    report=json.loads(args.capture.read_text());rows=report['results']
    texts=sorted({a['surface'] for r in rows for a in r['alternatives']})
    scorer=Scorer(args.model);started=time.perf_counter();scores={}
    for start in range(0,len(texts),4096):
        current=texts[start:start+4096]
        scores.update(zip(current,scorer.scores(current)))
        print('Scored',min(len(texts),start+4096),'/',len(texts),'strings',flush=True)
    for row in rows:
        for a in row['alternatives']:a['neural_cost']=scores[a['surface']]
    report['neural_scoring']={'capture_sha256':sha(args.capture),'model_manifest_sha256':sha(args.model/'manifest.json'),'scorer_sha256':sha(Path(__file__)),'unique_strings':len(texts),'elapsed_seconds':time.perf_counter()-started,'scope':'fixed candidate pool scoring only; original candidate order retained until weight selection and runtime replay'}
    args.output.write_text(json.dumps(report,ensure_ascii=False)+'\n')


if __name__=='__main__':main()
