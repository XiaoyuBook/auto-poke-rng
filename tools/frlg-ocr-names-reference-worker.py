"""Development benchmark only; imports exclusively the caller's frozen Git tree."""
import json
from pathlib import Path
import sys

frozen = Path(sys.argv[1])
sys.path[:0] = [str(frozen / 'runtime/python'), str(frozen / 'runtime/python/frlg_planner')]
from frlg_planner.automation.frlg_ocr_names import OcrNameRuntime
from frlg_planner.automation.frlg_data_runtime import DataRuntime
from frlg_planner.automation.frlg_wild_data_runtime import WildDataRuntime

for line in sys.stdin:
    request = json.loads(line)
    root = Path(request['params']['root'])
    events, results = [], []
    runtime = OcrNameRuntime.from_project(root, lambda **event: events.append(event),
        data_runtime=DataRuntime.from_project(root), wild_runtime=WildDataRuntime.from_project(root))
    callbacks = runtime.extern_functions()
    for call in request['params']['calls']:
        try:
            results.append({'result': callbacks[call['name']](*call['args'])})
        except Exception as error:
            results.append({'error': {'type': type(error).__name__, 'message': str(error)}})
    print(json.dumps({'id':request['id'], 'ok':True, 'result':{'results':results, 'diagnostics':events}}, ensure_ascii=False), flush=True)
