from ..client import observations
from ..storage.snapshot import save

def sync(transport, directory):
    data = observations(transport)
    save(directory, data)
    return len(data)
