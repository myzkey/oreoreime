"""Small randomly initialized character transformer; no pretrained parameters."""
import math
import mlx.core as mx
import mlx.nn as nn


class Block(nn.Module):
    def __init__(self, width=96, heads=3, hidden=256):
        super().__init__()
        self.heads=heads
        self.attention_norm=nn.RMSNorm(width)
        self.qkv=nn.Linear(width,3*width,bias=False)
        self.attention_out=nn.Linear(width,width,bias=False)
        self.ff_norm=nn.RMSNorm(width)
        self.ff_in=nn.Linear(width,2*hidden,bias=False)
        self.ff_out=nn.Linear(hidden,width,bias=False)

    def __call__(self,x):
        b,t,d=x.shape
        q,k,v=mx.split(self.qkv(self.attention_norm(x)),3,axis=-1)
        q,k,v=[a.reshape(b,t,self.heads,d//self.heads).transpose(0,2,1,3) for a in [q,k,v]]
        a=mx.fast.scaled_dot_product_attention(q,k,v,scale=1/math.sqrt(d//self.heads),mask='causal')
        x=x+self.attention_out(a.transpose(0,2,1,3).reshape(b,t,d))
        gate,value=mx.split(self.ff_in(self.ff_norm(x)),2,axis=-1)
        return x+self.ff_out(nn.silu(gate)*value)


class CharacterTransformer(nn.Module):
    def __init__(self,vocabulary=8192,width=96,layers=2,heads=3,hidden=256):
        super().__init__()
        self.tokens=nn.Embedding(vocabulary,width)
        self.positions=nn.Embedding(128,width)
        self.blocks=[Block(width,heads,hidden) for _ in range(layers)]
        self.output_norm=nn.RMSNorm(width)

    def __call__(self,ids):
        x=self.tokens(ids)+self.positions(mx.arange(ids.shape[1]))
        for block in self.blocks:x=block(x)
        return self.output_norm(x)@self.tokens.weight.T


def token_loss(model,batch):
    logits=model(batch[:,:-1])
    target=batch[:,1:]
    losses=nn.losses.cross_entropy(logits.astype(mx.float32),target,reduction='none')
    mask=target!=0
    return (losses*mask).sum()/mx.maximum(mask.sum(),1)
