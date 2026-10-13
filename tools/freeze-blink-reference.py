"""Freeze Project_Xs and current production adapters before their C++ migration."""
import base64
import contextlib
import hashlib
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import zipfile

import cv2
import numpy as np

ROOT=Path(__file__).resolve().parents[1]
REVISION='3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DEST=ROOT/'tests/fixtures/blink'
DEST.mkdir(parents=True,exist_ok=True)
archive=subprocess.check_output(['git','archive','--format=zip',REVISION,'runtime/python','third_party/Project_Xs'],cwd=ROOT)
cases=[]
with tempfile.TemporaryDirectory(prefix='blink-frozen-') as folder:
    with zipfile.ZipFile(io.BytesIO(archive)) as source:source.extractall(folder)
    sys.path.insert(0,str(Path(folder)/'runtime/python'))
    from blink_core import Xorshift,BlinkDetector,decode_eye,match_eye,recover,seed_payload,rngtool
    from blink_timing import TimelineClock,BlinkTracking

    def record(kind,name,params,operation):
        row={'kind':kind,'id':name,'params':params}
        try:
            with contextlib.redirect_stderr(io.StringIO()):row['result']=operation()
        except Exception as error:row['error']={'type':type(error).__name__,'message':str(error)}
        cases.append(row)

    seed=[0x12345678,0x87654321,0x87654321,0x12345678]
    randomizer=random.Random(731)
    for i in range(25):
        words=seed if i==0 else [randomizer.getrandbits(32) for _ in range(4)]
        count=[0,1,2,3,4,127,128,129,65536,1000000][i%10]
        def run_rng():
            rng=Xorshift(*words);rng.advance(count)
            state=seed_payload(rng)
            return {'state':state,'values':[rng.next() for _ in range(16)],'float':rng.rangefloat(3,12),'after':seed_payload(rng)}
        record('rng','rng/'+str(i),{'seed':words,'advance':count},run_rng)

    for mode in ['recover','munchlax']:
        for count in [1,2,3]:
            points=[[.01,0,True],[.4,.1,True],[.9,.2,True],[1,.3,True],[-1,.4,True],
                    [.6,1.017,False],[.6,1.017,True],[1,1.217,True],[.6,1.317,True],
                    [.6,1.367,True],[.6,1.75,False],[1,2.0,True],[.6,2.5425,True],
                    [.6,3.3,False],[.6,5.085,True],[1,5.886,False],[.6,7,True]]
            def detect():
                detector=BlinkDetector(mode,.9,count,0);result=[]
                for score,timestamp,changed in points:
                    detector.feed(score,timestamp,changed)
                    result.append({'state':detector.state,'blinks':detector.blinks.copy(),'intervals':detector.intervals.copy(),
                                   'offset':detector.offset,'previous':detector.previous,'done':detector.done})
                return result
            record('detector',f'detector/{mode}/{count}',{'mode':mode,'threshold':.9,'count':count,'started':0,'points':points},detect)

    def observations(words,count=40,npc=0,start=0):
        rng=Xorshift(*words);rng.advance(start);blinks=[];intervals=[];last=0;elapsed=0
        while len(blinks)<count:
            value=rng.next()
            if value&14==0:blinks.append(value&1);intervals.append(elapsed-last);last=elapsed
            rng.advance(npc);elapsed+=1
        return blinks,intervals

    def recovery(name,config,blinks,intervals):
        record('recover',name,{'config':config,'blinks':blinks,'intervals':intervals},lambda:recover(config,blinks,intervals)[1])
    base={'mode':'recover','npc':0,'noisy':False,'seed':[f'{s:08X}' for s in seed],'searchMin':0,'searchMax':10000}
    for i in range(3):
        words=seed if i==0 else [randomizer.getrandbits(32) for _ in range(4)]
        for npc in [0,1,2]:
            b,v=observations(words,npc=npc,start=i*111)
            recovery(f'recover/{i}/{npc}',{**base,'npc':npc},b,v)
        b,v=observations(seed,count=7,start=i*1500)
        recovery(f'reidentify/{i}',{**base,'mode':'reidentify','searchMin':i*1500},b,v)
        recovery(f'reidentify/end/{i}',{**base,'mode':'reidentify','searchMax':i*1500+10},b,v)
        rng=Xorshift(*words)
        intervals=[1.0]+[rngtool.randrange(rng.next(),100,370)/30-.048 for _ in range(63)]
        recovery(f'munchlax/{i}',{**base,'mode':'munchlax'},[],intervals)
    for start,end in [(1500,4000),(0,100000),(900,905)]:
        b,v=observations(seed,count=20,start=1500)
        recovery(f'noisy/{start}/{end}',{**base,'mode':'reidentify','noisy':True,'searchMin':start,'searchMax':end},b,v)
    b,v=observations(seed)
    recovery('invalid/final-blink',base,b[:-1]+[b[-1]^1],v)
    recovery('invalid/all-zero',base,[0]*40,v)
    recovery('invalid/too-few',base,[],[])
    recovery('invalid/munchlax-few',{**base,'mode':'munchlax'},[],[1]*63)
    recovery('invalid/no-match',{**base,'mode':'reidentify','searchMax':500},[0]*7,[0]+[100]*6)

    configs=[{'mode':'recover','npc':1,'menuClose':True},
             {'mode':'recover','npc':0,'menuClose':False,'timeDelay':.8,'advanceDelay':13,'advanceDelay2':27,'timelineNpc':2,'pokemonNpc':2},
             {'mode':'reidentify','npc':0,'noisy':True,'timeDelay':.8,'advanceDelay':41,'advanceDelay2':48,'timelineNpc':-1,'pokemonNpc':0},
             {'mode':'munchlax','npc':0}]
    for i,config in enumerate(configs):
        for difference in [.5,1.5,2.5,-1]:
            commands=[{'now':100.0},{'request':True}]+[{'now':100+j*1.018+offset} for j in range(1,30) for offset in [-1e-6,0,1e-6]]+[{'now':199.0},{'request':True}]
            def timing():
                tracker=BlinkTracking(Xorshift(*seed),config,1500 if i==2 else None,100-difference,100.)
                result={'initial':tracker.initial,'updates':[]}
                for item in commands:
                    value={'accepted':tracker.request_timeline()} if 'request' in item else tracker.update(item['now'])
                    result['updates'].append({'value':value,'countdownZeroAt':tracker.countdown_zero_at,
                                              'delay2ZeroAt':tracker.timeline.delay2_zero_at if tracker.timeline else None,
                                              'delay2At':tracker.timeline.delay2_at if tracker.timeline else None})
                return result
            record('tracking',f'tracking/{i}/{difference}',{'seed':seed,'config':config,'matchedAdvance':1500 if i==2 else None,'offset':100-difference,'now':100,'commands':commands},timing)

    assets={}
    def png(name,pixels):
        data=cv2.imencode('.png',pixels)[1].tobytes();file=DEST/(name+'.png')
        if file.exists():assert file.read_bytes()==data,'Changed fixed pixels: '+name
        file.write_bytes(data);assets[name]={'file':file.name,'sha256':hashlib.sha256(data).hexdigest()}
        return base64.b64encode(data).decode('ascii')
    eye=np.random.default_rng(7).integers(0,256,(12,16),dtype=np.uint8)
    noise=np.random.default_rng(8).integers(0,256,eye.shape,dtype=np.uint8)
    closed=(eye.astype(float)*.55+noise.astype(float)*.45).astype(np.uint8)
    eye64=png('eye',eye);png('open-frame',cv2.cvtColor(eye,cv2.COLOR_GRAY2BGR));png('closed-frame',cv2.cvtColor(closed,cv2.COLOR_GRAY2BGR))
    screen=np.zeros((80,100,3),np.uint8);screen[27:39,33:49]=cv2.cvtColor(eye,cv2.COLOR_GRAY2BGR);png('screen',screen)
    for name,pixels in [('blank',np.zeros((10,10),np.uint8)),('tiny',np.zeros((1,1),np.uint8)),('large',np.zeros((513,12),np.uint8))]:
        encoded=png(name,pixels)
        record('decode',f'decode/{name}',{'asset':name},lambda:decode_eye(encoded).shape)
    record('decode','decode/valid',{'asset':'eye'},lambda:list(decode_eye('data:image/png;base64,'+eye64).shape))
    for data in ['abc','A','!!!!','AAA=zzz','AA==\n','　AAAA','A=AA','====']:
        record('decode','decode/base64/'+repr(data),{'data':data},lambda:list(decode_eye(data).shape))
    for index,roi in enumerate([dict(x=25,y=20,width=40,height=30),dict(x=95,y=70,width=40,height=30),dict(x=0,y=0,width=10,height=10),dict(x=0,y=0,width=100,height=80)]):
        def matching():
            score,location,gray=match_eye(screen,eye,roi)
            return {'score':score,'location':location,'graySha256':hashlib.sha256(gray.tobytes()).hexdigest()}
        record('match',f'match/{index}',{'image':'screen','eye':'eye','roi':roi},matching)

    # Full virtual-time frame replay: use the original host, including progress cadence,
    # source-time quantization, final single/double wait and RNG catch-up.
    from unittest.mock import patch
    sys.path.insert(0,str(ROOT/'runtime/clients'))
    import blink_host
    from frames import Frame
    b,v=observations(seed);events=[];timestamp=2
    for index,blink in enumerate(b):
        timestamp+=v[index]*1.017 if index else 0;events.extend([[timestamp,True],[timestamp+.15,False]])
        if blink:events.extend([[timestamp+.35,True],[timestamp+.5,False]])
    events.append([timestamp+.8,False]);clock=[0.];output=[];frames=[]
    class ReplayFrames:
        def __init__(self,descriptor):self.sequence=0;self.time=0.;self.closed=False;self.index=0
        def __enter__(self):return self
        def __exit__(self,*args):pass
        def read(self,**kwargs):
            self.time+=1/60;clock[0]=self.time
            while self.index<len(events) and self.time>=events[self.index][0]:self.closed=events[self.index][1];self.index+=1
            self.sequence+=1;name='closed-frame' if self.closed else 'open-frame';frames.append({'sequence':self.sequence,'timestamp_ns':int(self.time*1e9),'now':self.time,'image':name,'skipped':0})
            pixels=cv2.cvtColor(closed if self.closed else eye,cv2.COLOR_GRAY2BGR)
            return Frame(self.sequence,int(self.time*1e9),16,12,48,0,pixels.tobytes())
    cfg={**base,'eye':eye64,'roi':dict(x=0,y=0,width=16,height=12),'sourceWidth':16,'sourceHeight':12,'threshold':.9,'video':{'sharedMemory':{}}}
    with patch.object(blink_host,'Frames',ReplayFrames),patch.object(blink_host,'emit',side_effect=lambda **value:output.append(json.loads(json.dumps(value)))),patch.object(blink_host,'track'),patch.object(blink_host.time,'perf_counter',side_effect=lambda:clock[0]),contextlib.redirect_stderr(io.StringIO()):blink_host.run(cfg)
    cfg.pop('eye');cfg['eyeAsset']='eye'
    cases.append({'kind':'frames','id':'frames/player-recovery','params':{'config':cfg,'frames':frames},'result':output})
    result=json.loads(json.dumps({'reference_revision':REVISION,'random_seed':731,'assets':assets,'cases':cases}))
    destination=DEST/'reference.json'
    if destination.exists():
        by_id={row['id']:row for row in result['cases']}
        for row in json.loads(destination.read_bytes())['cases']:assert by_id[row['id']]==row,'Refusing changed blink golden: '+row['id']
    destination.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n',encoding='utf8',newline='\n')
    print(f'Frozen {len(cases)} cases including {len(frames)} replay frames; {len(output)} host events')
