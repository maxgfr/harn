from pathlib import Path

def snapshot_path(directory):
    return Path(directory) / "observations.json"
