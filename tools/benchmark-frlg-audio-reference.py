"""Development-only JSONL window oracle, imports the frozen checkout supplied by Node."""
import json
from pathlib import Path
import sys

sys.path[:0] = [str(Path(sys.argv[1]) / 'runtime/python'), str(Path(sys.argv[1]) / 'runtime/clients')]
import numpy as np
from audio import AudioBlock
from frlg_audio_diagnostic import evaluate_window, load_reference

print(json.dumps(dict(event='reference.ready')), flush=True)
for line in sys.stdin:
    request = json.loads(line)
    args, root = request['params'], Path(request['blobs'])
    original = load_reference(root / request['references']['shiny-effect-original.wav'])
    enhanced = load_reference(root / request['references']['shiny-effect-enhanced.wav'])
    source = args['actual']; rate, channels = source['sample_rate'], source['channels']
    samples = np.fromfile(root / source['blob'], dtype='<f4').reshape(-1, channels)
    blocks = []
    for at in range(0, len(samples), rate // 100):
        part = samples[at:at + rate // 100]; stamp = 1_000_000_000 + at * 1_000_000_000 // rate
        blocks.append(AudioBlock('one', len(blocks) + 1, stamp, stamp, rate, channels, len(part), 0, False, False, False, part.tobytes()))
    result = evaluate_window(blocks, args['start'], args['end'], original, args['failure'], enhanced if args['comparison'] else None)
    print(json.dumps(dict(result=result), ensure_ascii=False), flush=True)
