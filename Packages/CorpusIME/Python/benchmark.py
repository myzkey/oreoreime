#!/usr/bin/env python3
"""Capture the exact local decoder pool and compare frozen consensus trials."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import subprocess
import time

ROOT=Path(__file__).resolve().parents[3]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def capture(args):
    from contracts import validate_word_ids
    from orthography import Orthography, compress
    from scorer import Scorer, mx
    from worker import neural_costs, ranked, merge_emoji, merge_symbols, everyday_first,order_names
    config=json.loads(args.configuration.read_text())
    validate_word_ids(config['base_arguments'])
    mx.set_cache_limit(config['metal_cache_bytes'])
    scorer=Scorer(Path(config['model']))
    orthography=Orthography(Path(config['orthography_model']),config['orthography_mode'])
    process=subprocess.Popen([str(args.worker),*config['base_arguments'],'--trace'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
    args.output.mkdir(parents=True,exist_ok=True)
    try:
        for path in args.corpus:
            destination=args.output/(path.stem+'.jsonl')
            if destination.exists():raise ValueError('Refusing overwrite: '+str(destination))
            items=json.loads(path.read_text())
            with destination.open('x') as stream:
                for index,item in enumerate(items):
                    started=time.perf_counter()
                    reading=item['reading']
                    process.stdin.write(json.dumps({'reading':reading,'limit':100},ensure_ascii=False)+'\n');process.stdin.flush()
                    line=process.stdout.readline()
                    if not line.startswith('OREOREIME:'):raise ValueError('Rust capture disconnected')
                    response=json.loads(line[10:]);alternatives=response['alternatives']
                    weights=config['long_weights'] if sum('ぁ'<=c<='ヿ' for c in reading)>config['short_length'] else config['short_weights']
                    neural=neural_costs(scorer,alternatives,weights,config.get('neural_limit'))
                    candidates=ranked(alternatives,neural,weights,reading,orthography,config['orthography_temperature'],None if response.get('symbolCandidates') else config.get('consensus'))
                    candidates=everyday_first(order_names(candidates,response.get('nameSpellings',[])),response.get('everydaySpelling'))
                    candidates=merge_symbols(candidates,reading,response.get('symbolCandidates',[]),response.get('symbolWordPriority',0))
                    candidates=merge_emoji(candidates,response.get('emojiCandidates',[]))
                    entries=sorted(((a['surface'],sum(x*y for x,y in zip([*a['features'],n],weights))) for a,n in zip(alternatives,neural)),key=lambda r:(r[1],r[0]))
                    seen=set();entries=[entry for entry in entries if not(entry[0] in seen or seen.add(entry[0]))][:100]
                    if config['orthography_temperature']<1:
                        entries=compress(entries,[orthography.key(s) for s,_ in entries],config['orthography_temperature'])
                    scores=dict(entries);fallback=max(scores.values())+32
                    record={'item':item,'candidates':candidates,'costs':[scores.get(s,fallback) for s in candidates],
                            'lemmas':[orthography.key(s) for s in candidates],'symbol':bool(response.get('symbolCandidates')),
                            'pool_contains_accepted':any(a['surface'] in item['accepted'] for a in alternatives),
                            'milliseconds':1000*(time.perf_counter()-started)}
                    stream.write(json.dumps(record,ensure_ascii=False)+'\n');stream.flush()
                    if (index+1)%100==0:print(path.stem,index+1,'/',len(items),flush=True)
            metadata={'corpus_sha256':digest(path),'configuration_sha256':digest(args.configuration),'model_manifest_sha256':digest(Path(config['model'])/'manifest.json'),
                      'dictionary_manifest_sha256':digest(Path(config['dictionary'])/'manifest.json'),'worker_sha256':digest(args.worker),'rows':len(items)}
            destination.with_suffix('.meta.json').write_text(json.dumps(metadata,indent=2)+'\n')
            print('Captured',path.stem,len(items),flush=True)
    finally:
        process.stdin.close()
        try:process.wait(timeout=5)
        except subprocess.TimeoutExpired:process.kill();process.wait()


def rank(row,config):
    from reranking import consensus
    if row['symbol']:return row['candidates']
    return consensus(row['candidates'],row['costs'],config,row['lemmas'])


def measure(rows,configuration=None):
    results=[];times=[]
    for row in rows:
        started=time.perf_counter()
        old=row['candidates'];new=rank(row,configuration) if configuration else old
        times.append(1000*(time.perf_counter()-started))
        accepted=row['item']['accepted']
        oldrank=next((i+1 for i,s in enumerate(old) if s in accepted),101)
        newrank=next((i+1 for i,s in enumerate(new) if s in accepted),101)
        results.append(dict(id=row['item']['id'],category=row['item']['category'],old=oldrank,new=newrank,changed=old[0]!=new[0]))
    return {'cases':len(rows),'top1':sum(r['new']==1 for r in results),'top10':sum(r['new']<=10 for r in results),'top100':sum(r['new']<=100 for r in results),
            'gains_top1':[r['id'] for r in results if r['old']!=1 and r['new']==1],
            'losses_top1':[r['id'] for r in results if r['old']==1 and r['new']!=1],
            'losses_top10':[r['id'] for r in results if r['old']<=10 and r['new']>10],
            'changed':sum(r['changed'] for r in results),'extra_p95_ms':sorted(times)[max(0,math.ceil(len(times)*.95)-1)],'results':results}


def screen(args):
    plan=json.loads(args.plan.read_text())
    metadata=json.loads(args.capture.with_suffix('.meta.json').read_text())
    if metadata['corpus_sha256'] != plan['corpora_sha256']['native-scenarios-development']:
        raise ValueError('Only the declared development corpus may select a configuration')
    rows=[json.loads(line) for line in args.capture.read_text().splitlines()]
    if len(rows) != metadata['rows'] or len({r['item']['id'] for r in rows}) != len(rows):
        raise ValueError('Incomplete or duplicate capture')
    rows=[r for r in rows if r['item']['id'] not in plan['excluded_development_ids']]
    trials=[]
    for config in plan['trials']:
        result=measure(rows,config);result['configuration']=config
        trials.append(result)
        print(config['name'],'top1',result['top1'],'gains',len(result['gains_top1']),'losses',len(result['losses_top1']),flush=True)
    eligible=[r for r in trials if r['gains_top1'] and not r['losses_top1'] and not r['losses_top10'] and r['extra_p95_ms'] <= 10]
    best=max(eligible,key=lambda r:(r['top1'],-r['extra_p95_ms'])) if eligible else None
    report={'baseline':measure(rows),'trials':trials,'selected':best['configuration'] if best else None,'plan_sha256':digest(args.plan),'capture_sha256':digest(args.capture)}
    if args.output.exists():raise ValueError('Refusing overwrite')
    args.output.write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n')


def check(args):
    plan=json.loads(args.plan.read_text())
    if plan.get('round') == 2:
        selected=plan['configuration']
    else:
        if args.selection is None:raise ValueError('A frozen development selection is required')
        selected_record=json.loads(args.selection.read_text())
        if selected_record['plan_sha256'] != digest(args.plan):
            raise ValueError('Selection does not match the frozen plan')
        selected=selected_record['selected']
        if selected is None:raise ValueError('No development configuration passed selection')
        if selected not in plan['trials']:raise ValueError('Selected configuration was not declared before evaluation')
    suites={}
    for path in args.capture:
        name=path.stem
        metadata=json.loads(path.with_suffix('.meta.json').read_text())
        expected=plan['corpora_sha256'][name] if plan.get('round') != 2 else (plan['new_evaluation']['sha256'] if name=='context-regression' else digest(ROOT/'Tests/Fixtures'/f'{name}.json'))
        if metadata['corpus_sha256'] != expected:
            raise ValueError('Corpus changed after the plan was frozen')
        rows=[json.loads(line) for line in path.read_text().splitlines()]
        if len(rows)!=metadata['rows'] or len({r['item']['id'] for r in rows})!=len(rows):
            raise ValueError('Incomplete or duplicate capture')
        before=measure(rows);after=measure(rows,selected)
        suites[name]={'before':before,'after':after,'capture_sha256':digest(path)}
        print(name,before['top1'],'->',after['top1'],'gains',len(after['gains_top1']),'losses',len(after['losses_top1']),flush=True)
    passed=all(not r['after']['losses_top1'] and not r['after']['losses_top10'] and r['after']['extra_p95_ms']<=10 for r in suites.values())
    if plan.get('round') == 2:
        passed = passed and sum(r['after']['top1'] for r in suites.values()) > sum(r['before']['top1'] for r in suites.values())
    report={'configuration':selected,'passed':passed,'suites':suites,'plan_sha256':digest(args.plan),'selection_sha256':digest(args.selection) if args.selection else None}
    if args.output.exists():raise ValueError('Refusing overwrite')
    args.output.write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n')


def replay(args):
    import sys
    config=json.loads(args.configuration.read_text())
    process=subprocess.Popen([sys.executable,str(Path(__file__).with_name('worker.py')),'--worker',str(args.worker),'--configuration',str(args.configuration)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
    output={'configuration_sha256':digest(args.configuration),'worker_sha256':digest(args.worker),'suites':{},'passed':True}
    try:
        for path in args.capture:
            rows=[json.loads(line) for line in path.read_text().splitlines()]
            count=0;timings=[]
            for row in rows:
                started=time.perf_counter()
                process.stdin.write(json.dumps({'reading':row['item']['reading'],'limit':100},ensure_ascii=False)+'\n');process.stdin.flush()
                line=process.stdout.readline()
                if not line.startswith('OREOREIME:'):raise ValueError('Replay worker disconnected')
                actual=json.loads(line[10:])['surfaces']
                expected=rank(row,config['consensus']) if config.get('consensus') else row['candidates']
                if actual != expected:raise ValueError('Runtime/capture ordering differs: '+row['item']['id'])
                count+=1;timings.append(1000*(time.perf_counter()-started))
                if count%200==0:print('Replayed',path.stem,count,'/',len(rows),flush=True)
            output['suites'][path.stem]={'cases':count,'exact_matches':count,'p95_ms':sorted(timings)[math.ceil(count*.95)-1]}
            print('Replay verified',path.stem,count,flush=True)
    finally:
        process.stdin.close()
        try:process.wait(timeout=5)
        except subprocess.TimeoutExpired:process.kill();process.wait()
    if args.output.exists():raise ValueError('Refusing overwrite')
    args.output.write_text(json.dumps(output,ensure_ascii=False,indent=2)+'\n')


def freeze_plan(args):
    paths={p.stem:p for p in args.corpus}
    if 'native-scenarios-development' not in paths:
        raise ValueError('The declared development corpus is required')
    corpora={name:json.loads(path.read_text()) for name,path in paths.items()}
    reserved={item['reading'] for name,items in corpora.items() if name!='native-scenarios-development' for item in items}
    excluded=[item['id'] for item in corpora['native-scenarios-development'] if item['reading'] in reserved]
    trials=[dict(name=f'character-{strength}-{temperature}',strength=strength,temperature=temperature,metric='character',support=16,decision=8) for strength in [1,2,4,8] for temperature in [1,3]]
    trials += [dict(name=f'lemma-{strength}-2',strength=strength,temperature=2,metric='lemma',support=16,decision=8) for strength in [2,4]]
    plan={'corpora_sha256':{name:digest(path) for name,path in paths.items()},'excluded_development_ids':excluded,'trials':trials,
          'selection':'Development only, strict top1 gain and zero top1/top10 losses. Then a single evaluation of the selected configuration.',
          'latency_gate':'Added p95 <=10ms; exact runtime replay and end-to-end latency verification before adoption.'}
    if args.output.exists():raise ValueError('Refusing overwrite')
    args.output.parent.mkdir(parents=True,exist_ok=True)
    args.output.write_text(json.dumps(plan,ensure_ascii=False,indent=2)+'\n')


def percentile(values,fraction):
    return sorted(values)[max(0,math.ceil(len(values)*fraction)-1)] if values else 0.0


def resident_megabytes(pid):
    output=subprocess.run(['ps','-o','rss=','-p',str(pid)],capture_output=True,text=True,check=True).stdout
    return int(output)/1024


def keystroke_prefixes(readings,sentences):
    """Every prefix, in typing order, of evenly spaced sentences."""
    if sentences<1 or not readings:return []
    step=max(1,len(readings)//sentences)
    return [(reading,length) for reading in readings[::step][:sentences] for length in range(1,len(reading)+1)]


def shard(items,specification):
    """Evenly spaced part INDEX of COUNT, so output checks can run in parallel."""
    index,count=(int(v) for v in specification.split('/'))
    if not 0<=index<count:raise ValueError('Shard must be INDEX/COUNT')
    return items[index::count]


def time_summary(rows):
    return {stage:{'p50':percentile([r['ms'][stage] for r in rows],.5),'p95':percentile([r['ms'][stage] for r in rows],.95),
                   'max':max(r['ms'][stage] for r in rows)} for stage in rows[0]['ms']} if rows else {}


def startup_times(args,runs=3):
    """Launch the production worker and time its first response."""
    import sys
    times=[]
    for _ in range(runs):
        started=time.perf_counter()
        process=subprocess.Popen([sys.executable,str(Path(__file__).with_name('worker.py')),'--worker',str(args.worker),'--configuration',str(args.configuration)],
                                 stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
        try:
            process.stdin.write(json.dumps({'reading':'にほんご','limit':100},ensure_ascii=False)+'\n');process.stdin.flush()
            if not process.stdout.readline().startswith('OREOREIME:'):raise ValueError('Worker failed to start')
            times.append(1000*(time.perf_counter()-started))
        finally:
            process.stdin.close()
            try:process.wait(timeout=5)
            except subprocess.TimeoutExpired:process.kill();process.wait()
    return times


def profile(args):
    """Record uncached per-stage latency and the complete output of every request."""
    import os
    from contracts import validate_word_ids
    from orthography import Orthography
    from scorer import Scorer, mx
    from worker import neural_costs, ranked, merge_emoji, merge_symbols, everyday_first,order_names, normalized
    if args.output.exists():raise ValueError('Refusing overwrite')
    config=json.loads(args.configuration.read_text())
    validate_word_ids(config['base_arguments'])
    report={'configuration':config,'configuration_sha256':digest(args.configuration),'worker_sha256':digest(args.worker),
            'corpora_sha256':{path.stem:digest(path) for path in args.corpus},'startup_ms':startup_times(args),'suites':{}}
    mx.set_cache_limit(config['metal_cache_bytes'])
    scorer=Scorer(Path(config['model']))
    orthography=Orthography(Path(config['orthography_model']),config['orthography_mode'])
    process=subprocess.Popen([str(args.worker),*config['base_arguments'],'--trace'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)

    def convert(reading):
        key=normalized(reading)
        t0=time.perf_counter()
        process.stdin.write(json.dumps({'reading':reading,'limit':100},ensure_ascii=False)+'\n');process.stdin.flush()
        line=process.stdout.readline()
        if not line.startswith('OREOREIME:'):raise ValueError('Rust profile disconnected')
        response=json.loads(line[10:]);alternatives=response['alternatives']
        t1=time.perf_counter()
        weights=config['long_weights'] if sum('ぁ'<=c<='ヿ' for c in key)>config['short_length'] else config['short_weights']
        neural=neural_costs(scorer,alternatives,weights,config.get('neural_limit'))
        t2=time.perf_counter()
        symbols=response.get('symbolCandidates',[])
        candidates=ranked(alternatives,neural,weights,key,orthography,config['orthography_temperature'],None if symbols else config.get('consensus'))
        candidates=merge_emoji(merge_symbols(everyday_first(order_names(candidates,response.get('nameSpellings',[])),response.get('everydaySpelling')),key,symbols,response.get('symbolWordPriority',0)),response.get('emojiCandidates',[]))
        t3=time.perf_counter()
        search=hashlib.sha256(json.dumps(alternatives,ensure_ascii=False,sort_keys=True).encode()).hexdigest()
        return {'candidates':candidates,'search_sha256':search,'pool':len(alternatives),
                'ms':{'search':response['searchMilliseconds'],'rust':1000*(t1-t0),'neural':1000*(t2-t1),'rank':1000*(t3-t2),'total':1000*(t3-t0)}}

    try:
        convert('にほんご')
        report['resident_mb_start']={'rust':resident_megabytes(process.pid),'python':resident_megabytes(os.getpid())}
        suites={path.stem:[dict(id=i['id'],reading=i['reading'],accepted=i['accepted']) for i in json.loads(path.read_text())] for path in args.corpus}
        if args.keystrokes:
            longest=max(suites.values(),key=lambda items:percentile([len(i['reading']) for i in items],.5))
            suites['keystrokes']=[dict(id=f'{reading}:{length}',reading=reading[:length],accepted=[]) for reading,length in
                                  keystroke_prefixes([i['reading'] for i in longest],args.keystrokes)]
        for name,items in suites.items():
            items=shard(items,args.shard)
            if not items:continue
            rows=[{**item,**convert(item['reading'])} for item in items]
            report['suites'][name]={'cases':len(rows),'latency':time_summary(rows),'rows':rows}
            total=report['suites'][name]['latency']['total']
            print(f"{name}: {len(rows)} cases, total p50 {total['p50']:.1f} ms, p95 {total['p95']:.1f} ms",flush=True)
        report['resident_mb_end']={'rust':resident_megabytes(process.pid),'python':resident_megabytes(os.getpid())}
    finally:
        process.stdin.close()
        try:process.wait(timeout=5)
        except subprocess.TimeoutExpired:process.kill();process.wait()
    args.output.parent.mkdir(parents=True,exist_ok=True)
    args.output.write_text(json.dumps(report,ensure_ascii=False)+'\n')


def compare_rows(before,after):
    """Compare two profiles of the same requests, case by case."""
    if [(r['id'],r['reading'],r['accepted']) for r in before]!=[(r['id'],r['reading'],r['accepted']) for r in after]:
        raise ValueError('Profiles contain different requests')
    def position(row):return next((i+1 for i,s in enumerate(row['candidates']) if s in row['accepted']),101)
    pairs=list(zip(before,after));labelled=[(position(a),position(b),a['id']) for a,b in pairs if a['accepted']]
    result={'cases':len(pairs),'same_search':sum(a['search_sha256']==b['search_sha256'] for a,b in pairs),
            'same_candidates':sum(a['candidates']==b['candidates'] for a,b in pairs),
            'same_top10':sum(a['candidates'][:10]==b['candidates'][:10] for a,b in pairs),
            'same_top1':sum(a['candidates'][:1]==b['candidates'][:1] for a,b in pairs),
            'changed_top1':[{'id':a['id'],'before':a['candidates'][0],'after':b['candidates'][0]} for a,b in pairs if a['candidates'][:1]!=b['candidates'][:1]]}
    for limit in [1,10,100]:
        result[f'top{limit}']=[sum(a<=limit for a,_,_ in labelled),sum(b<=limit for _,b,_ in labelled)]
        result[f'losses_top{limit}']=[i for a,b,i in labelled if a<=limit<b]
        result[f'gains_top{limit}']=[i for a,b,i in labelled if b<=limit<a]
    return result


def parity_failures(suites,exact,top1_agreement=.999,top1_drop=1,top100_drop=0):
    """Return gate violations. Exact mode is for refactoring; otherwise the declared tolerances apply."""
    if exact:
        return [f"{name}: {r['cases']-min(r['same_search'],r['same_candidates'])} outputs differ" for name,r in suites.items()
                if min(r['same_search'],r['same_candidates'])!=r['cases']]
    failures=[]
    labelled={name:r for name,r in suites.items() if name!='keystrokes'}
    cases=sum(r['cases'] for r in labelled.values());same=sum(r['same_top1'] for r in labelled.values())
    if cases and same/cases<top1_agreement:failures.append(f'top1 agreement {same}/{cases}')
    for limit,allowed in [(1,top1_drop),(10,0),(100,top100_drop)]:
        drop=sum(r[f'top{limit}'][0]-r[f'top{limit}'][1] for r in labelled.values())
        if drop>allowed:failures.append(f'top{limit} accepted count fell by {drop}, allowed {allowed}')
    return failures


def load_profiles(paths):
    """Combine shards made with one worker, configuration and corpus set."""
    parts=[json.loads(p.read_text()) for p in paths];merged=parts[0]
    for part in parts[1:]:
        if any(part[k]!=merged[k] for k in ['worker_sha256','configuration_sha256','corpora_sha256']):raise ValueError('Shards come from different runs')
        for name,suite in part['suites'].items():
            merged['suites'].setdefault(name,{'rows':[]})['rows']+=suite['rows']
    for suite in merged['suites'].values():
        suite['rows'].sort(key=lambda r:r['id'])  # Shard counts may differ between runs.
        if len({r['id'] for r in suite['rows']})!=len(suite['rows']):raise ValueError('Duplicate requests in shards')
        suite['cases']=len(suite['rows']);suite['latency']=time_summary(suite['rows'])
    return merged


def parity(args):
    if args.output.exists():raise ValueError('Refusing overwrite')
    before,after=load_profiles(args.before),load_profiles(args.after)
    if before['corpora_sha256']!=after['corpora_sha256'] or before['suites'].keys()!=after['suites'].keys():
        raise ValueError('Profiles use different corpora')
    suites={name:compare_rows(before['suites'][name]['rows'],after['suites'][name]['rows']) for name in before['suites']}
    failures=parity_failures(suites,args.exact,args.top1_agreement,args.top1_drop,args.top100_drop)
    for name,r in suites.items():
        r['latency']={'before':before['suites'][name]['latency'],'after':after['suites'][name]['latency']}
        a,b=(r['latency'][k]['total'] for k in ['before','after'])
        print(f"{name}: same top1 {r['same_top1']}/{r['cases']}, top10 {r['same_top10']}, all {r['same_candidates']}, search {r['same_search']}; "
              f"accepted top1 {r['top1']}, top10 {r['top10']}, top100 {r['top100']}; "
              f"p50 {a['p50']:.1f}->{b['p50']:.1f} ms, p95 {a['p95']:.1f}->{b['p95']:.1f} ms")
    report={'passed':not failures,'failures':failures,'exact':args.exact,'before_sha256':[digest(p) for p in args.before],'after_sha256':[digest(p) for p in args.after],'suites':suites}
    args.output.write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n')
    if failures:raise SystemExit('FAIL '+'; '.join(failures))
    print('PASS')


def main():
    p=argparse.ArgumentParser(description=__doc__);commands=p.add_subparsers(dest='command',required=True)
    c=commands.add_parser('capture');c.add_argument('--corpus',type=Path,nargs='+',required=True);c.add_argument('--configuration',type=Path,required=True);c.add_argument('--worker',type=Path,required=True);c.add_argument('--output',type=Path,required=True)
    c=commands.add_parser('screen');c.add_argument('--capture',type=Path,required=True);c.add_argument('--plan',type=Path,required=True);c.add_argument('--output',type=Path,required=True)
    c=commands.add_parser('check');c.add_argument('--capture',type=Path,nargs='+',required=True);c.add_argument('--plan',type=Path,required=True);c.add_argument('--selection',type=Path);c.add_argument('--output',type=Path,required=True)
    c=commands.add_parser('replay');c.add_argument('--capture',type=Path,nargs='+',required=True);c.add_argument('--configuration',type=Path,required=True);c.add_argument('--worker',type=Path,required=True);c.add_argument('--output',type=Path,required=True)
    c=commands.add_parser('plan');c.add_argument('--corpus',type=Path,nargs='+',required=True);c.add_argument('--output',type=Path,required=True)
    c=commands.add_parser('profile');c.add_argument('--corpus',type=Path,nargs='+',required=True);c.add_argument('--configuration',type=Path,required=True);c.add_argument('--worker',type=Path,required=True);c.add_argument('--output',type=Path,required=True);c.add_argument('--keystrokes',type=int,default=0,help='Also convert every prefix of this many sentences');c.add_argument('--shard',default='0/1',help='INDEX/COUNT; parallel shards are for output checks, not latency')
    c=commands.add_parser('parity');c.add_argument('--before',type=Path,nargs='+',required=True);c.add_argument('--after',type=Path,nargs='+',required=True);c.add_argument('--output',type=Path,required=True);c.add_argument('--exact',action='store_true');c.add_argument('--top1-agreement',type=float,default=.999);c.add_argument('--top1-drop',type=int,default=1);c.add_argument('--top100-drop',type=int,default=0)
    args=p.parse_args();{'profile':profile,'parity':parity,'capture':capture,'screen':screen,'check':check,'replay':replay,'plan':freeze_plan}[args.command](args)


if __name__=='__main__':main()
