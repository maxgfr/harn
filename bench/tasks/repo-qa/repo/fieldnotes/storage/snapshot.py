from dataclasses import asdict
import json
from .paths import snapshot_path

def save(directory, observations):
    path = snapshot_path(directory)
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps([asdict(o) for o in observations]))
    tmp.replace(path)
