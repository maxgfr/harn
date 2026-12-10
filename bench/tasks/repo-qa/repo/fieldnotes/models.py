from dataclasses import dataclass

@dataclass(frozen=True)
class Observation:
    key: str
    note: str
