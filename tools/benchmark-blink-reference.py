"""Development-only JSONL wrapper around the unchanged Python blink algorithm."""
import json
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'runtime/python'))
from blink_core import recover
print(json.dumps({'event':'runtime.ready','protocol':1,'role':'blink'}),flush=True)
for line in sys.stdin:
    request=json.loads(line)
    try:
        p=request['params']
        result=recover(p['config'],p['blinks'],p['intervals'])[1]
        response={'id':request['id'],'ok':True,'result':result}
    except Exception as error:response={'id':request['id'],'ok':False,'error':{'message':str(error)}}
    print(json.dumps(response,ensure_ascii=False,allow_nan=False),flush=True)
