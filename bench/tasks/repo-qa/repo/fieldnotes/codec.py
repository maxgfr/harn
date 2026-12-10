import json
from .models import Observation

def decode(payload):
    return [Observation(**item) for item in json.loads(payload)]
