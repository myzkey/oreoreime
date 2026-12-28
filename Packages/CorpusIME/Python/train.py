#!/usr/bin/env python3
"""Train a new character LM on attributed Wiki source; no teacher IME labels."""
import argparse
from datetime import datetime, timezone
from functools import partial
import hashlib
import importlib.metadata
import json
import math
from pathlib import Path
import shutil
import time
import numpy as np
import mlx.core as mx
import mlx.nn as nn
import mlx.optimizers as optim
from model import CharacterTransformer, token_loss

ROOT=Path(__file__).resolve().parents[3]


def sha(p):
    with p.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--data',type=Path,default=ROOT/'build/data/corpus-neural-data-v5')
    p.add_argument('--output',type=Path,required=True)
    p.add_argument('--steps',type=int,default=24000)
    p.add_argument('--batch-size',type=int,default=32)
    p.add_argument('--checkpoint-every',type=int,default=1000)
    args=p.parse_args()
    if args.output.exists() or args.steps<1 or not 1<=args.batch_size<=128:raise SystemExit('New output and valid training configuration required')
    data_manifest=json.loads((args.data/'manifest.json').read_text())
    for name,entry in data_manifest['artifacts'].items():
        if sha(args.data/name)!=entry['sha256']:raise ValueError('Training data mismatch: '+name)
    if data_manifest['external_engine_assets_used'] is not False:raise ValueError('Independent data required')
    args.output.mkdir(parents=True)
    model_config={'vocabulary':data_manifest['configuration']['vocabulary'],'width':192,'layers':4,'heads':6,'hidden':512}
    (args.output/'config.json').write_text(json.dumps(model_config,indent=2)+'\n')
    shutil.copyfile(args.data/'characters.json',args.output/'characters.json')
    shutil.copytree(args.data/'Licenses',args.output/'Licenses')
    train=np.memmap(args.data/'train.u16',dtype='<u2',mode='r').reshape(-1,129)
    validation=np.memmap(args.data/'validation.u16',dtype='<u2',mode='r').reshape(-1,129)
    mx.random.seed(20261228)
    rng=np.random.default_rng(20261228)
    model=CharacterTransformer(**model_config)
    optimizer=optim.AdamW(learning_rate=.001,betas=[.9,.95],weight_decay=.01)
    mx.eval(model.parameters(),optimizer.state)
    from mlx.utils import tree_flatten
    parameters=sum(v.size for _,v in tree_flatten(model.parameters()))
    state=[model.state,optimizer.state,mx.random.state]
    grad=nn.value_and_grad(model,token_loss)
    @partial(mx.compile,inputs=state,outputs=state)
    def step(batch):
        loss,grads=grad(model,batch)
        grads,_=optim.clip_grad_norm(grads,max_norm=1.0)
        optimizer.update(model,grads)
        return loss
    @partial(mx.compile,inputs=[model.state])
    def validate(batch):return token_loss(model,batch)
    history=[];started=time.perf_counter();best=float('inf');best_step=0;observed_tokens=0
    manifest={'version':6,'started_at':datetime.now(timezone.utc).isoformat(),'external_engine_assets_used':False,'pretrained_weights_used':False,'data_manifest_sha256':sha(args.data/'manifest.json'),'trainer_sha256':sha(Path(__file__)),'model_source_sha256':sha(Path(__file__).with_name('model.py')),'configuration':dict(model_config,steps=args.steps,batch_size=args.batch_size,seed=20261228,parameters=parameters),'tools':{'mlx':importlib.metadata.version('mlx'),'numpy':np.__version__},'status':'training'}
    (args.output/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
    print('New model',parameters,'parameters;',len(train),'source segments; device',mx.default_device(),flush=True)
    for index in range(1,args.steps+1):
        warmup=min(1,index/200)
        cosine=.5*(1+math.cos(math.pi*index/args.steps))
        optimizer.learning_rate=.001*warmup*(.1+.9*cosine)
        batch=np.asarray(train[rng.integers(0,len(train),args.batch_size)],dtype=np.int32)
        observed_tokens+=int((batch[:,1:]!=0).sum())
        loss=step(mx.array(batch));mx.eval(loss,model.parameters(),optimizer.state)
        if index%100==0 or index==1:
            elapsed=time.perf_counter()-started
            entry={'step':index,'loss':float(loss.item()),'elapsed_seconds':elapsed,'source_tokens_sampled':observed_tokens,'tokens_per_second':observed_tokens/elapsed,'peak_bytes':mx.get_peak_memory()}
            print(json.dumps(entry),flush=True)
            history.append(entry)
        if index%args.checkpoint_every==0 or index==args.steps:
            # Validation is source-separated Wikipedia only. No IME benchmark
            # can choose the learning rate, checkpoint or early stopping here.
            vl=[]
            for start in range(0,min(len(validation),640),args.batch_size):
                value=validate(mx.array(np.asarray(validation[start:start+args.batch_size],dtype=np.int32)));mx.eval(value);vl.append(float(value.item()))
            score=sum(vl)/len(vl)
            checkpoint=args.output/f'step-{index:06}.safetensors'
            model.save_weights(str(checkpoint))
            record={'step':index,'validation_nll':score,'checkpoint_sha256':sha(checkpoint)}
            if score<best:best=score;best_step=index;shutil.copyfile(checkpoint,args.output/'best.safetensors')
            history.append(record);print(json.dumps(record),flush=True)
            (args.output/'history.json').write_text(json.dumps(history,indent=2)+'\n')
    manifest.update(status='complete',finished_at=datetime.now(timezone.utc).isoformat(),best_validation_nll=best,best_step=best_step,source_tokens_sampled=observed_tokens,elapsed_seconds=time.perf_counter()-started,peak_bytes=mx.get_peak_memory(),artifacts={f.name:{'sha256':sha(f),'bytes':f.stat().st_size} for f in args.output.iterdir() if f.is_file() and f.name!='manifest.json'})
    (args.output/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')


if __name__=='__main__':main()
