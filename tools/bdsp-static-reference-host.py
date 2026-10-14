"""Development-only clock/camera/scheduler adapter for the frozen Python host."""
import json
from pathlib import Path
import sys
import threading
from types import SimpleNamespace
from unittest.mock import patch
import cv2
import numpy as np

source, fixture = Path(sys.argv[1]), Path(sys.argv[2])
sys.path[:0] = [str(source / 'runtime/python'), str(source / 'runtime/clients')]
import automation_host as host
import frames
from auto_bdsp_rng.automation.auto_rng import dialog_timing

data = json.loads(fixture.read_text(encoding='utf-8'))
images = {name: cv2.imdecode(np.frombuffer(Path(path).read_bytes(), np.uint8), cv2.IMREAD_COLOR) for name, path in data['images'].items()}
images['service'] = np.full((16, 20, 3), 173, np.uint8)
sequence, clock = data['frames'], [100.0, 0.0]

class Frames:
    def __init__(self, _descriptor): self.cursor, self.offset = 0, clock[0]-100
    def __enter__(self): return self
    def __exit__(self, *_args): pass
    def read(self, **kwargs):
        if kwargs == {'max_age_ms': 500}:
            image = images['service']
            return frames.Frame(1, int(clock[1]*1e9), image.shape[1], image.shape[0], image.shape[1]*3, 0, image.tobytes())
        assert kwargs == {'next_frame': True, 'max_age_ms': 250}
        index = self.cursor; self.cursor += 1
        if index >= len(sequence): raise AssertionError('Replay exhausted')
        row = sequence[index]; clock[:] = [row['now']+self.offset, row['timestamp_ns']/1e9+self.offset]; image = images[row['image']]
        return frames.Frame(index+1, row['timestamp_ns']+int(self.offset*1e9), image.shape[1], image.shape[0], image.shape[1]*3, 0, image.tobytes())

def sleep(session, seconds):
    clock[0] += max(0, seconds); clock[1] += max(0, seconds); session.check()

class InlineScript:
    def __init__(self, target, **_kwargs): self.target = target
    def start(self): self.target()
    def join(self, **_kwargs): pass
    def is_alive(self): return False

def thread(*args, **kwargs):
    # Only the shiny script scheduler is fixed. JSONL retains its real reader.
    return InlineScript(**kwargs) if kwargs.get('target').__name__ == 'script' else threading.Thread(*args, **kwargs)

original_services, original_measure = host.AutoRngServices, dialog_timing.measure_keyword_interval
def services(**kwargs): return original_services(**kwargs, monotonic=lambda: clock[0])
with patch.object(frames, 'Frames', Frames), patch.object(host, 'AutoRngServices', services), \
     patch.object(host.Session, 'sleep', sleep), patch.object(host, 'uuid4', lambda: SimpleNamespace(hex='fixed-id')), \
     patch.object(host, 'threading', SimpleNamespace(Thread=thread, Event=threading.Event, Lock=threading.Lock)), \
     patch.object(host.time, 'monotonic', lambda: clock[0]), patch.object(host.time, 'perf_counter', lambda: clock[1]), \
     patch.object(host.time, 'time', lambda: 10000.0+clock[0]), \
     patch.object(dialog_timing, 'measure_keyword_interval', lambda *args, **kwargs: original_measure(*args, **kwargs, monotonic=lambda: clock[0])):
    host.main()
